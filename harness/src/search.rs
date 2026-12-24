//! Runs the leads and their helpers, verifies submissions, publishes the winner.
//!
//! `run_attempt` takes every attempt through the same steps: copy the template,
//! write the seed, start and attach a sandbox, run the agent, cancel and join
//! its helpers, stop the sandbox, freeze and save the declared proof files, and
//! verify a submission or an eligible lead's last draft at the turn limit.
//! The file is frozen only after every writer
//! has stopped, and saved before the verifier runs. Helpers never publish; the
//! lead gets their proof sources back. Attempts save their files under
//! `<pool>/attempts/<id>/`, which no sandbox can see.
use crate::agent::{self, AgentConfig, Outcome, Termination};
use crate::beam::{Beam, ExtraServer, ToolSpec};
use crate::proof_files::{self, MAX_FILE, Sources};
use crate::responses::{Client, Usage};
use crate::runtime;
use crate::sandbox::{Sandbox, SandboxSpec};
use crate::tools::{
    ApplyPatch, BeamTool, Ctx, ExtraTool, Finish, FinishReport, LeanCheck, ReadFile, ReadGuide,
    Role, Shell, Submit, Tool, WriteFile, sync_file,
};
use crate::trace::{Trace, artifact, json_artifact};
use crate::workflow::{Guides, Workflow};
use anyhow::{Context, Result, anyhow, bail};
use futures::future::BoxFuture;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use worktrees::{Error, Frozen, PublishOutcome, Published, Task, Verified};

const SLOW_START: &str = "\n\nLean could not finish checking the starting file in time, so its session was reset. \
    The file may hold a command that never ends, such as a large `#eval`. Read the file and remove or shrink that command before you sync.";

fn source_lines(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&byte| byte == b'\n').count()
        + usize::from(!bytes.is_empty() && !bytes.ends_with(b"\n"))
}

fn append_attempt_error(error: &mut Option<String>, detail: String) {
    if let Some(existing) = error {
        existing.push('\n');
        existing.push_str(&detail);
    } else {
        *error = Some(detail);
    }
}

/// A swarm lead owns the board identity and the assignment tools. All
/// descendants draw from the same helper budget, including nested calls.
pub struct SwarmTask {
    pub agent: crate::coordination::Agent,
    pub library: Option<agent::research::Library>,
    pub tools: Vec<Arc<dyn Tool>>,
    pub helper_budget: AtomicUsize,
    pub helper_model: Option<String>,
}

/// Everything the attempts of one run share. Per-attempt state is in tools::Ctx.
pub struct Harness {
    pub task: Task,
    pub swarm: Option<SwarmTask>,
    pub client: Client,
    pub sandbox: SandboxSpec,
    pub trace: Arc<Trace>,
    pub agent: AgentConfig,
    pub instructions: String,
    pub workflow: Workflow,
    pub verify_shorter_at_limit: bool,
    pub guides: Arc<Guides>,
    pub shell: bool,
    pub shell_timeout: Duration,
    pub stop: CancellationToken,
    /// Total across all leads and helpers.
    pub usage: Mutex<Usage>,
    pub artifacts: PathBuf,
    pub next_id: AtomicU64,
    pub extra_servers: Vec<ExtraServer>,
}

/// How an attempt ended. `termination` is why the conversation stopped;
/// `verdict` is what happened to the saved file afterwards.
pub struct AttemptResult {
    pub workflow: Workflow,
    pub id: String,
    pub label: String,
    pub turns: usize,
    pub usage: Usage,
    pub verdict: Verdict,
    pub termination: Termination,
    pub note: Option<String>,
    pub last_message: Option<String>,
    pub target_text: Option<String>,
    pub files: Sources,
    pub candidate: Option<PathBuf>,
    pub artifacts: PathBuf,
}

/// `Finished` means a helper called `finish`. Only `Verified` can be published.
pub enum Verdict {
    NotSubmitted,
    Reported,
    Finished,
    Verified(Verified),
    Rejected(String),
    Failed(String),
    CleanupFailed { root: PathBuf, error: String },
}

impl AttemptResult {
    fn capture(&mut self, frozen: &Frozen, role: Role) -> Result<()> {
        self.candidate = Some(proof_files::save(frozen, &self.artifacts)?);
        let mut handoff = Sources::new();
        let mut primary = None;
        for (path, bytes) in frozen.files() {
            let text =
                std::str::from_utf8(bytes).with_context(|| format!("{path} is not valid UTF-8"))?;
            if path == frozen.target() {
                primary = Some(text.to_owned());
            }
            if role == Role::Subagent && frozen.files().len() > 1 {
                handoff.insert(path.clone(), text.to_owned());
            }
        }
        self.target_text = primary;
        self.files = handoff;
        Ok(())
    }

    /// Used for result.json, the attempt_end event and child handoffs.
    /// trace_report.py reads these fields.
    pub fn report(&self) -> Value {
        let (status, detail) = match &self.verdict {
            Verdict::Reported => ("reported", ""),
            Verdict::NotSubmitted => ("not_submitted", ""),
            Verdict::Finished => ("finished", ""),
            Verdict::Verified(v) => ("verified", v.report()),
            Verdict::Rejected(s) => ("rejected", s.as_str()),
            Verdict::Failed(s) => ("failed", s.as_str()),
            Verdict::CleanupFailed { error, .. } => ("cleanup_failed", error.as_str()),
        };
        let mut report = json!({"id": self.id, "label": self.label, "workflow": self.workflow.name(), "status": status, "detail": detail,
            "submitted": self.termination == Termination::Submitted, "turns": self.turns, "usage": self.usage,
            "termination": self.termination, "note": self.note, "last_message": self.last_message,
            "candidate": self.candidate});
        if let Verdict::CleanupFailed { root, error } = &self.verdict {
            report["root"] = json!(root);
            report["error"] = json!(error);
        }
        report
    }

    fn save_receipt(&self, report: &Value) -> Result<()> {
        let path = self.artifacts.join("result.json");
        artifact(&path, &serde_json::to_vec_pretty(report)?)
            .with_context(|| format!("write {}", path.display()))
    }

    fn record_end(&self, trace: &Trace) -> Result<()> {
        let report = self.report();
        self.save_receipt(&report)?;
        trace.event(&self.id, "attempt_end", report);
        trace.check()
    }
}

/// A lead owns one bounded set. Cancel cooperatively, then join; never abort
/// futures that may still own containers. Finished results remain on disk.
struct Children {
    running: JoinSet<Result<AttemptResult>>,
    stop: CancellationToken,
}
impl Children {
    async fn close(&mut self) -> Result<()> {
        self.stop.cancel();
        let mut error = None;
        while let Some(result) = self.running.join_next().await {
            if let Err(e) = result.map_err(anyhow::Error::from).and_then(|r| r) {
                error = Some(e);
            }
        }
        match error {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

/// Export can invoke Lake on a large import graph. Keep the runtime free to
/// service other workers' streams and cancellation while it runs.
pub async fn prepare_verifier(task: &Task) -> Result<()> {
    let task = task.clone();
    tokio::task::spawn_blocking(move || task.prepare_verifier())
        .await?
        .context("prepare trusted reference")
}

impl Harness {
    async fn build_workspace(&self, sandbox: &Sandbox, root: &Path, id: &str) -> Result<()> {
        if !root.join("proof-files.json").is_file() {
            return Ok(());
        }
        // Cold workspaces have no local .oleans for Beam to import.
        // A seed with a proof error can still be repaired by the model.
        let modules: Vec<_> = self
            .task
            .targets()
            .map(|p| {
                let name = p.as_str().strip_suffix(".lean").unwrap_or(p.as_str());
                format!("+{}", name.replace('/', "."))
            })
            .collect();
        let mut args = vec!["lake", "build"];
        args.extend(modules.iter().map(String::as_str));
        let build = sandbox.timed_command(&args, self.shell_timeout).await?;
        self.trace
            .event(id, "initial_build", json!({"output": build}));
        Ok(())
    }

    fn id(&self) -> String {
        // Unique within the run; labels come from the model and can repeat.
        format!(
            "attempt-{:06}",
            self.next_id.fetch_add(1, Ordering::Relaxed)
        )
    }

    fn tools(
        self: &Arc<Self>,
        ctx: &Ctx,
        children: Arc<tokio::sync::Mutex<Children>>,
    ) -> Vec<Arc<dyn Tool>> {
        let role = ctx.role;
        let mut tools: Vec<Arc<dyn Tool>> = ctx
            .beam
            .tools()
            .iter()
            .map(|t| Arc::new(BeamTool(t.clone())) as Arc<dyn Tool>)
            .collect();
        tools.extend([
            Arc::new(LeanCheck) as Arc<dyn Tool>,
            Arc::new(ReadFile),
            Arc::new(ReadGuide(self.guides.clone())),
        ]);
        if !self.workflow.inspects_source() {
            tools.push(Arc::new(ApplyPatch));
            tools.push(Arc::new(WriteFile));
        }
        if self.shell && self.workflow.accepts_proof() {
            tools.push(Arc::new(Shell {
                timeout: self.shell_timeout,
            }));
        }
        if let Some(peer) = &ctx.peer {
            tools.extend(crate::mail::tools(peer));
            tools.push(peer.tool());
        }
        if let Some(swarm) = &self.swarm {
            if let Some(library) = &swarm.library {
                tools.push(Arc::new(library.clone()));
            }
            if role == Role::Lead {
                tools.extend(swarm.tools.iter().cloned());
            }
        }
        let available = match &self.swarm {
            Some(swarm) => swarm.helper_budget.load(Ordering::Relaxed),
            None if role == Role::Lead && self.workflow.accepts_proof() => MAX_CHILDREN,
            None => 0,
        };
        if available > 0 {
            for action in [
                ChildAction::Spawn(available.min(MAX_CHILDREN)),
                ChildAction::Wait,
            ] {
                tools.push(Arc::new(Subagents {
                    harness: Arc::downgrade(self),
                    children: children.clone(),
                    action,
                }));
            }
        }
        if role == Role::Subagent {
            tools.push(Arc::new(Finish));
        } else {
            if self.workflow.accepts_proof() {
                tools.push(Arc::new(Submit));
            }
            if self.workflow.accepts_report() {
                tools.push(Arc::new(FinishReport(self.workflow)));
            }
        }
        tools
    }

    /// Run one attempt from setup to verification, cleaning up even on failure.
    /// Boxed because Subagents calls it recursively.
    pub fn run_attempt<'a>(
        self: &'a Arc<Self>,
        id: String,
        label: String,
        mut prompt: String,
        seed: Option<Sources>,
        role: Role,
        stop: CancellationToken,
    ) -> BoxFuture<'a, Result<AttemptResult>> {
        Box::pin(async move {
            let artifacts = self.artifacts.join(&id);
            std::fs::create_dir(&artifacts)?;
            let mut model = self.client.clone();
            if role == Role::Subagent
                && let Some(name) = self.swarm.as_ref().and_then(|s| s.helper_model.as_ref())
            {
                model.config.model.clone_from(name);
            }
            json_artifact(
                &artifacts.join("routing.json"),
                &json!({"model":model.config.model,"role":format!("{role:?}")}),
            )?;
            self.trace.event(
                &id,
                "attempt_start",
                json!({"label": label, "role": format!("{role:?}"), "artifacts": artifacts}),
            );
            let task = self.task.clone();
            let attempt_id = id.clone();
            // worktrees is synchronous and copies the whole project.
            let attempt = tokio::task::spawn_blocking(move || -> Result<_> {
                let attempt = task.attempt(attempt_id)?;
                if let Some(seed) = seed {
                    for (path, text) in seed {
                        anyhow::ensure!(
                            task.targets().any(|allowed| allowed == &path),
                            "invalid seed path {path}"
                        );
                        worktrees::replace_beneath(&attempt.root(), &path, text.as_bytes())?;
                    }
                }
                Ok(attempt)
            })
            .await??;
            let root = attempt.root();
            // Lean probes may perform IO. A source review only succeeds if its
            // frozen files still equal the operator's starting candidate.
            let mut baseline = Vec::new();
            if self.workflow.inspects_source() {
                for path in self.task.targets() {
                    baseline.push((
                        path.clone(),
                        worktrees::read_beneath(&root, path, MAX_FILE)?,
                    ));
                }
            }
            let starting_lines = if self.verify_shorter_at_limit && role == Role::Lead {
                let mut total = 0;
                for path in self.task.targets() {
                    total += source_lines(&worktrees::read_beneath(&root, path, MAX_FILE)?);
                }
                Some(total)
            } else {
                None
            };
            let children = Arc::new(tokio::sync::Mutex::new(Children {
                running: JoinSet::new(),
                stop: stop.child_token(),
            }));
            let mut sandbox = None;
            let mut note = None;
            // Errors in here still fall through to the cleanup below.
            let (mut outcome, startup_cleanup_failed) = match async {
                let s = Arc::new(Sandbox::create(&self.sandbox, &id, &root).await?);
                sandbox = Some(s.clone());
                let build = self.build_workspace(&s, &root, &id);
                if self.swarm.is_some() && role == Role::Lead && self.workflow.accepts_proof() {
                    // The trusted export uses the original contracts. The
                    // workspace uses verified proofs. Join both even on error.
                    let (reference, workspace) = tokio::join!(prepare_verifier(&self.task), build);
                    reference?;
                    workspace?;
                } else {
                    build.await?;
                }
                let beam = tokio::time::timeout(
                    Duration::from_secs(30),
                    Beam::spawn(runtime::mcp(&s), &s.work()),
                )
                .await
                .context("Beam startup timeout")??;
                let beam = Arc::new(beam);
                let ctx = Ctx {
                    id: id.clone(),
                    role,
                    peer: self
                        .swarm
                        .as_ref()
                        .filter(|s| role == Role::Lead && s.agent.has_peers())
                        .map(|s| s.agent.clone()),
                    root: root.clone(),
                    target: self.task.target().clone(),
                    proof_files: self.task.targets().cloned().collect(),
                    beam: beam.clone(),
                    sandbox: s.clone(),
                    trace: self.trace.clone(),
                    ending: Mutex::new(None),
                    artifacts: artifacts.clone(),
                    stop: stop.clone(),
                };
                // Resolve imports before the first paid request. Source diagnostics
                // remain available for repair; runtime/setup failures stop startup.
                // A file that runs too long is left for the model to repair.
                match sync_file(&ctx, &json!({"path": ctx.target.as_str()})).await {
                    Ok(Some(_)) => {}
                    Ok(None) => {
                        self.trace.event(&id, "initial_sync_timeout", json!({}));
                        prompt.push_str(SLOW_START);
                    }
                    Err(error) if self.workflow != Workflow::Diagnose => {
                        return Err(error.context("initial Lean workspace setup"));
                    }
                    Err(error) => self.trace.event(
                        &id,
                        "diagnose_initial_sync",
                        json!({"error":format!("{error:#}")}),
                    ),
                }
                let mut tools = self.tools(&ctx, children.clone());
                for config in &self.extra_servers {
                    let args: Vec<&str> = config.args.iter().map(String::as_str).collect();
                    let server = Arc::new(
                        tokio::time::timeout(
                            Duration::from_secs(30),
                            Beam::connect(
                                Sandbox::controller_tool(
                                    &self.sandbox,
                                    &id,
                                    &root,
                                    &config.command,
                                    &args,
                                )?
                                .unwrap_or_else(|| s.command(&config.command, &args)),
                                None,
                            ),
                        )
                        .await
                        .context("extra MCP startup timeout")??,
                    );
                    for spec in server.tools() {
                        if self.workflow.inspects_source() && !spec.read_only {
                            continue;
                        }
                        let mut named = spec.clone();
                        named.name = format!("mcp_{}_{}", config.name, spec.name);
                        anyhow::ensure!(
                            !tools.iter().any(|t| t.spec().name == named.name),
                            "duplicate MCP tool {}",
                            named.name
                        );
                        tools.push(Arc::new(ExtraTool {
                            spec: named,
                            original_name: spec.name.clone(),
                            server: server.clone(),
                        }));
                    }
                }
                let instructions = format!("{}\n\n{}", self.instructions, beam.instructions());
                let outcome =
                    agent::run(&model, &self.agent, &instructions, &prompt, &tools, &ctx).await;
                note = ctx
                    .ending
                    .lock()
                    .unwrap()
                    .take()
                    .and_then(crate::tools::Ending::note);
                Ok::<_, anyhow::Error>(outcome)
            }
            .await
            {
                Ok(outcome) => (outcome, false),
                Err(error) => (
                    Outcome {
                        error: Some(format!("startup: {error:#}")),
                        termination: Termination::StartupError,
                        ..Default::default()
                    },
                    error.is::<crate::sandbox::StartupCleanupFailed>(),
                ),
            };
            if let Err(error) = children.lock().await.close().await {
                append_attempt_error(&mut outcome.error, format!("child cleanup: {error:#}"));
            }
            self.usage.lock().unwrap().add(&outcome.usage);
            let mut result = AttemptResult {
                id: id.clone(),
                workflow: self.workflow,
                label,
                turns: outcome.turns,
                usage: outcome.usage,
                verdict: Verdict::NotSubmitted,
                termination: outcome.termination,
                note,
                last_message: outcome.last_message,
                target_text: None,
                files: Sources::new(),
                candidate: None,
                artifacts,
            };
            let capture = if let Some(sandbox) = &sandbox {
                async {
                    for path in self.task.targets() {
                        sandbox.collect_target(&root, path).await?;
                    }
                    Ok::<_, anyhow::Error>(())
                }
                .await
            } else {
                Ok(())
            };
            let cleanup_error = match sandbox {
                Some(sandbox) => sandbox
                    .close()
                    .await
                    .err()
                    .map(|error| format!("{error:#}")),
                None if startup_cleanup_failed => outcome.error.take(),
                None => None,
            };
            if let Some(error) = cleanup_error {
                if self.sandbox.tapis.is_some() {
                    // A pod cannot write the private host copy. Verify the collected files and
                    // let the run's final prune retry deletion, even if verification fails.
                    self.trace
                        .event(&id, "pod_cleanup_deferred", json!({"error": error}));
                } else {
                    // A live Docker writer may still hold the host bind mount.
                    std::mem::forget(attempt);
                    let message = format!(
                        "{id}: cannot stop sandbox; retained {}: {error}",
                        root.display()
                    );
                    result.verdict = Verdict::CleanupFailed { root, error };
                    result.record_end(&self.trace)?;
                    bail!(message);
                }
            }
            // Freeze the declared files once the captured host copy has no sandbox writers.
            let frozen = tokio::task::spawn_blocking(move || {
                capture?;
                let frozen = attempt.freeze().context("freeze target")?;
                for (path, bytes) in baseline {
                    anyhow::ensure!(
                        frozen
                            .files()
                            .get(&path)
                            .is_some_and(|actual| actual.as_ref() == bytes.as_slice()),
                        "source changed during read-only workflow: {path}"
                    );
                }
                Ok::<_, anyhow::Error>(frozen)
            })
            .await?;

            let frozen = match frozen.and_then(|frozen| {
                result.capture(&frozen, role)?;
                Ok(frozen)
            }) {
                Ok(frozen) => Some(frozen),
                Err(error) => {
                    append_attempt_error(&mut outcome.error, format!("capture: {error:#}"));
                    None
                }
            };
            let at_limit = role == Role::Lead
                && matches!(
                    result.termination,
                    Termination::TurnLimit | Termination::EmptyTurnLimit | Termination::OutputLimit
                )
                && outcome.error.is_none()
                && !stop.is_cancelled();
            // A lead can use its last turn for the final edit. Check the
            // frozen file directly without spending another model turn.
            let trigger = if result.termination == Termination::Submitted && role == Role::Lead {
                Some("submit")
            } else if at_limit
                && self.swarm.is_some()
                && matches!(self.workflow, Workflow::Autoprove | Workflow::Disprove)
            {
                Some("swarm_turn_limit")
            } else if at_limit
                && frozen
                    .as_ref()
                    .zip(starting_lines)
                    .is_some_and(|(candidate, initial)| {
                        candidate
                            .files()
                            .values()
                            .map(|bytes| source_lines(bytes))
                            .sum::<usize>()
                            < initial
                    })
            {
                Some("shorter_at_turn_limit")
            } else {
                None
            };
            // Persist progress before any verifier process can fail.
            let mut pending = result.report();
            pending["status"] = json!(if trigger.is_some() {
                "verifying"
            } else {
                "captured"
            });
            result.save_receipt(&pending)?;
            result.verdict = match (outcome.error, frozen) {
                // Something broke (model, cleanup, capture). That says nothing
                // about the proof, so it's Failed rather than Rejected.
                (Some(error), _) => Verdict::Failed(error),
                (None, Some(_)) if result.termination == Termination::Reported => Verdict::Reported,
                (None, Some(frozen)) if trigger.is_some() => {
                    self.trace.event(
                        &id,
                        "verification_start",
                        json!({"candidate": result.candidate, "trigger": trigger}),
                    );
                    match verify_candidate(frozen, &result.artifacts).await {
                        Ok(v) => Verdict::Verified(v),
                        Err(Error::Rejected(report)) => Verdict::Rejected(report),
                        Err(error) => Verdict::Failed(format!("verify: {error}")),
                    }
                }
                (None, _) if result.termination == Termination::Submitted => Verdict::Finished,
                _ => Verdict::NotSubmitted,
            };
            result.record_end(&self.trace)?;
            if let Verdict::Failed(error) = &result.verdict {
                eprintln!("{id}: {error}");
            }
            Ok(result)
        })
    }

    /// Publish a verified proof and stop all other attempts. If another lead
    /// already won, its proof is returned instead.
    pub async fn publish(self: &Arc<Self>, verified: Verified) -> Result<Published> {
        let task = self.task.clone();
        let outcome = tokio::task::spawn_blocking(move || task.publish(verified)).await?;
        self.record_publication(outcome)
    }

    fn record_publication(&self, outcome: Result<PublishOutcome, Error>) -> Result<Published> {
        let published = match outcome {
            Ok(PublishOutcome::Committed(p)) | Ok(PublishOutcome::AlreadyWon(p)) => p,
            Err(Error::CommitUncertain { published, source }) => {
                // The proof is published but may not have reached disk. It's
                // still the winner; just record the problem.
                self.trace.event(
                    "harness",
                    "commit_uncertain",
                    json!({"error": source.to_string()}),
                );
                published
            }
            Err(e) => return Err(e.into()),
        };
        self.stop.cancel();
        Ok(published)
    }

    /// Run `n` leads in parallel and return the published proof, if any. Waits
    /// for every lead to finish cleaning up before pruning containers.
    pub async fn independent(
        self: &Arc<Self>,
        n: usize,
        prompt: &str,
        seed: Option<&Sources>,
    ) -> Result<(Option<Published>, Vec<PathBuf>)> {
        let mut running = JoinSet::new();
        for i in 1..=n {
            let h = self.clone();
            let id = self.id();
            let prompt = prompt.to_owned();
            let seed = seed.cloned();
            running.spawn(async move {
                h.run_attempt(
                    id,
                    format!("agent-{i}"),
                    prompt,
                    seed,
                    Role::Lead,
                    h.stop.child_token(),
                )
                .await
            });
        }
        let mut winner = None;
        let mut reports = Vec::new();
        let mut errors = Vec::new();
        while let Some(joined) = running.join_next().await {
            match joined.map_err(anyhow::Error::from).and_then(|r| r) {
                Ok(result) => {
                    eprintln!(
                        "{} ({}): {} after {} turns ({} in / {} cached / {} out tokens)",
                        result.label,
                        result.id,
                        result.report()["status"],
                        result.turns,
                        result.usage.input_tokens,
                        result.usage.cached_input_tokens,
                        result.usage.output_tokens
                    );
                    if matches!(result.verdict, Verdict::Reported) {
                        reports.push(result.artifacts.join("result.json"));
                    }
                    if let Verdict::Verified(v) = result.verdict
                        && winner.is_none()
                    {
                        match self.publish(v).await {
                            Ok(p) => winner = Some(p),
                            Err(e) => {
                                errors.push(e);
                                self.stop.cancel();
                            }
                        }
                    }
                }
                Err(e) => {
                    errors.push(e);
                    self.stop.cancel();
                }
            }
        }
        // Also catches containers left by a panicking task, after every task joins.
        let pruned = if let Some(tapis) = &self.sandbox.tapis {
            tapis.prune().await
        } else if self.sandbox.image == crate::confine::LOCAL {
            Ok(()) // Every local attempt ends with its `close`, or with this container.
        } else {
            crate::sandbox::prune(&self.sandbox.run_id)
                .await
                .map(|_| ())
        };
        self.trace.event(
            "harness",
            "run_end",
            json!({"usage": self.usage.lock().unwrap().clone()}),
        );
        let error = errors
            .into_iter()
            .reduce(|first, other| first.context(format!("another lead failed ({other:#})")));
        if let Err(prune_error) = pruned {
            return match error {
                Some(error) => {
                    Err(error.context(format!("sandbox prune also failed ({prune_error:#})")))
                }
                None => Err(prune_error),
            };
        }
        if let Some(error) = error {
            return Err(error);
        }
        reports.sort();
        Ok((winner, reports))
    }
}

/// Retry only operational verifier failures, once, using the identical saved bytes
/// in another fresh trusted tree. Every report survives regardless of the verdict.
/// A sandbox that binds the root fails if Docker removes one of its own mounts at that
/// moment. Nothing was checked then, and with many containers starting it can happen
/// several times in a row.
pub async fn verify_candidate(frozen: Frozen, dir: &Path) -> Result<Verified, Error> {
    let path = dir.join("verification.txt");
    let mut reports = String::new();
    let mut round = 1;
    loop {
        let result = verify_and_record(frozen.clone(), &path, &mut reports, round).await?;
        let rounds = match &result {
            Err(Error::VerifierFailed(error))
                if error.to_string().contains("Unable to apply mount flags") =>
            {
                6
            }
            Err(Error::VerifierFailed(_)) => 2,
            _ => return result,
        };
        if round >= rounds {
            return result;
        }
        round += 1;
    }
}

// Keep report I/O errors separate from verifier failures that can be retried.
async fn verify_and_record(
    frozen: Frozen,
    path: &Path,
    reports: &mut String,
    round: usize,
) -> Result<Result<Verified, Error>, Error> {
    let result = tokio::task::spawn_blocking(move || frozen.verify())
        .await
        .unwrap_or_else(|e| Err(Error::VerifierFailed(std::io::Error::other(e))));
    let report = match &result {
        Ok(v) => v.report().to_owned(),
        Err(e) => e.to_string(),
    };
    reports.push_str(&format!("Verification {round}\n{report}\n"));
    artifact(path, reports.as_bytes()).map_err(|error| {
        Error::VerifierFailed(std::io::Error::other(format!(
            "write {}: {error:#}\n{reports}",
            path.display()
        )))
    })?;
    Ok(result)
}

const MAX_CHILDREN: usize = 8;

enum ChildAction {
    /// Upper bound when this worker starts. Siblings can spend the same budget.
    Spawn(usize),
    Wait,
}

struct Subagents {
    // Weak, because Harness indirectly owns this tool.
    harness: std::sync::Weak<Harness>,
    children: Arc<tokio::sync::Mutex<Children>>,
    action: ChildAction,
}
impl Tool for Subagents {
    fn spec(&self) -> ToolSpec {
        let ChildAction::Spawn(limit) = self.action else {
            return ToolSpec {
                name: "wait_subagents".into(),
                description: "Wait up to 30 seconds for a helper. Return newly completed notes \
                    and proof files once, plus the number still running. You can work and call \
                    again. Results are also saved as artifacts."
                    .into(),
                input_schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
                read_only: false,
            };
        };
        ToolSpec {
            name: "spawn_subagents".into(),
            description: format!(
                "Start helpers in private copies of the current proof files. \
                The seed must elaborate. Sorries are allowed. Returns IDs immediately. \
                Keep at most {limit} uncollected. Swarm helpers share the remaining budget. \
                Collect results with wait_subagents before submitting or stopping. \
                Ending your attempt cancels unfinished work."
            ),
            input_schema: json!({
                "type": "object", "required": ["tasks"], "additionalProperties": false,
                "properties": {"tasks": {
                    "type": "array", "minItems": 1, "maxItems": limit,
                    "items": {
                        "type": "object", "required": ["label", "instructions"], "additionalProperties": false,
                        "properties": {"label": {"type": "string"}, "instructions": {"type": "string"}}
                    }
                }}
            }),
            read_only: false,
        }
    }
    fn call<'a>(&'a self, args: Value, ctx: &'a Ctx) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let mut children = self.children.lock().await;
            if matches!(self.action, ChildAction::Wait) {
                let mut completed = Vec::new();
                if let Ok(Some(joined)) =
                    tokio::time::timeout(Duration::from_secs(30), children.running.join_next())
                        .await
                {
                    completed.push(child_report(joined));
                }
                while let Some(joined) = children.running.try_join_next() {
                    // Also collect any others that are already done.
                    completed.push(child_report(joined));
                }
                for report in &completed {
                    if let Some(id) = report["id"].as_str() {
                        ctx.trace
                            .event(&ctx.id, "child_collected", json!({"child":id}));
                    }
                }
                return Ok(serde_json::to_string(
                    &json!({"completed": completed, "remaining": children.running.len()}),
                )?);
            }
            let harness = self
                .harness
                .upgrade()
                .ok_or_else(|| anyhow!("harness is gone"))?;
            let tasks = args
                .get("tasks")
                .and_then(Value::as_array)
                .context("missing tasks")?;
            let requested = tasks.len();
            if requested == 0 || requested + children.running.len() > MAX_CHILDREN {
                // Finished children count until wait_subagents collects them.
                bail!(
                    "1..{MAX_CHILDREN} tasks. Collect previous children before exceeding {MAX_CHILDREN}."
                );
            }
            let over_budget = |remaining: usize| {
                anyhow!("too many helper tasks ({requested} requested, {remaining} remaining)")
            };
            // Skip seed elaboration for a request that cannot fit. The atomic
            // reservation after elaboration handles concurrent delegations.
            if let Some(swarm) = &harness.swarm {
                let remaining = swarm.helper_budget.load(Ordering::Relaxed);
                if requested > remaining {
                    return Err(over_budget(remaining));
                }
            }
            let tasks: Vec<(String, String)> = tasks
                .iter()
                .map(|t| {
                    Ok((
                        t["label"].as_str().context("missing label")?.to_owned(),
                        t["instructions"]
                            .as_str()
                            .context("missing instructions")?
                            .to_owned(),
                    ))
                })
                .collect::<Result<_>>()?;
            // Don't hand every helper the same broken file. Sorries are fine.
            let mut seed = Sources::new();
            for path in &ctx.proof_files {
                let sync = sync_file(ctx, &json!({"path": path.as_str(), "diagnostic_scope": "all", "diagnostics_in_result": true}))
                    .await?
                    .context("Lean could not finish checking the seed in time. Remove or shrink its slow command before spawning")?;
                let diagnostics: Value = serde_json::from_str(&sync)
                    .with_context(|| format!("seed sync failed: {sync}"))?;
                if diagnostics
                    .pointer("/diagnostics/counts/error")
                    .and_then(Value::as_u64)
                    != Some(0)
                    || diagnostics.pointer("/readiness/save_ready") != Some(&json!(true))
                {
                    bail!(
                        "repair the seed in {path} before spawning; sorries are allowed, elaboration errors are not: {sync}"
                    );
                }
                let bytes = ctx.sandbox.read_file(&ctx.root, path, MAX_FILE).await?;
                seed.insert(path.clone(), String::from_utf8(bytes)?);
            }
            if let Some(swarm) = &harness.swarm {
                // Keep compatibility with the minimum supported Rust 1.91.
                #[allow(deprecated)]
                swarm
                    .helper_budget
                    .fetch_update(Ordering::AcqRel, Ordering::Relaxed, |n| {
                        n.checked_sub(tasks.len())
                    })
                    .map_err(over_budget)?;
            }
            let mut ids = Vec::new();
            for (label, prompt) in tasks {
                let id = harness.id();
                ids.push(json!({"id": id, "label": label}));
                ctx.trace
                    .event(&ctx.id, "child_spawn", json!({"child": id, "label": label}));
                let h = harness.clone();
                let seed = seed.clone();
                let stop = children.stop.child_token();
                children.running.spawn(async move {
                    h.run_attempt(id, label, prompt, Some(seed), Role::Subagent, stop)
                        .await
                });
            }
            Ok(serde_json::to_string(&json!({"started": ids}))?)
        })
    }
}

// The lead decides which returned proof edits to adopt.
fn child_report(joined: Result<Result<AttemptResult>, tokio::task::JoinError>) -> Value {
    match joined.map_err(anyhow::Error::from).and_then(|r| r) {
        Ok(r) => {
            let mut report = r.report();
            report["target_text"] = json!(r.target_text);
            if !r.files.is_empty() {
                report["files"] = serde_json::to_value(
                    r.files
                        .iter()
                        .map(|(p, text)| (p.as_str(), text))
                        .collect::<std::collections::BTreeMap<_, _>>(),
                )
                .expect("strings serialize");
            }
            report
        }
        Err(e) => json!({"status": "failed", "detail": format!("{e:#}")}),
    }
}

#[cfg(test)]
#[path = "../tests/unit/verify_candidate.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/search.rs"]
mod orchestration_tests;
