//! CLI entry point. Run it from the repository root: the `--beam-skill`
//! default is a relative path.
//!
//! Exits 0 for a verified proof or a finished report, 2 when no lead
//! completes the workflow, and 1 on a usage or runtime error.

use anyhow::{Context, Result};
use clap::Parser;
use harness::agent::AgentConfig;
use harness::responses::{Client, ModelConfig, Wire, headers_from_env, read_key};
use harness::runtime;
use harness::sandbox::{Local, SandboxSpec};
use harness::search::Harness;
use harness::workflow::{Guides, Workflow};
use harness::{prompt, proof_files, trace, verify, writeup};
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
#[derive(Parser, Debug)]
#[command(version)]
struct Cli {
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
    /// The agent image's prepared `.lake/packages`, extracted to the host.
    #[arg(long)]
    packages: PathBuf,
    /// Image containing the Lean SDK and native Beam runtime.
    #[arg(long, default_value = "eureka-lean:dev")]
    image: String,
    /// Execute attempts in TACC Pods using the supplied trusted scripts/tapis-pod.py.
    #[arg(long)]
    tapis_backend: Option<PathBuf>,
    /// Where attempts run: one Docker container each, or local processes on a
    /// host that is itself a disposable container with the image's runtime.
    #[arg(long, value_enum, default_value_t = SandboxKind::Docker)]
    sandbox: SandboxKind,
    /// With --sandbox local, run attempt commands as this user (the harness must be root).
    #[arg(long, value_name = "UID:GID", value_parser = parse_user)]
    sandbox_user: Option<(u32, u32)>,
    /// Docker network; use an internal network to enable optional retrieval.
    #[arg(long, default_value = "none")]
    network: String,
    /// Memory limit per sandbox.
    #[arg(long, default_value_t = 12 * 1024)]
    memory_mib: u64,
    /// CPU limit per sandbox.
    #[arg(long, default_value_t = 2.0)]
    cpus: f32,
    /// Model endpoint (defaults to https://api.deepseek.com). Required with custom headers.
    #[arg(long)]
    base_url: Option<String>,
    #[arg(long, default_value = "deepseek-flash")]
    model: String,
    /// Provider API: the Responses API, Chat Completions for servers without it, or
    /// Amazon Bedrock's Converse API (with --base-url https://bedrock-runtime.REGION.amazonaws.com).
    #[arg(long, value_enum, default_value_t = Wire::Responses)]
    wire_api: Wire,
    /// Do not send an Authorization: Bearer header to the model provider.
    #[arg(long)]
    no_bearer_auth: bool,
    /// Read the API key from this file, again before every model request, so a key
    /// that is replaced during a long run keeps working.
    #[arg(long, conflicts_with = "no_bearer_auth")]
    api_key_file: Option<PathBuf>,
    /// Add a model-provider header whose value is read from an environment variable.
    /// Repeat as needed, e.g. --header-env X-Tapis-Token=TAPIS_TOKEN.
    #[arg(
        long = "header-env",
        value_name = "HEADER=ENV_VAR",
        requires = "base_url"
    )]
    header_env: Vec<String>,
    /// Reasoning effort: low, high, max. With --wire-api chat, a number such as 60
    /// is sent as a number, for servers that take an effort budget, and an empty
    /// value sends none.
    #[arg(long, default_value = "high")]
    effort: String,
    #[arg(long, default_value_t = 60)]
    max_turns: usize,
    /// With --workflow golf, verify a shorter saved candidate when the lead exhausts its turns.
    #[arg(long, conflicts_with = "verify_only")]
    verify_shorter_at_limit: bool,
    /// Output token cap per model turn (reasoning included).
    #[arg(long, default_value_t = 32_768)]
    max_output_tokens: u32,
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
    /// Require output-text token logprobs; missing scores are an error. Disable with =false.
    #[arg(long, default_value_t = true, action = clap::ArgAction::Set,
          num_args = 0..=1, default_missing_value = "true", require_equals = true)]
    logprobs: bool,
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
    /// Lean Beam skill directory (SKILL.md plus references), used as the workflow.
    #[arg(long, default_value = "lean-beam/skills/lean-beam")]
    beam_skill: PathBuf,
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
enum SandboxKind {
    Docker,
    Local,
}

fn parse_user(text: &str) -> Result<(u32, u32), String> {
    text.split_once(':')
        .and_then(|(uid, gid)| Some((uid.parse().ok()?, gid.parse().ok()?)))
        .ok_or_else(|| format!("expected UID:GID, found `{text}`"))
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
                (self.tapis_backend.is_none() && self.sandbox == SandboxKind::Docker)
                    || self.network == "none",
                "custom Docker networks are local to the Docker backend"
            );
            anyhow::ensure!(
                self.tapis_backend.is_none() || self.sandbox == SandboxKind::Docker,
                "choose either --tapis-backend or --sandbox local"
            );
            anyhow::ensure!(
                self.sandbox_user.is_none() || self.sandbox == SandboxKind::Local,
                "--sandbox-user requires --sandbox local"
            );
            anyhow::ensure!(
                !self.logprobs || self.wire_api != Wire::Converse,
                "the Converse API returns no logprobs; pass --logprobs=false"
            );
        }
        Ok(())
    }

    fn model_client(&self) -> Result<Client> {
        let api_key = if self.no_bearer_auth {
            String::new()
        } else if let Some(file) = &self.api_key_file {
            read_key(file)?
        } else {
            std::env::var("DEEPSEEK_API_KEY")
                .or_else(|_| std::env::var("OPENAI_API_KEY"))
                .context("set DEEPSEEK_API_KEY or OPENAI_API_KEY, or pass --no-bearer-auth")?
        };
        Client::new_with_headers(
            ModelConfig {
                wire: self.wire_api,
                base_url: self
                    .base_url
                    .as_deref()
                    .unwrap_or("https://api.deepseek.com")
                    .to_owned(),
                api_key,
                api_key_file: self.api_key_file.clone(),
                model: self.model.clone(),
                effort: self.effort.clone(),
                max_output_tokens: self.max_output_tokens,
                logprobs: self.logprobs,
                idle_timeout: Duration::from_secs(60 * 60),
                max_attempts: 5,
            },
            !self.no_bearer_auth,
            headers_from_env(&self.header_env)?,
        )
    }
}

#[tokio::main]
async fn main() -> Result<ExitCode> {
    dispatch(Cli::try_parse()).await
}

async fn dispatch(arguments: Result<Cli, clap::Error>) -> Result<ExitCode> {
    match arguments {
        Ok(cli) => run(cli).await,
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
    let packages = cli
        .packages
        .canonicalize()
        .with_context(|| format!("open prepared packages {}", cli.packages.display()))?;
    runtime::validate_packages(&template, &packages)?;
    let mut verifier = verify::LeanVerifier::from_template(&template)?;
    verifier.deps = Some(packages.clone());
    let (primary, mut additional) =
        proof_files::scope(&template, cli.target.as_deref(), &verifier.challenge_path())?;
    if cli.workflow.writes_up() {
        additional.insert(worktrees::RelPath::new(writeup::WRITEUP)?);
    }
    let multi = !additional.is_empty();
    let instructions_files = std::iter::once(&primary)
        .chain(&additional)
        .map(|p| p.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let challenge = if cli.workflow.reads_problem() {
        anyhow::ensure!(
            template.join(writeup::PROBLEM).is_file(),
            "the {} workflow needs {} in the template",
            cli.workflow.name(),
            writeup::PROBLEM
        );
        writeup::PROBLEM.to_owned()
    } else {
        verifier.challenge_path()
    };
    let mut options = Options {
        additional_targets: additional,
        ..Options::default()
    };
    // Beam keeps per-attempt session state in .beam; it isn't part of the project.
    options.excluded_names.insert(".beam".into());
    let verifier = Arc::new(verifier);
    let pool = Pool::create(&template, &cli.store, options, verifier.clone())?;
    if cli.workflow.accepts_proof() || cli.verify_only.is_some() {
        verifier
            .prepare(&pool)
            .context("prepare trusted reference before starting attempts")?;
    }
    let task = pool.task(primary)?;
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
        println!("VERIFIED {}", published_path(&published, multi).display());
        return Ok(ExitCode::SUCCESS);
    }
    let client = cli.model_client()?;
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
    let local = (cli.sandbox == SandboxKind::Local).then_some(Local {
        user: cli.sandbox_user,
    });
    // Only Docker attempts start from the image; others have its runtime installed.
    let image = if tapis.is_some() || local.is_some() {
        cli.image.clone()
    } else {
        runtime::validate_image(&cli.image, &template)
            .await
            .with_context(|| format!("validate Docker image {}", cli.image))?
    };
    // A seed only sets the starting file; the conversation starts fresh.
    let seed = cli
        .seed
        .as_ref()
        .map(|p| proof_files::load(&task, p).with_context(|| format!("load seed {}", p.display())))
        .transpose()?;
    let guides = Arc::new(
        Guides::load(&cli.beam_skill)
            .with_context(|| format!("load Beam skill {}", cli.beam_skill.display()))?,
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
            memory_mib: cli.memory_mib,
            cpus: cli.cpus,
            pids: 512,
            env: runtime::env(),
            tools: match cli.tools_image.as_deref().zip(cli.tools_network.as_deref()) {
                Some((image, network)) => {
                    Some(runtime::controller_tools(image, network, Path::new("docker")).await?)
                }
                None => None,
            },
            local,
        },
        trace: Arc::new(trace::Trace::open(&cli.trace)?),
        agent: AgentConfig {
            max_turns: cli.max_turns,
            cache_dir: cli.cache_dir,
            capture_requests: cli.capture_requests,
            dont_give_up: cli.dont_give_up,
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
        stop: CancellationToken::new(),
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
    let stop = harness.stop.clone();
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let signals = tokio::spawn(async move {
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = terminate.recv() => {} }
        // Cancel instead of exiting so every attempt can stop its container
        // and save its candidate.
        eprintln!("stopping agents; saving candidates and joining children");
        stop.cancel();
    });
    let result = harness
        .independent(cli.agents, &prompt, seed.as_ref())
        .await;
    signals.abort();
    match result? {
        (Some(published), _) => {
            println!("VERIFIED {}", published_path(&published, multi).display());
            println!("{}", published.report()?);
            Ok(ExitCode::SUCCESS)
        }
        (None, reports) if !reports.is_empty() => {
            for path in reports {
                println!("REPORT {}", path.display());
            }
            Ok(ExitCode::SUCCESS)
        }
        _ => {
            eprintln!("no agent completed the {} workflow", cli.workflow.name());
            Ok(ExitCode::from(2))
        }
    }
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
