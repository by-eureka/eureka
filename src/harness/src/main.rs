//! CLI entry point. Run it from the repository root: the `--beam-skill`
//! default is a relative path.
//!
//! Exits 0 for a verified proof or a finished report, 2 when no lead
//! completes the workflow, and 1 on a usage or runtime error.

use anyhow::{Context, Result};
use clap::{CommandFactory, FromArgMatches, Parser};
mod swarm;
use harness::agent::AgentConfig;
use harness::responses::{Auth, Client, ModelConfig, Wire, headers_from_env};
use harness::runtime;
use harness::sandbox::SandboxSpec;
use harness::search::{Harness, SwarmTask};
use harness::workflow::{Guides, Workflow};
use harness::{prompt, proof_files, trace, verify};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use worktrees::{Options, Pool, Published, Task};

/// Prove the theorems of a Lean project template with parallel LLM agents.
///
/// Each attempt runs Beam in a separate Docker sandbox or TACC pod.
#[derive(Parser, Debug, Clone)]
#[command(version)]
struct Cli {
    #[command(flatten)]
    runtime: WorkerOptions,
    /// Trusted Lean project in the agent image's layout (Proofs/Challenge.lean,
    /// Proofs/Solution.lean, config.json, the image's lakefile and manifest).
    #[arg(long)]
    template: PathBuf,
    /// Directory for pools, attempts and results (must exist; keep it private).
    #[arg(long)]
    store: PathBuf,
    /// Primary proof file (first manifest entry, or Proofs/Solution.lean for legacy templates).
    #[arg(long)]
    target: Option<String>,
    /// Number of independent top-level agents.
    #[arg(short = 'n', long, default_value_t = 1)]
    agents: usize,
    /// Execute attempts in TACC Pods using the supplied trusted scripts/tapis-pod.py.
    #[arg(long)]
    tapis_backend: Option<PathBuf>,
    /// Docker network; use an internal network to enable optional retrieval.
    #[arg(long, default_value = "none")]
    network: String,
    /// With --workflow golf, verify a shorter saved candidate when the lead exhausts its turns.
    #[arg(long, conflicts_with = "verify_only")]
    verify_shorter_at_limit: bool,
    /// Disable the sandboxed shell tool.
    #[arg(long)]
    no_shell: bool,
    /// Memoize model responses here (replays identical requests for free).
    #[arg(long)]
    cache_dir: Option<PathBuf>,
    /// Save requests, responses and stream events (no headers). Disable explicitly with =false.
    #[arg(long, default_value_t = true, action = clap::ArgAction::Set,
          num_args = 0..=1, default_missing_value = "true", require_equals = true)]
    capture_requests: bool,
    /// Extra stdio MCP server JSON config (name, command, args).
    /// Runs in the attempt sandbox unless --tools-image selects the controller.
    #[arg(long)]
    mcp: Vec<PathBuf>,
    /// Run extra MCP servers on the controller for network-isolated TACC pods.
    #[arg(long, requires_all = ["tapis_backend", "tools_network", "mcp"])]
    tools_image: Option<String>,
    /// Internal Docker network connecting the tools image to retrieval.
    #[arg(long, requires = "tools_image")]
    tools_network: Option<String>,
    /// Seed each lead with a saved target file or multi-file candidate directory, keeping the trusted template unchanged.
    #[arg(long)]
    seed: Option<PathBuf>,
    /// Reverify a saved file or multi-file candidate directory without calling a model or starting an agent sandbox.
    #[arg(long, conflicts_with = "seed")]
    verify_only: Option<PathBuf>,
    /// JSONL trace file.
    #[arg(long, default_value = "harness-trace.jsonl")]
    trace: PathBuf,
    /// Select the Lean development workflow. Regular runs prove every configured theorem.
    #[arg(long, value_enum, default_value = "autoprove")]
    workflow: Workflow,
    /// The original configured theorem to negate in a disprove run (required if ambiguous).
    #[arg(long, value_name = "THEOREM")]
    refute: Option<String>,
    /// Override the first user message given to each top-level agent.
    #[arg(long)]
    prompt: Option<String>,
    /// Continue text-only replies until submit/finish or the turn limit; encourage persistence.
    #[arg(long)]
    dont_give_up: bool,
    /// Set for swarm tasks, whose proofs have to pass the release audit later.
    #[arg(skip)]
    for_release: bool,
}

#[derive(clap::Args, Clone, Debug)]
struct WorkerOptions {
    #[arg(skip)]
    tokens: Option<harness::responses::TokenLog>,
    #[arg(skip)]
    budget: Option<harness::budget::OutputBudget>,
    #[arg(skip)]
    library: Option<harness::agent::research::Library>,
    /// The agent image's prepared `.lake/packages`, extracted to the host.
    #[arg(long)]
    packages: PathBuf,
    /// Image containing the Lean SDK and native Beam runtime.
    #[arg(long, default_value = "eureka-lean:dev")]
    image: String,
    /// Memory limit per sandbox.
    #[arg(long, default_value_t = 12 * 1024)]
    memory_mib: u64,
    /// CPU limit per sandbox.
    #[arg(long, default_value_t = 2.0)]
    cpus: f32,
    /// Model endpoint (defaults to https://api.deepseek.com). Required with custom headers.
    #[arg(long, required_if_eq("wire_api", "converse"))]
    base_url: Option<String>,
    /// Model API. Bedrock Converse needs a regional runtime base URL and --logprobs=false.
    #[arg(long, value_enum, default_value_t = Wire::Responses)]
    wire_api: Wire,
    /// Reread a bearer key on the controller before every HTTP request, including retries.
    #[arg(long, conflicts_with = "no_bearer_auth")]
    api_key_file: Option<PathBuf>,
    #[arg(long, default_value = "deepseek-flash")]
    model: String,
    /// Do not send an Authorization: Bearer header to the model provider.
    #[arg(long)]
    no_bearer_auth: bool,
    /// Add a model-provider header whose value is read from an environment variable.
    /// Repeat as needed, e.g. --header-env X-Tapis-Token=TAPIS_TOKEN.
    #[arg(
        long = "header-env",
        value_name = "HEADER=ENV_VAR",
        requires = "base_url"
    )]
    header_env: Vec<String>,
    /// Reasoning effort. Chat also accepts a numeric budget or an empty value to omit it.
    #[arg(long, default_value = "high")]
    effort: String,
    #[arg(long, default_value_t = 60)]
    max_turns: usize,
    /// End a Lean attempt after this many consecutive clipped replies with no message
    /// or tool call. Defaults to 4 in the swarm and 0 (disabled) otherwise.
    #[arg(long)]
    max_empty_turns: Option<usize>,
    /// Output token cap per model turn (reasoning included).
    #[arg(long, default_value_t = 32_768)]
    max_output_tokens: u32,
    /// Require output-text token logprobs; missing scores are an error. Disable with =false.
    #[arg(long, default_value_t = true, action = clap::ArgAction::Set,
          num_args = 0..=1, default_missing_value = "true", require_equals = true)]
    logprobs: bool,
    /// Lean Beam skill directory (SKILL.md plus references), used as the workflow.
    #[arg(long, default_value = "lean-beam/skills/lean-beam")]
    beam_skill: PathBuf,
}

impl Cli {
    fn validate(&self) -> Result<()> {
        anyhow::ensure!(
            !self.verify_shorter_at_limit || self.workflow == Workflow::Golf,
            "--verify-shorter-at-limit requires --workflow golf"
        );
        anyhow::ensure!(
            self.refute.is_none() || self.workflow == Workflow::Disprove,
            "--refute requires --workflow disprove"
        );
        if self.verify_only.is_none() {
            anyhow::ensure!(self.agents > 0, "--agents must be positive");
            anyhow::ensure!(
                self.tapis_backend.is_none() || self.network == "none",
                "custom Docker networks are local to the Docker backend"
            );
        }
        Ok(())
    }
}

impl WorkerOptions {
    fn at_limit(&self) -> bool {
        self.budget.as_ref().is_some_and(|b| b.exhausted())
    }

    fn model_client(&self) -> Result<Client> {
        let base_url = self
            .base_url
            .as_deref()
            .unwrap_or("https://api.deepseek.com");
        let auth = if self.no_bearer_auth {
            Auth::None
        } else if let Some(file) = &self.api_key_file {
            Auth::KeyFile(file.clone())
        } else {
            Auth::Bearer(self.wire_api.bearer_key(base_url)?)
        };
        let mut client = Client::new_with_headers(
            ModelConfig {
                base_url: base_url.to_owned(),
                wire: self.wire_api,
                auth,
                model: self.model.clone(),
                effort: self.effort.clone(),
                max_output_tokens: self.max_output_tokens,
                logprobs: self.logprobs,
                idle_timeout: Duration::from_secs(60 * 60),
                max_attempts: 5,
            },
            headers_from_env(&self.header_env)?,
        )?;
        client.budget.clone_from(&self.budget);
        client.tokens.clone_from(&self.tokens);
        Ok(client)
    }
}

#[tokio::main]
async fn main() -> Result<ExitCode> {
    dispatch(command().try_get_matches()).await
}

fn command() -> clap::Command {
    Cli::command()
        .subcommand(swarm::command())
        .subcommand_negates_reqs(true)
        .args_conflicts_with_subcommands(true)
}

async fn dispatch(arguments: Result<clap::ArgMatches, clap::Error>) -> Result<ExitCode> {
    match arguments {
        Ok(matches) => {
            if let Some(args) = matches.subcommand_matches("swarm") {
                swarm::dispatch(args, CancellationToken::new()).await?;
                return Ok(ExitCode::SUCCESS);
            }
            run(Cli::from_arg_matches(&matches)?).await
        }
        Err(error) => {
            // The editor reserves 2 for a run that started but had no completed lead.
            let status = if error.use_stderr() {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            };
            error.print()?;
            Ok(status)
        }
    }
}

async fn run(cli: Cli) -> Result<ExitCode> {
    let stop = CancellationToken::new();
    let signals = cli
        .verify_only
        .is_none()
        .then(|| listen_for_shutdown(stop.clone()))
        .transpose()?;
    let result = run_worker(cli, None, stop).await;
    if let Some(signals) = signals {
        signals.abort();
    }
    Ok(match result? {
        Completion::Incomplete => ExitCode::from(2),
        Completion::Verified(_) | Completion::Reported(_) => ExitCode::SUCCESS,
    })
}

enum Completion {
    Verified(PathBuf),
    Reported(Vec<PathBuf>),
    Incomplete,
}

async fn run_worker(
    cli: Cli,
    swarm: Option<SwarmTask>,
    stop: CancellationToken,
) -> Result<Completion> {
    cli.validate()?;
    let template = cli
        .template
        .canonicalize()
        .with_context(|| format!("open template {}", cli.template.display()))?;
    let refutation = if cli.workflow == Workflow::Disprove {
        Some(verify::refutation_template(
            &template,
            cli.refute.as_deref(),
        )?)
    } else {
        None
    };
    let template = refutation
        .as_ref()
        .map_or(template, |dir| dir.path().join("project"));
    let packages =
        cli.runtime.packages.canonicalize().with_context(|| {
            format!("open prepared packages {}", cli.runtime.packages.display())
        })?;
    runtime::validate_packages(&template, &packages)?;
    let mut verifier = verify::LeanVerifier::from_template(&template)?;
    verifier.deps = Some(packages.clone());
    verifier.for_release = cli.for_release;
    let (primary, additional) =
        proof_files::scope(&template, cli.target.as_deref(), &verifier.challenge_path())?;
    let multi = !additional.is_empty();
    let instructions_files = std::iter::once(&primary)
        .chain(&additional)
        .map(|p| p.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let challenge = verifier.challenge_path();
    let mut options = Options {
        additional_targets: additional,
        ..Options::default()
    };
    // Beam keeps per-attempt session state in .beam; it isn't part of the project.
    options.excluded_names.insert(".beam".into());
    let verifier = Arc::new(verifier);
    let pool = Pool::create(&template, &cli.store, options, verifier)?;
    let task = pool.task(primary)?;
    // A swarm lead builds the reference alongside its private workspace.
    // A replay has no worker. Standalone runs share one export across leads.
    if cli.verify_only.is_some() || (swarm.is_none() && cli.workflow.accepts_proof()) {
        harness::search::prepare_verifier(&task).await?;
    }
    let run_id = pool
        .store()
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "run".into());
    eprintln!("pool: {}", pool.store().display());

    let artifacts = pool.store().join("attempts");
    std::fs::create_dir(&artifacts)?;
    if let Some(candidate) = &cli.verify_only {
        // Re-check a saved file. No model or sandbox is involved, so this
        // happens before the API key is read.
        let published = reverify(&task, candidate, &artifacts).await?;
        let path = published_path(&published, multi);
        println!("VERIFIED {}", path.display());
        return Ok(Completion::Verified(path));
    }
    let client = cli.runtime.model_client()?;
    let tapis = cli
        .tapis_backend
        .as_ref()
        .map(|backend| -> Result<_> {
            Ok(harness::tapis::TapisSpec {
                backend: backend
                    .canonicalize()
                    .with_context(|| format!("open Tapis backend {}", backend.display()))?,
                artifacts: artifacts.clone(),
            })
        })
        .transpose()?;
    let image = if tapis.is_some() || swarm.is_some() {
        // The swarm validated and pinned its shared image before dispatch.
        cli.runtime.image.clone()
    } else {
        runtime::validate_image(&cli.runtime.image, &template)
            .await
            .with_context(|| format!("validate Docker image {}", cli.runtime.image))?
    };
    // A seed only sets the starting file; the conversation starts fresh.
    let seed = cli
        .seed
        .as_ref()
        .map(|p| proof_files::load(&task, p).with_context(|| format!("load seed {}", p.display())))
        .transpose()?;
    let guides = Arc::new(
        Guides::load(&cli.runtime.beam_skill)
            .with_context(|| format!("load Beam skill {}", cli.runtime.beam_skill.display()))?,
    );
    let harness = Arc::new(Harness {
        task,
        client,
        sandbox: SandboxSpec {
            image,
            tapis,
            network: cli.network,
            packages,
            run_id,
            memory_mib: cli.runtime.memory_mib,
            cpus: cli.runtime.cpus,
            pids: 512,
            env: runtime::env(),
            tools: match cli.tools_image.as_deref().zip(cli.tools_network.as_deref()) {
                Some((image, network)) => {
                    Some(runtime::controller_tools(image, network, Path::new("docker")).await?)
                }
                None => None,
            },
        },
        trace: Arc::new(
            trace::Trace::open(&cli.trace)?.with_agent(swarm.as_ref().map(|s| s.agent.clone())),
        ),
        agent: AgentConfig {
            max_turns: cli.runtime.max_turns,
            max_empty_turns: cli.runtime.max_empty_turns.unwrap_or(if swarm.is_some() {
                4
            } else {
                0
            }),
            cache_dir: cli.cache_dir,
            capture_requests: cli.capture_requests,
            dont_give_up: cli.dont_give_up,
            remind_at_limit: swarm.is_some(),
        },
        instructions: {
            let mut instructions = prompt::instructions(
                &template,
                &instructions_files,
                &challenge,
                cli.workflow,
                &guides,
            )?;
            if cli.dont_give_up && !cli.workflow.accepts_report() {
                instructions.push_str("\nContinue working on the proof until submission or the turn limit. When stuck, change the proof strategy.");
            }
            instructions
        },
        workflow: cli.workflow,
        verify_shorter_at_limit: cli.verify_shorter_at_limit,
        guides,
        shell: !cli.no_shell,
        shell_timeout: Duration::from_secs(300),
        stop,
        swarm,
        artifacts,
        next_id: AtomicU64::new(1),
        extra_servers: cli
            .mcp
            .iter()
            .map(|path| {
                harness::beam::ExtraServer::load(path)
                    .with_context(|| format!("load MCP server {}", path.display()))
            })
            .collect::<Result<_>>()?,
        usage: Default::default(),
    });

    let prompt = cli.prompt.unwrap_or_else(|| {
        format!(
            "Run the {} workflow on {}. Read the assigned files and use Lean to check your work.",
            cli.workflow.name(),
            instructions_files
        )
    });
    trace::artifact(
        &pool.store().join("workflow.json"),
        &serde_json::to_vec(&serde_json::json!({
            "workflow": cli.workflow.name(),
            "task": prompt,
            "target": harness.task.target().as_str(),
        }))?,
    )?;
    let result = harness
        .independent(cli.agents, &prompt, seed.as_ref())
        .await;
    match result? {
        (Some(published), _) => {
            let path = published_path(&published, multi);
            println!("VERIFIED {}", path.display());
            println!("{}", published.report()?);
            Ok(Completion::Verified(path))
        }
        (None, reports) if !reports.is_empty() => {
            for path in &reports {
                println!("REPORT {}", path.display());
            }
            Ok(Completion::Reported(reports))
        }
        _ => {
            eprintln!("no agent completed the {} workflow", cli.workflow.name());
            Ok(Completion::Incomplete)
        }
    }
}

fn listen_for_shutdown(stop: CancellationToken) -> Result<tokio::task::JoinHandle<()>> {
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    Ok(tokio::spawn(async move {
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = terminate.recv() => {} }
        // Cancel instead of exiting so every attempt can stop its container
        // and save its candidate.
        eprintln!("stopping agents; saving candidates and joining children");
        stop.cancel();
    }))
}

fn published_path(published: &Published, multi: bool) -> PathBuf {
    if multi {
        published.root()
    } else {
        published.file()
    }
}

async fn reverify(task: &Task, candidate: &Path, artifacts: &Path) -> Result<Published> {
    let files = proof_files::load(task, candidate)?;
    let dir = artifacts.join("reverification");
    std::fs::create_dir(&dir)?;
    let attempt = task.attempt("reverification")?;
    for (path, source) in files {
        worktrees::replace_beneath(&attempt.root(), &path, source.as_bytes())?;
    }
    let frozen = attempt.freeze()?;
    let candidate = proof_files::save(&frozen, &dir)?;
    let result = harness::search::verify_candidate(frozen, &dir).await;
    let receipt = dir.join("result.json");
    trace::artifact(
        &receipt,
        &serde_json::to_vec_pretty(&serde_json::json!({
            "status": match &result { Ok(_) => "verified", Err(worktrees::Error::Rejected(_)) => "rejected", Err(_) => "failed" },
            "detail": result.as_ref().err().map(ToString::to_string), "candidate": candidate
        }))?,
    )
    .with_context(|| match &result {
        Ok(_) => format!("write {} after successful verification", receipt.display()),
        Err(error) => format!("write {} after {error}", receipt.display()),
    })?;
    let published = match task.publish(result?)? {
        worktrees::PublishOutcome::Committed(p) | worktrees::PublishOutcome::AlreadyWon(p) => p,
    };
    Ok(published)
}

#[cfg(test)]
#[path = "../tests/unit/cli.rs"]
mod tests;
