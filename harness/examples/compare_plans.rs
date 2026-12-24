//! Compare proof work using the controller's receipts. Account for translation
//! and review separately from the budget shared by all proof attempts.
//! Run the detector separately to verify proofs.
use anyhow::{Context, Result, ensure};
use clap::Parser;
use harness::{
    campaign::{
        Report, Status,
        attempts::{Attempt, directories, worker_dir},
        candidate_bytes,
        plan::digest,
        review::{Decision, fingerprint, source_fingerprint},
    },
    responses::Usage,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

/// Compare stopped, single-question 'swarm latex' runs on the same theorem.
#[derive(Parser)]
struct Args {
    #[arg(required = true)]
    runs: Vec<PathBuf>,
    /// Optional JSON of USD per million tokens by model, excluding tool fees.
    #[arg(long)]
    rates: Option<PathBuf>,
}

fn read<T: DeserializeOwned>(file: &Path) -> Result<T> {
    let bytes = fs::read(file).with_context(|| format!("read {}", file.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parse {}", file.display()))
}

#[derive(PartialEq, Serialize)]
struct Question {
    passages_sha256: String,
    contract_sha256: String,
    statement_sha256: String,
    image: String,
    output_limit: u64,
}

impl Question {
    fn load(batch: &Path, dir: &Path, id: &str, limit: u64) -> Result<Self> {
        let review = dir.join("review");
        let decision: Decision = read(&review.join("decision.json"))?;
        let source: Value = read(&review.join("packet/source.json"))?;
        let blind: Value = read(&review.join("packet/blind.json"))?;
        let [theorem] = blind["targets"]
            .as_array()
            .context("missing targets")?
            .as_slice()
        else {
            anyhow::bail!("expected a single target")
        };
        decision.validate(
            id,
            theorem.as_str(),
            &blind,
            &source_fingerprint(&source)?,
            true,
        )?;
        // The task goal can contain a hint in one arm. Check each review
        // against its own assignment, then compare the actual question.
        let contract = candidate_bytes(&dir.join("locked"), Path::new(&format!("{id}.lean")))?;
        Ok(Self {
            passages_sha256: fingerprint(&source["passages"])?,
            contract_sha256: digest(&contract),
            statement_sha256: decision.card.statement_sha256,
            image: fs::read_to_string(batch.join("image"))?,
            output_limit: limit,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rates {
    input: f64,
    cached: f64,
    output: f64,
}

impl Rates {
    fn estimate(&self, usage: &Usage) -> Result<f64> {
        let uncached = usage
            .input_tokens
            .checked_sub(usage.cached_input_tokens)
            .context("cached tokens exceed total input")?;
        ensure!(
            [self.input, self.cached, self.output]
                .iter()
                .all(|r| r.is_finite() && *r >= 0.0),
            "invalid rate"
        );
        // The provider's output count already includes reasoning.
        Ok((self.input * uncached as f64
            + self.cached * usage.cached_input_tokens as f64
            + self.output * usage.output_tokens as f64)
            / 1_000_000.)
    }
}

#[derive(Default, Serialize)]
struct Counts {
    sessions: usize,
    turns: usize,
    usage: Usage,
}

impl Counts {
    fn add(&mut self, attempt: &Attempt) {
        self.sessions += 1;
        self.turns += attempt.turns;
        self.usage.add(&attempt.usage);
    }
}

#[derive(Deserialize)]
struct Route {
    model: String,
    role: String,
}

#[derive(Deserialize)]
struct Session {
    workflow: String,
    #[serde(flatten)]
    attempt: Attempt,
}

#[derive(Serialize)]
struct Graph {
    tasks: BTreeMap<String, Status>,
    reused: Vec<String>,
}

#[derive(Default, Serialize)]
struct Sessions {
    total: Counts,
    by_model: BTreeMap<String, BTreeMap<String, Counts>>,
    unfinished_sessions: usize,
}

impl Sessions {
    fn estimate(&self, rates: &BTreeMap<String, Rates>) -> Result<f64> {
        let mut total = 0.;
        for (model, roles) in &self.by_model {
            let price = rates
                .get(model)
                .with_context(|| format!("no rates for {model}"))?;
            for counts in roles.values() {
                total += price.estimate(&counts.usage)?;
            }
        }
        Ok(total)
    }

    fn session(&mut self, path: &Path) -> Result<()> {
        let file = path.join("result.json");
        if !file.try_exists()? {
            self.unfinished_sessions += 1;
            return Ok(());
        }
        let Session { workflow, attempt } = read(&file)?;
        let route: Route = read(&path.join("routing.json"))?;
        self.total.add(&attempt);
        self.by_model
            .entry(route.model)
            .or_default()
            .entry(format!("{}/{workflow}", route.role))
            .or_default()
            .add(&attempt);
        Ok(())
    }

    fn workers(&mut self, attempt: &Path) -> Result<()> {
        // 'recovery' is a local replay, with no model usage. All helpers
        // share the lead's pool and write separate receipts.
        if let Some(workers) = worker_dir(attempt, "store")? {
            for worker in directories(&workers)? {
                self.session(&worker)?;
            }
        }
        Ok(())
    }

    fn swarm(&mut self, proof: &Path) -> Result<()> {
        if proof.join("attempts").try_exists()? {
            for attempt in directories(&proof.join("attempts"))? {
                self.workers(&attempt)?;
            }
        }
        Ok(())
    }

    fn before_proof(&mut self, dir: &Path) -> Result<()> {
        let draft = dir.join("draft");
        if draft.try_exists()? {
            let _lock = shared_lock(&draft.join("swarm.lock"))?;
            self.swarm(&draft)?;
        }
        for entry in fs::read_dir(dir.join("review"))? {
            let entry = entry?;
            if entry.file_type()?.is_dir() && entry.path().join("routing.json").try_exists()? {
                self.session(&entry.path())?;
            }
        }
        Ok(())
    }
}

#[derive(Default, Serialize)]
struct Work {
    #[serde(flatten)]
    sessions: Sessions,
    reductions_accepted: usize,
    failed_checks: usize,
    proof_graphs: BTreeMap<PathBuf, Graph>,
}

impl Work {
    fn proof(&mut self, run: &Path, proof: &Path) -> Result<()> {
        let _lock = shared_lock(&proof.join("swarm.lock"))?;
        self.sessions.swarm(proof)?;
        let report: Report = read(&proof.join("report.json"))?;
        let impact = proof.join("impact.json");
        let reused = if impact.try_exists()? {
            #[derive(Deserialize)]
            struct Impact {
                to: String,
                reused: Vec<String>,
            }
            let impact: Impact = read(&impact)?;
            ensure!(impact.to == report.plan_sha256, "stale reuse report");
            impact.reused
        } else {
            vec![]
        };
        let tasks = report
            .tasks
            .into_iter()
            .map(|(id, r)| (id, r.status))
            .collect();
        self.proof_graphs
            .insert(proof.strip_prefix(run)?.to_owned(), Graph { tasks, reused });
        Ok(())
    }

    fn proof_search(&mut self, run: &Path, dir: &Path) -> Result<()> {
        self.revision(run, dir)?;
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_dir()
                && entry
                    .file_name()
                    .as_encoded_bytes()
                    .starts_with(b"revision-")
            {
                self.revision(run, &entry.path())?;
            }
        }
        Ok(())
    }

    fn revision(&mut self, run: &Path, dir: &Path) -> Result<()> {
        for name in ["mathematics", "mathematics/critique"] {
            let path = dir.join(name);
            if path.try_exists()? {
                self.sessions.session(&path)?;
            }
        }
        let peers = dir.join("mathematics/peers");
        if peers.try_exists()? {
            for path in directories(&peers)? {
                self.sessions.session(&path)?;
            }
        }
        if dir
            .join("decomposition/conditional/conditional.json")
            .try_exists()?
        {
            self.reductions_accepted += 1;
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let path = entry.path();
            if name.as_encoded_bytes().starts_with(b"planner-") {
                // When the strategist proposed the sketch, only the repair
                // (if any) has a worker here.
                if path.join("routing.json").try_exists()? {
                    self.sessions.session(&path)?;
                }
                let inspection = path.join("inspection");
                if inspection.try_exists()? {
                    self.sessions.session(&inspection)?;
                }
                for log in ["candidate.log", "repaired.log"] {
                    if path.join(log).try_exists()? {
                        self.failed_checks += 1;
                    }
                }
                self.sessions.workers(&path.join("attempt"))?;
            } else if name == "proof" || name == "fallback" {
                self.proof(run, &path)?;
            }
        }
        Ok(())
    }
}

/// The proof allowance spans all proposed answers to the question, including
/// work on earlier refuted ones. Only the final lock is comparable across runs.
fn translations(run: &Path, outcome: &Value) -> Result<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    for n in 1.. {
        let dir = run.join(format!("p001/translation-{n}"));
        if !dir.try_exists()? {
            break;
        }
        dirs.push(dir);
    }
    let last = dirs.last().context("no translated question")?;
    let decision = outcome["decision"].as_str().context("no final review")?;
    ensure!(
        Path::new(decision).ends_with(last.strip_prefix(run)?.join("review/decision.json")),
        "outcome and latest translation disagree"
    );
    Ok(dirs)
}

fn shared_lock(file: &Path) -> Result<fs::File> {
    let lock = fs::File::open(file)?;
    lock.try_lock_shared()
        .with_context(|| format!("stop workers holding {} first", file.display()))?;
    Ok(lock)
}

fn measure(run: &Path, rates: Option<&BTreeMap<String, Rates>>) -> Result<(Question, Value)> {
    let _lock = shared_lock(&run.join("batch.lock"))?;
    let results = run.join("results.json");
    let outcomes: BTreeMap<String, Value> = read(&results)?;
    ensure!(outcomes.len() == 1, "expected a single question");
    let (name, outcome) = outcomes.first_key_value().unwrap();
    let (account, id, dirs) = if name.ends_with(".tex") {
        (run.join("p001"), "p001", translations(run, outcome)?)
    } else {
        (run.to_owned(), name.as_str(), vec![run.to_owned()])
    };
    let final_lock = dirs.last().context("missing question")?;
    let mut preparation = Sessions::default();
    let mut work = Work::default();
    for dir in &dirs {
        preparation.before_proof(dir)?;
        work.proof_search(run, dir)?;
    }
    let budget: Value = read(&account.join("proof-budget.json"))?;
    let limit = budget["limit"].as_u64().context("missing output limit")?;
    let question = Question::load(run, final_lock, id, limit)?;
    let started: u64 = read(&run.join("started.json"))?;
    let ended = fs::metadata(results)?
        .modified()?
        .duration_since(UNIX_EPOCH)?
        .as_secs();
    let estimate = rates
        .map(|rates| work.sessions.estimate(rates))
        .transpose()?;
    let before = rates.map(|rates| preparation.estimate(rates)).transpose()?;
    Ok((
        question,
        json!({
            "run":run, "status":outcome["status"], "proof_budget":budget,
            "elapsed_seconds":ended.checked_sub(started), "work":work,
            "estimated_token_cost_usd":estimate,
            "preparation":preparation, "estimated_preparation_cost_usd":before
        }),
    ))
}

fn compare(args: Args) -> Result<Value> {
    let rates = args.rates.as_deref().map(read).transpose()?;
    let mut question = None;
    let mut results = Vec::new();
    for path in args.runs {
        let (lock, result) = measure(&path, rates.as_ref())
            .with_context(|| format!("measure {}", path.display()))?;
        ensure!(
            question.as_ref().is_none_or(|q| q == &lock),
            "{} differs in question, contract, reviewed statement, runtime image or proof limit",
            path.display()
        );
        question = Some(lock);
        results.push(result);
    }
    Ok(json!({"question":question,"runs":results}))
}

fn main() -> Result<()> {
    println!(
        "{}",
        serde_json::to_string_pretty(&compare(Args::parse())?)?
    );
    Ok(())
}

#[cfg(test)]
#[path = "compare_plans/tests.rs"]
mod tests;
