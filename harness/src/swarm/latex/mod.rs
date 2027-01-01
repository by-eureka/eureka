//! A problem moves from source to statement review to proof. The ordinary
//! swarm owns every Lean attempt, its dependencies, retries and publication.
mod alignment;
mod competition;
mod decompose;
mod input;
mod review;
mod target;
mod writeup;

use super::{BatchPlan, Swarm, Workers, detector, job::Kind, now, schedule, scheduler::Challenge};
use anyhow::{Context, Result, ensure};
use clap::Parser;
pub(super) use competition::first_proof;
use decompose::{Reviewed, Strategy};
use futures::{StreamExt, stream};
use harness::campaign::review::Verdict;
use harness::campaign::{
    Status, checkpoint,
    plan::{Library, Plan, Profile},
};
use harness::storage::pin;
use input::Inputs;
use review::{Claim, Refusal, ReviewHistory};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    num::NonZeroUsize,
    path::{Path, PathBuf},
    time::Duration,
};
use target::{Feedback, Objection, Problem, Refutation, Target};
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio_util::sync::CancellationToken;
use writeup::{Edition, Writeup};

/// Translate LaTeX, review the actual Lean statement, then prove it with the swarm.
#[derive(Parser)]
pub struct Batch {
    /// Only the fixed First Proof profile delivers papers during a run.
    #[arg(skip)]
    submission: Option<std::sync::Arc<competition::Submission>>,
    /// A .tex file or directory of independent questions.
    #[arg(long, required_unless_present = "repo", conflicts_with = "repo")]
    input: Option<PathBuf>,
    /// Optional notes for named definitions. Pair each problem.tex with DIR/problem.md.
    #[arg(long, requires = "input", conflicts_with = "repo", value_name = "DIR")]
    references: Option<PathBuf>,
    /// Library for new translations. A supplied plan already specifies its library.
    #[arg(long, value_enum, default_value = "mathlib", conflicts_with = "plan")]
    library: Library,
    /// Use a proof decomposition pinned to the supplied input or repository.
    #[arg(long, requires = "task")]
    plan: Option<PathBuf>,
    /// Existing Git repository with the plan's pinned LaTeX source.
    #[arg(long, requires = "plan")]
    repo: Option<PathBuf>,
    /// Root with the full question in its source and one theorem as its contract.
    #[arg(long, requires = "plan")]
    task: Option<String>,
    /// Check an existing assessment against the plan instead of calling new readers.
    #[arg(long, requires = "plan")]
    decision: Option<PathBuf>,
    /// Private evidence directory. Repeat the command to resume.
    #[arg(long)]
    run: PathBuf,
    /// Stop after comparing the proposed statement with the question.
    #[arg(long)]
    review_only: bool,
    /// Recheck source discrepancies and the audited proof before accepting an answer.
    #[arg(long, conflicts_with = "review_only")]
    review_proof: bool,
    /// Publish anonymous LaTeX and PDFs to a new directory, with blanks for abstentions.
    #[arg(long, conflicts_with = "review_only", value_name = "DIR")]
    writeups: Option<PathBuf>,
    /// Let a planner propose up to N new lemmas after review or a stalled proof round.
    #[arg(long, value_name = "N", default_value_t = 0)]
    decompose: u8,
    /// Spend a spare planning attempt checking open lemmas for missing hypotheses or useful splits.
    #[arg(long, requires = "decompose", conflicts_with = "review_only")]
    review_lemmas: bool,
    /// Configure a mathematical strategist. With --decompose it can propose Lean reductions.
    #[arg(long, value_name="FILE", value_parser = decompose::Settings::read, conflicts_with="review_only")]
    math_planner: Option<decompose::Settings>,
    /// Shared worker output tokens per question across proof plans, workers, helpers and retries.
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u64).range(1..))]
    proof_tokens: Option<u64>,
    /// Test a proposed lemma if its first prover asks for a new plan or exhausts an unchanged file.
    #[arg(long)]
    challenge_stalled: bool,
    /// Attempts per question in each phase. A failed draft resumes from its saved Lean.
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u8).range(1..))]
    attempts: u8,
    /// Rounds of --attempts per question. An unfinished question starts its next round at once,
    /// as repeating the command would, instead of waiting for the slowest one.
    #[arg(long, value_name = "N", default_value_t = 1, value_parser = clap::value_parser!(u16).range(1..), conflicts_with = "review_only")]
    rounds: u16,
    /// Independent tries per question. Each has its own translation, proofs and --proof-tokens.
    /// The first verified answer ends the others.
    #[arg(long, value_name = "N", default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..), conflicts_with_all = ["review_only", "plan"])]
    seeds: u8,
    /// Whole-batch time budget, including earlier invocations in this directory.
    #[arg(long, default_value_t = 86400, value_parser = clap::value_parser!(u64).range(1..))]
    seconds: u64,
    /// Limit concurrent questions so some of --jobs can work on the same proof.
    #[arg(long, value_name = "N")]
    active_questions: Option<NonZeroUsize>,
    #[command(flatten)]
    workers: Workers,
}

/// A translator's objection can coexist with a positive source assessment.
#[derive(Clone, Serialize)]
struct ReviewFiles {
    decision: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    translator_findings: Option<PathBuf>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    strategy_findings: Vec<PathBuf>,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Outcome {
    ProofLimit {
        #[serde(flatten)]
        review: ReviewFiles,
        ledger: PathBuf,
    },
    Untranslated {
        report: PathBuf,
    },
    Reviewed {
        verdict: Verdict,
        #[serde(flatten)]
        review: ReviewFiles,
    },
    Unproved {
        #[serde(flatten)]
        review: ReviewFiles,
        report: PathBuf,
        #[serde(skip_serializing_if = "Option::is_none")]
        refuted_lemma: Option<String>,
    },
    Refuted {
        #[serde(flatten)]
        review: ReviewFiles,
        #[serde(flatten)]
        refutation: Refutation,
    },
    Verified {
        #[serde(flatten)]
        review: ReviewFiles,
        #[serde(skip_serializing_if = "Option::is_none")]
        proof_review: Option<PathBuf>,
        audit: PathBuf,
        project: PathBuf,
        candidate: PathBuf,
        sha256: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        writeup: Option<Writeup>,
    },
    Error {
        detail: String,
    },
}

impl Outcome {
    fn answered(&self) -> bool {
        matches!(
            self,
            Outcome::Verified {
                writeup: None | Some(Writeup::Draft { .. }),
                ..
            }
        )
    }
}

struct Slots {
    active: usize,
    spare: Semaphore,
    recheck: Semaphore,
}

impl Slots {
    // At restart every saved question can reach the kernel at once, each
    // loading its own Mathlib environment. Allow one for every eight workers.
    async fn statement_check(
        &self,
        resuming: bool,
        stop: &CancellationToken,
    ) -> Result<Option<SemaphorePermit<'_>>> {
        if !resuming {
            return Ok(None);
        }
        let turn = stop
            .run_until_cancelled(self.recheck.acquire())
            .await
            .context("statement recheck cancelled")?;
        Ok(Some(turn?))
    }
}

impl Batch {
    fn check_packages(&self, profile: &Profile) -> Result<()> {
        harness::runtime::validate_package_manifest(
            profile.manifest().as_bytes(),
            &self.workers.runtime.packages,
        )
        .with_context(|| format!("prepare packages for {:?}", profile.library))
    }

    fn slots(&self, questions: usize) -> Slots {
        let jobs = self.workers.jobs;
        let active = questions
            .min(jobs)
            .min(self.active_questions.map_or(jobs, NonZeroUsize::get));
        Slots {
            active,
            spare: Semaphore::new(jobs - active),
            recheck: Semaphore::new((jobs / 8).max(1)),
        }
    }

    fn lemma_policy(&self) -> Challenge {
        if self.challenge_stalled {
            Challenge::OnFirstStall
        } else {
            Challenge::OnFinding
        }
    }

    pub async fn run(mut self, stop: CancellationToken) -> Result<()> {
        ensure!(
            !self.review_lemmas || self.decompose > 0,
            "--review-lemmas needs a positive --decompose limit"
        );
        ensure!(
            (1..=Semaphore::MAX_PERMITS).contains(&self.workers.jobs),
            "invalid --jobs count"
        );
        detector::executable()?;
        harness::storage::create_private_dir(&self.run)?;
        self.run = self.run.canonicalize()?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(self.run.join("batch.lock"))?;
        lock.try_lock().context("batch already running")?;

        // This index describes only the current invocation. A failed input
        // check on resume must not leave a previous success on display.
        // The immutable releases and per-task checkpoints remain available.
        checkpoint(
            &self.run.join("results.json"),
            &BTreeMap::<String, Outcome>::new(),
        )?;

        let required = self.run.join("require-proof-review");
        if self.review_proof {
            pin(&required, b"1\n")?;
        } else {
            ensure!(
                self.review_only || !required.try_exists()?,
                "resume with --review-proof"
            );
        }

        let start = self.run.join("started.json");
        if !start.try_exists()? {
            checkpoint(&start, &now())?;
        }
        let started: u64 = serde_json::from_slice(&fs::read(start)?)?;
        let end = started.saturating_add(self.seconds);
        ensure!(end > now(), "batch time budget exhausted");
        let sdk = tempfile::tempdir_in(&self.run)?;
        fs::write(
            sdk.path().join("lean-toolchain"),
            include_str!("../../../../examples/core/lean-toolchain"),
        )?;
        if self.plan.is_none() {
            self.check_packages(&Profile {
                library: self.library,
                ..Profile::default()
            })?;
        }
        // All workers and the strategist share one read-only index.
        self.workers.runtime.library = self
            .math_planner
            .as_ref()
            .and_then(|s| s.library_index.clone())
            .map(harness::agent::research::Library::open)
            .transpose()?;
        let image_file = self.run.join("image");
        let image = if image_file.try_exists()? {
            fs::read_to_string(&image_file)?
        } else {
            self.workers.runtime.image.clone()
        };
        let image = harness::runtime::validate_image(&image, sdk.path()).await?;
        pin(&image_file, image.as_bytes())?;
        self.workers.runtime.image = image;

        let work = self.process(stop.clone());
        tokio::pin!(work);
        tokio::select! {
            result = &mut work => result,
            _ = tokio::time::sleep(Duration::from_secs(end.saturating_sub(now()))) => {
                stop.cancel();
                work.await.context("batch deadline reached")
            }
        }
    }

    async fn process(&self, stop: CancellationToken) -> Result<()> {
        let mut results = BTreeMap::new();
        let report = self.run.join("results.json");
        let snapshot = self.run.join("source");
        let inputs = self
            .input
            .as_ref()
            .map(|path| Inputs::capture(path, self.references.as_deref(), &snapshot))
            .transpose()?;
        let repo = self.repo.as_deref().unwrap_or(&snapshot);
        let edition = if let Some(dest) = &self.writeups {
            let names = if let Some(id) = &self.task {
                BTreeMap::from([(id.clone(), format!("{id}.tex"))])
            } else {
                inputs
                    .as_ref()
                    .context("missing LaTeX input")?
                    .questions
                    .keys()
                    .map(|name| (name.clone(), name.clone()))
                    .collect()
            };
            Some(Edition::new(dest, names).await?)
        } else {
            None
        };
        // Reserve one slot per active question. Readers and proof tasks
        // borrow from the same pool without blocking the other questions.
        let questions = match (&self.plan, &inputs) {
            (None, Some(inputs)) => inputs.questions.len() * usize::from(self.seeds),
            _ => 1,
        };
        let slots = self.slots(questions);
        if let Some(file) = &self.plan {
            let id = self.task.clone().context("missing task")?;
            let (plan, _) = Plan::load(file, repo)?;
            self.check_packages(&plan.profile)?;
            ensure!(
                inputs
                    .as_ref()
                    .is_none_or(|raw| raw.revision == plan.revision),
                "plan revision differs from the supplied LaTeX"
            );
            let target = Target::lock(repo, &self.run.join("locked"), plan, id.clone())?;
            let history = ReviewHistory::default();
            let outcome = self
                .rounds(&id, &stop, || {
                    self.solve_locked(
                        repo,
                        &self.run,
                        &target,
                        &history,
                        &slots,
                        stop.child_token(),
                    )
                })
                .await;
            results.insert(id, outcome);
            checkpoint(&report, &results)?;
        } else {
            let inputs = inputs.context("missing LaTeX input")?;
            let groups: BTreeMap<_, _> = inputs
                .questions
                .keys()
                .map(|name| (name.clone(), stop.child_token()))
                .collect();
            let cases = (1..=self.seeds).flat_map(|seed| {
                let inputs = &inputs;
                inputs
                    .questions
                    .iter()
                    .enumerate()
                    .map(move |(i, (name, references))| Problem {
                        references: references.clone(),
                        revision: inputs.revision.clone(),
                        library: self.library,
                        name: name.clone(),
                        id: match seed {
                            1 => format!("p{:03}", i + 1),
                            _ => format!("p{:03}s{seed}", i + 1),
                        },
                    })
            });
            let slots = &slots;
            let mut running = stream::iter(cases)
                .take_while(|_| std::future::ready(!stop.is_cancelled()))
                .map(|p| {
                    let stop = groups[&p.name].clone();
                    async move {
                        let outcome = self
                            .rounds(&p.id, &stop, || {
                                self.solve(repo, &p, slots, stop.child_token())
                            })
                            .await;
                        if let Some(submission) = &self.submission {
                            submission
                                .compare(&p.name, &outcome, &self.workers.runtime)
                                .await;
                        }
                        if outcome.answered() {
                            stop.cancel();
                        }
                        (p.name, outcome)
                    }
                })
                .buffer_unordered(slots.active);
            let mut remaining = questions;
            while let Some((name, outcome)) = running.next().await {
                remaining -= 1;
                if remaining < slots.active {
                    slots.spare.add_permits(1);
                }
                // A sibling that was stopped or failed must not hide an answer.
                let hidden = !outcome.answered()
                    && results
                        .get(&name)
                        .is_some_and(|r| matches!(r, Outcome::Verified { .. }));
                let delivery = self
                    .submission
                    .as_ref()
                    .map_or(Ok(()), |s| s.record(&name, &outcome));
                if !hidden {
                    results.insert(name, outcome);
                }
                if let Err(error) = delivery.and_then(|()| checkpoint(&report, &results)) {
                    stop.cancel();
                    while running.next().await.is_some() {}
                    return Err(error);
                }
            }
        }
        println!("LaTeX results {}", report.display());
        if let Some(edition) = edition {
            edition.publish(&results)?;
        }
        if self.submission.is_some() {
            // An abstention is a valid competition result. A broken run is not.
            ensure!(
                stop.is_cancelled()
                    || results
                        .values()
                        .any(|outcome| !matches!(outcome, Outcome::Error { .. })),
                "every question failed before a verdict"
            );
            return Ok(());
        }
        ensure!(!stop.is_cancelled(), "batch interrupted");
        ensure!(
            results
                .values()
                .all(|r| r.answered() || self.review_only && matches!(r, Outcome::Reviewed { .. })),
            "one or more problems unfinished, see {}",
            report.display()
        );
        Ok(())
    }

    /// Go through the saved work of one question again while the others keep running.
    /// Rounds that all end at once have a cause that another round will not fix.
    async fn rounds<F: Future<Output = Result<Outcome>>>(
        &self,
        id: &str,
        stop: &CancellationToken,
        solve: impl Fn() -> F,
    ) -> Outcome {
        const SHORT: Duration = Duration::from_secs(600);
        let mut short = 0;
        let mut round = 1;
        loop {
            let began = tokio::time::Instant::now();
            let outcome = solve().await.unwrap_or_else(|e| Outcome::Error {
                detail: format!("{e:#}"),
            });
            short = if began.elapsed() < SHORT {
                short + 1
            } else {
                0
            };
            let ended = matches!(
                outcome,
                Outcome::Verified { .. } | Outcome::ProofLimit { .. }
            );
            if ended || round == self.rounds || short == 3 || stop.is_cancelled() {
                return outcome;
            }
            eprintln!(
                "{id}: round {round} ended with {}",
                serde_json::to_string(&outcome).unwrap_or_default()
            );
            round += 1;
        }
    }

    async fn solve(
        &self,
        repo: &Path,
        problem: &Problem,
        slots: &Slots,
        stop: CancellationToken,
    ) -> Result<Outcome> {
        let mut feedback = None;
        let mut history = ReviewHistory::default();
        let mut revision = 1usize;
        let mut remaining = self.attempts;
        loop {
            ensure!(!stop.is_cancelled(), "translation interrupted");
            let dir = self
                .run
                .join(&problem.id)
                .join(format!("translation-{revision}"));
            // Reading an earlier lock spends no translation attempt. Otherwise
            // every restart with the same budget stops on the same rejected draft.
            let saved = dir.join("locked/plan.json").try_exists()?;
            let translated = problem
                .translate(
                    repo,
                    &dir,
                    &self.workers,
                    feedback.as_ref(),
                    &slots.spare,
                    stop.child_token(),
                )
                .await?;
            if !saved || translated.is_none() {
                remaining -= 1;
            }
            let Some((target, lean)) = translated else {
                if remaining == 0 {
                    return Ok(Outcome::Untranslated {
                        report: dir.join("draft/report.json"),
                    });
                }
                continue;
            };
            // The next draft is pinned to this text, so a restart must read the same one.
            let refusal = dir.join("review/refusal.txt");
            let checked = if refusal.try_exists()? {
                Err(Refusal(fs::read_to_string(&refusal)?).into())
            } else {
                self.solve_locked(repo, &dir, &target, &history, slots, stop.child_token())
                    .await
            };
            let outcome = match checked {
                Err(e) if e.is::<Refusal>() => {
                    let Refusal(log) = e.downcast()?;
                    pin(&refusal, log.as_bytes())?;
                    if remaining == 0 {
                        return Ok(Outcome::Untranslated {
                            report: dir.join("draft/report.json"),
                        });
                    }
                    eprintln!(
                        "{}: the checker refused this draft, translating again",
                        problem.id
                    );
                    feedback = Some(Feedback {
                        lean,
                        notes: target.notes,
                        objection: Objection::Refused(log),
                    });
                    revision += 1;
                    continue;
                }
                other => other?,
            };
            if remaining == 0 {
                return Ok(outcome);
            }
            let objection = match outcome {
                Outcome::Reviewed { verdict, review } if history.can_revise(verdict) => {
                    history.record(review.decision)?
                }
                Outcome::Refuted { refutation, .. } => Objection::Refuted(refutation),
                _ => return Ok(outcome),
            };
            feedback = Some(Feedback {
                lean,
                notes: target.notes,
                objection,
            });
            revision += 1;
        }
    }

    async fn solve_locked(
        &self,
        repo: &Path,
        dir: &Path,
        target: &Target,
        history: &ReviewHistory,
        slots: &Slots,
        stop: CancellationToken,
    ) -> Result<Outcome> {
        let claim = Claim {
            repo,
            plan: &target.plan,
            id: &target.id,
            runtime: &self.workers.runtime,
        };
        let review_dir = dir.join("review");
        let (decision, verdict) = claim
            .review(
                &review_dir,
                self.decision.as_deref(),
                history,
                slots,
                stop.child_token(),
            )
            .await?;
        let mut files = ReviewFiles {
            decision,
            translator_findings: target.notes.as_ref().map(|n| n.path.clone()),
            strategy_findings: Vec::new(),
        };
        if self.plan.is_none()
            && let Some(refutation) = target.saved_refutation(repo, dir)?
        {
            return Ok(Outcome::Refuted {
                review: files,
                refutation,
            });
        }
        if verdict != Verdict::Faithful || self.review_only {
            return Ok(Outcome::Reviewed {
                verdict,
                review: files,
            });
        }
        // A theorem can match the question and still not answer it. Find out before proving it.
        if self.review_proof
            && let Err(e) = claim
                .reconsider(dir, &[], review::Trigger::Statement, stop.child_token())
                .await
        {
            match e.downcast::<review::Dispute>() {
                Ok(dispute) => {
                    files.decision = dispute.decision;
                    return Ok(Outcome::Reviewed {
                        verdict: dispute.verdict,
                        review: files,
                    });
                }
                Err(e) if stop.is_cancelled() => return Err(e),
                // The finished proof still gets its own review before release.
                Err(e) => eprintln!(
                    "{}: proving a statement whose last reader did not finish: {e:#}",
                    target.id
                ),
            }
        }

        let account = if self.plan.is_some() {
            self.run.clone()
        } else {
            self.run.join(&target.id)
        };
        let ledger = account.join("proof-budget.json");
        let mut workers = self.workers.clone();
        workers.runtime.budget =
            harness::budget::OutputBudget::open(ledger.clone(), self.proof_tokens)?;
        let mut reviewed = Reviewed::new(dir, target, files, self.review_proof.then_some(&claim));
        let result = self
            .prove(&claim, &mut reviewed, &workers, &slots.spare, stop)
            .await;
        match result {
            Err(e) if e.is::<harness::budget::Exhausted>() => Ok(Outcome::ProofLimit {
                review: reviewed.files,
                ledger,
            }),
            Err(e) => {
                let dispute = e.downcast::<review::Dispute>()?;
                reviewed.files.decision = dispute.decision;
                Ok(Outcome::Reviewed {
                    verdict: dispute.verdict,
                    review: reviewed.files,
                })
            }
            other => other,
        }
    }

    async fn prove(
        &self,
        claim: &Claim<'_>,
        reviewed: &mut Reviewed<'_>,
        workers: &Workers,
        spare: &Semaphore,
        stop: CancellationToken,
    ) -> Result<Outcome> {
        let repo = claim.repo;
        let (dir, target) = (reviewed.dir, reviewed.target);
        let proof_claim = Claim {
            runtime: &workers.runtime,
            ..*claim
        };
        let mut round = 1;
        let (mut strategy, mut run) = self.proof_route(&proof_claim, dir, reviewed, &stop).await?;
        loop {
            ensure!(!stop.is_cancelled(), "proof interrupted");
            let selected = strategy.target(target);
            let (draft, proposed) = match &strategy {
                Strategy::Search => (None, None),
                Strategy::Direct(text) => (Some(text.as_str()), None),
                Strategy::Split { lemmas, .. } => (None, Some(lemmas)),
            };
            // A checked split already has a proof of the root under its premises.
            // Challenge those premises. On a direct attempt only a translator's
            // conjecture can be replaced, never an operator's contract.
            let conjectures = match proposed {
                Some(ids) => ids
                    .iter()
                    .map(|id| (id.as_str(), self.lemma_policy()))
                    .collect(),
                None if self.plan.is_none() => [(target.id.as_str(), Challenge::OnFinding)].into(),
                None => Default::default(),
            };
            let batch = BatchPlan {
                plan_sha256: &selected.hash,
                spare,
                root: &target.id,
                draft,
                outline: reviewed.advice(),
                can_replan: self.decompose > 0,
                conjectures,
                root_kind: match &target.notes {
                    Some(notes) => Kind::WithAdvice(notes.flags.clone()),
                    None => Kind::Standard,
                },
            };
            let mut args = Swarm::new(repo, &selected.plan, &run, workers);
            if let Strategy::Split { conditional, .. } = &strategy {
                args.conditional.push(conditional.clone());
            }
            let proof = schedule(args, Some(&batch), stop.child_token()).await?;
            let record = &proof.tasks[&target.id];
            let refuted = proof.refuted();
            if record.status == Status::Refuted {
                ensure!(
                    batch.conjectures.contains_key(target.id.as_str()),
                    "unexpected root refutation"
                );
                return Ok(Outcome::Refuted {
                    review: reviewed.files.clone(),
                    refutation: target.refutation(repo, dir, &run)?,
                });
            }
            if let Some(lemma) = refuted {
                ensure!(
                    proposed.is_some_and(|ids| ids.contains(lemma)),
                    "unexpected refutation for {lemma}"
                );
                eprintln!(
                    "{lemma}: verified counterexample to a proposed lemma. Retiring this split."
                );
            } else if record.status == Status::Verified {
                let claim = Claim {
                    plan: &selected.plan,
                    ..*claim
                };
                let evidence = record
                    .evidence
                    .as_ref()
                    .context("verified proof has no evidence")?;
                let release = tempfile::Builder::new()
                    .prefix("release-")
                    .tempdir_in(dir)?
                    .keep();
                let output = release.join("audit");
                let audit = claim
                    .audit(
                        &run,
                        &reviewed.files.decision,
                        &output,
                        &selected.hash,
                        &evidence.sha256,
                    )
                    .await?;
                if let Some(submission) = &self.submission {
                    submission.keep_proof(&target.id, &output);
                }
                let project = output.join("project");
                let proof_review = reviewed
                    .reconsider(review::Trigger::Proof(&audit, &project), &stop)
                    .await?;
                let writeup = if self.writeups.is_some() {
                    Some(
                        Writeup::prepare(
                            &claim,
                            &audit,
                            dir,
                            &project,
                            self.attempts,
                            self.submission
                                .as_deref()
                                .filter(|_| proof_review.is_some()),
                            stop,
                        )
                        .await
                        .unwrap_or_else(|err| Writeup::Abstained {
                            detail: format!("{err:#}"),
                        }),
                    )
                } else {
                    None
                };
                return Ok(Outcome::Verified {
                    review: reviewed.files.clone(),
                    proof_review,
                    audit: output.join("audit.json"),
                    project,
                    writeup,
                    candidate: run.join(&evidence.candidate),
                    sha256: evidence.sha256.clone(),
                });
            }
            if workers.runtime.at_limit() {
                return Err(harness::budget::Exhausted.into());
            }
            if round == self.attempts {
                return Ok(Outcome::Unproved {
                    review: reviewed.files.clone(),
                    report: run.join("report.json"),
                    refuted_lemma: refuted.map(str::to_owned),
                });
            }
            if refuted.is_some() || self.decompose > 0 {
                (strategy, run) = self.proof_route(&proof_claim, dir, reviewed, &stop).await?;
            }
            round += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_can_share_spare_workers_before_the_backlog_drains() -> Result<()> {
        let mut batch = Batch::try_parse_from([
            "latex",
            "--packages",
            "lib",
            "--input",
            "q",
            "--run",
            "out",
            "--jobs",
            "6",
        ])?;
        let slots = batch.slots(30);
        assert_eq!((slots.active, slots.spare.available_permits()), (6, 0));
        batch.active_questions = NonZeroUsize::new(4);
        for (questions, expected) in [(30, 4), (4, 4), (3, 3), (1, 1)] {
            let slots = batch.slots(questions);
            assert_eq!(slots.active, expected);
            assert_eq!(slots.active + slots.spare.available_permits(), 6);
        }
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn an_unfinished_question_starts_its_next_round_at_once() -> Result<()> {
        let args = ["latex", "--packages", "lib", "--input", "q", "--run", "out"];
        let once = Batch::try_parse_from(args)?;
        let many = Batch::try_parse_from([&args[..], &["--rounds", "9"]].concat())?;
        let stop = CancellationToken::new();
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let limit = || Outcome::ProofLimit {
            review: ReviewFiles {
                decision: PathBuf::new(),
                translator_findings: None,
                strategy_findings: vec![],
            },
            ledger: PathBuf::new(),
        };
        // (batch, stop, minutes per round, round that spends the budget, expected rounds)
        for (batch, stop, minutes, spent, expected) in [
            (&once, &stop, 60, 0, 1),
            (&many, &stop, 60, 0, 9),
            (&many, &stop, 60, 4, 4),
            (&many, &stop, 1, 0, 3),
            (&many, &cancelled, 60, 0, 1),
        ] {
            let count = std::cell::Cell::new(0);
            batch
                .rounds("p001", stop, || {
                    count.set(count.get() + 1);
                    let last = count.get() == spent;
                    async move {
                        tokio::time::sleep(Duration::from_secs(60 * minutes)).await;
                        ensure!(last, "unproved");
                        Ok(limit())
                    }
                })
                .await;
            assert_eq!(count.get(), expected);
        }
        Ok(())
    }

    #[tokio::test]
    async fn only_saved_statements_queue_and_a_cancelled_recheck_yields_its_place() -> Result<()> {
        use futures::FutureExt;

        let slots = Slots {
            active: 3,
            spare: Semaphore::new(0),
            recheck: Semaphore::new(1),
        };
        let stop = CancellationToken::new();
        let first = slots.statement_check(true, &stop).await?;
        let cancel = stop.child_token();
        let second = slots.statement_check(true, &cancel);
        tokio::pin!(second);
        assert!(futures::poll!(&mut second).is_pending());
        let fresh = slots.statement_check(false, &stop);
        assert!(fresh.now_or_never().unwrap()?.is_none());
        cancel.cancel();
        assert!(second.now_or_never().unwrap().is_err());
        drop(first);
        let third = slots.statement_check(true, &stop);
        assert!(third.now_or_never().unwrap()?.is_some());
        Ok(())
    }

    #[test]
    fn tauceti_extends_the_mathlib_snapshot() -> Result<()> {
        let packages = |library| -> Result<BTreeMap<String, String>> {
            let profile = Profile {
                library,
                ..Profile::default()
            };
            let manifest: serde_json::Value = serde_json::from_str(profile.manifest())?;
            manifest["packages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|package| {
                    Ok((
                        package["name"].as_str().unwrap().into(),
                        package["rev"].as_str().unwrap().into(),
                    ))
                })
                .collect()
        };
        let profile: Profile = serde_json::from_str(r#"{"library":"tauceti"}"#)?;
        let mut extended = packages(profile.library)?;
        let rev = extended.remove("TauCeti").context("missing TauCeti")?;
        assert!(profile.lakefile().contains(&rev));
        assert_eq!(extended, packages(Library::Mathlib)?);
        Ok(())
    }

    #[test]
    fn a_worker_and_its_retry_share_the_same_proof_allowance() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let batch = Batch::try_parse_from([
            "latex",
            "--packages",
            "lib",
            "--run",
            "out",
            "--input",
            "p.tex",
            "--proof-tokens",
            "30",
            "--no-bearer-auth",
        ])?;
        let mut worker = batch.workers.runtime;
        assert!(!worker.at_limit());
        let path = dir.path().join("budget.json");
        worker.budget = harness::budget::OutputBudget::open(path.clone(), batch.proof_tokens)?;
        let optional = worker.for_exploration();
        assert_eq!(optional.model_client()?.budget.unwrap().remaining(), 20);
        assert_eq!(worker.model_client()?.budget.unwrap().remaining(), 30);
        fs::write(&path, br#"{"limit":30,"charged":30,"reported":15}"#)?;
        worker.budget = harness::budget::OutputBudget::open(path, batch.proof_tokens)?;
        assert!(worker.at_limit());
        assert!(worker.clone().model_client()?.budget.unwrap().exhausted());
        Ok(())
    }

    #[test]
    fn a_decomposition_needs_a_root_and_one_source_of_inputs() {
        let parse = |opts: &str| {
            Batch::try_parse_from(
                ["latex", "--packages", "lib", "--run", "out"]
                    .into_iter()
                    .chain(opts.split_whitespace()),
            )
        };
        for valid in [
            "--input p.tex",
            "--input p.tex --references notes",
            "--input p.tex --writeups edition",
            "--input p.tex --decompose 3 --challenge-stalled",
            "--input p.tex --decompose 4 --review-lemmas",
            "--input p.tex --library core",
            "--input p.tex --library tauceti",
            "--plan plan.json --task root --input p.tex",
            "--repo src --plan plan.json --task root",
            "--repo src --plan plan.json --task root --decision reviewed.json",
        ] {
            let args = parse(valid).unwrap();
            assert_eq!(args.workers.runtime.model, "deepseek-flash");
            assert_eq!(args.library == Library::Core, valid.ends_with("core"));
            assert_eq!(args.library == Library::TauCeti, valid.ends_with("tauceti"));
        }
        for invalid in [
            "",
            "--repo src",
            "--repo src --plan plan.json --task root --references notes",
            "--plan plan.json --task root",
            "--plan plan.json --input p.tex",
            "--plan plan.json --task root --input p.tex --library core",
            "--repo src --input p.tex --plan plan.json --task root",
            "--input p.tex --attempts 0",
            "--input p.tex --proof-tokens 0",
            "--input p.tex --review-lemmas",
            "--input p.tex --seconds 0",
            "--input p.tex --decision reviewed.json",
            "--input p.tex --writeups edition --review-only",
        ] {
            assert!(parse(invalid).is_err(), "{invalid}");
        }
    }
}
