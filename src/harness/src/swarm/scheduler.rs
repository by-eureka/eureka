//! Run ready obligations and checkpoint the evidence from each lead.
use super::{
    Swarm, Workers, conditional, findings,
    job::{Assignment, Job, Kind, Outcome, Seed},
    now,
};
use anyhow::{Context, Result, ensure};
use harness::{
    campaign::{
        Record, Report, Status,
        attempts::{failed_to_start, retry_candidate, unchanged_at_limit},
        checkpoint,
        plan::{Plan, Ready, Task},
        snapshot,
    },
    coordination::{Agent, Board, Peer},
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use tokio::{
    sync::{Semaphore, SemaphorePermit},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

/// A batch can supply a translation to revise or a proof to try. It reserves one
/// lead per question. Readers and proof tasks can borrow the spare slots.
pub(super) struct BatchPlan<'a> {
    pub(super) plan_sha256: &'a str,
    pub(super) spare: &'a Semaphore,
    pub(super) root: &'a str,
    pub(super) draft: Option<&'a str>,
    pub(super) outline: Option<&'a str>,
    pub(super) can_replan: bool,
    pub(super) root_kind: Kind,
    /// Only a model's conjecture can switch a retry to the disprove workflow.
    pub(super) conjectures: BTreeMap<&'a str, Challenge>,
}

#[derive(Clone, Copy)]
pub(super) enum Challenge {
    OnFinding,
    OnFirstStall,
}

impl Challenge {
    /// The first proof starts from the contract. A challenge keeps that
    /// file as a seed, so a later retry cannot cycle back here.
    pub(super) fn on_stall(self, previous: &Record) -> bool {
        matches!(self, Self::OnFirstStall) && previous.seed.is_none() && !previous.refuting
    }
}

pub(super) async fn schedule(
    mut args: Swarm,
    batch: Option<&BatchPlan<'_>>,
    stop: CancellationToken,
) -> Result<Report> {
    ensure!(args.workers.jobs > 0, "--jobs must be positive");
    let (plan, hash) = Plan::load(&args.plan.canonicalize()?, &args.repo)?;
    ensure!(
        batch.is_none_or(|r| r.plan_sha256 == hash),
        "locked statement or proof graph changed"
    );
    harness::storage::create_private_dir(&args.run)?;
    args.run = args.run.canonicalize()?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(args.run.join("swarm.lock"))?;
    lock.try_lock()
        .context("another coordinator owns this run")?;
    let path = args.run.join("report.json");
    let mut report = snapshot(&path, &plan, hash)?;
    let seeds = conditional::load_seeds(
        &args.conditional,
        &args.run,
        &report.plan_sha256,
        &plan,
        batch.and_then(|b| b.draft.map(|text| (b.root, text))),
    )?;
    let board = resume(&args.run, &plan, &report)?;
    let submission = args
        .replay
        .as_ref()
        .map(|r| r.resolve(&plan, &report))
        .transpose()?;
    if report.refuted().is_none() && !report.tasks.values().all(|r| r.status.complete()) {
        let runtime = &mut args.workers.runtime;
        let sdk = tempfile::tempdir_in(&args.run)?;
        fs::write(
            sdk.path().join("lean-toolchain"),
            include_str!("../../../examples/core/lean-toolchain"),
        )?;
        let image = report.image_id.as_deref().unwrap_or(&runtime.image);
        runtime.image = harness::runtime::validate_image(image, sdk.path()).await?;
        report.image_id = Some(runtime.image.clone());
        checkpoint(&path, &report)?;
        fs::create_dir_all(args.run.join("attempts"))?;
        fs::create_dir_all(args.run.join("tasks"))?;

        let mut run = Run {
            args: &args,
            plan: &plan,
            report: &mut report,
            board,
            seeds,
            batch,
        };
        if let Some((task, replay)) = submission {
            run.check_file(task, replay, stop).await?;
            run.refresh_dependencies()?;
        } else {
            run.drive(batch.map(|r| r.spare), stop).await?;
        }
    }
    checkpoint(&path, &report)?;
    println!("swarm report {}", path.display());
    Ok(report)
}

impl super::Replay {
    fn resolve<'p>(&self, plan: &'p Plan, report: &Report) -> Result<(&'p Task, &Self)> {
        let id = &self.task;
        let task = plan
            .tasks
            .iter()
            .find(|t| &t.id == id)
            .with_context(|| format!("unknown task {id}"))?;
        let contract = task
            .contract
            .as_ref()
            .with_context(|| format!("{id} has no proof contract"))?;
        ensure!(
            !self.refute || contract.theorems.len() == 1,
            "--refute requires a single target"
        );
        ensure!(!report.tasks[id].status.complete(), "{id} already finished");
        ensure!(report.refuted().is_none(), "plan already refuted");
        for dep in &task.depends_on {
            ensure!(
                report.tasks[dep].status.complete(),
                "{id} still needs {dep}"
            );
        }
        Ok((task, self))
    }
}

fn resume(root: &Path, plan: &Plan, report: &Report) -> Result<Board> {
    let board = Board::open(
        root,
        &report.plan_sha256,
        plan.tasks.iter().map(|t| Peer {
            id: t.id.clone(),
            capability: if t.contract.is_some() {
                "prove"
            } else {
                "formalize"
            },
            assignment: format!("{} {}", t.statement, t.goal),
            targets: t.targets(),
        }),
    )?;
    for (id, record) in &report.tasks {
        if record.status.complete()
            || matches!(
                record.status,
                Status::Failed | Status::Inconclusive | Status::Refuted | Status::NeedsPlan
            )
        {
            let generation = record
                .attempt
                .as_ref()
                .and_then(|p| p.to_str())
                .unwrap_or("carried");
            board.reconcile(
                id,
                generation,
                &format!("{:?}", record.status).to_lowercase(),
                record.committed_digest(),
            )?;
        }
    }
    board.retire_interrupted()?;
    Ok(board)
}

struct Run<'a> {
    args: &'a Swarm,
    plan: &'a Plan,
    report: &'a mut Report,
    board: Board,
    seeds: BTreeMap<String, PathBuf>,
    batch: Option<&'a BatchPlan<'a>>,
}

struct Finished {
    id: String,
    agent: Agent,
    result: Result<Outcome>,
}

impl Run<'_> {
    /// A failed import leaves the last worker receipt and its retry seed
    /// untouched. Publish successful checks through the same commit path.
    async fn check_file(
        &mut self,
        task: &Task,
        replay: &super::Replay,
        stop: CancellationToken,
    ) -> Result<()> {
        let assignment = Assignment::ready(self.plan, task, self.report, Kind::Standard)?;
        let attempt = self.new_attempt(task)?;
        let started = now();
        let (status, proof) = assignment
            .check_file(self.args, replay, &attempt, stop)
            .await?;
        let (relative, agent) = self.activate(task, &attempt)?;
        self.report.tasks.insert(
            task.id.clone(),
            Record {
                started: Some(started),
                attempt: Some(relative),
                refuting: status == Status::Refuted,
                ..Record::default()
            },
        );
        self.record(Finished {
            id: task.id.clone(),
            agent,
            result: Ok(Outcome::Artifact(status, proof)),
        })?;
        Ok(())
    }

    fn new_attempt(&self, task: &Task) -> Result<PathBuf> {
        Ok(tempfile::Builder::new()
            .prefix(&format!("{}-", task.id))
            .tempdir_in(self.args.run.join("attempts"))?
            .keep())
    }

    fn activate(&self, task: &Task, attempt: &Path) -> Result<(PathBuf, Agent)> {
        let relative = attempt.strip_prefix(&self.args.run)?;
        let agent = self.board.activate(
            &task.id,
            relative.to_str().context("invalid attempt path")?,
            &task.depends_on,
        )?;
        Ok((relative.to_owned(), agent))
    }

    async fn drive(&mut self, spare: Option<&Semaphore>, stop: CancellationToken) -> Result<()> {
        if !self.args.workers.runtime.at_limit() {
            for record in self.report.tasks.values_mut() {
                // Leave the previous verdict intact until a retry starts.
                // In particular a handoff can request an independent check.
                if record.status == Status::Running {
                    record.status = Status::Pending;
                }
            }
        }
        let mut queue = Ready::new(self.plan, |id| self.report.tasks[id].status.complete());
        queue.prioritize(|id| self.report.tasks[id].attempt.is_some());
        let mut leads = Leads::new(self.args.workers.jobs, spare);
        let result = async {
            while let Some(done) = leads
                .next(&stop, || {
                    while let Some(task) = queue.pop() {
                        // A checked conditional proof may now be ready for
                        // replay, even if its last premise used the final token.
                        if self.args.workers.runtime.at_limit()
                            && (!self.seeds.contains_key(&task.id)
                                || self.report.tasks[&task.id].attempt.is_some())
                        {
                            continue;
                        }
                        return self.start(task, stop.child_token()).map(Some);
                    }
                    Ok(None)
                })
                .await?
            {
                if let Some(id) = self.record(done)? {
                    queue.complete(&id);
                }
            }
            Ok(())
        }
        .await;
        // A failed obligation is a result. A coordinator error stops every
        // writer. Keep the run lock until all of them have finished cleanup.
        if let Err(error) = result {
            stop.cancel();
            while leads.running.join_next().await.is_some() {}
            return Err(error);
        }
        if !stop.is_cancelled() {
            self.refresh_dependencies()?;
        }
        Ok(())
    }

    fn start(
        &mut self,
        task: &Task,
        stop: CancellationToken,
    ) -> Result<impl Future<Output = Finished> + use<>> {
        let args = self.args;
        let attempt = self.new_attempt(task)?;
        let previous = &self.report.tasks[&task.id];
        let seed =
            retry_candidate(&args.run, previous)?.or_else(|| self.seeds.get(&task.id).cloned());
        let kind = self.assignment_kind(task, previous)?;
        let refuting = matches!(kind, Kind::Disprove(_));
        let seed_as_text = refuting
            || seed.is_some() && !previous.refuting && failed_to_start(&args.run, previous)?;
        let mut runtime = args.workers.for_task(task, previous.attempt.is_some());
        if refuting {
            runtime = runtime.for_exploration();
        }
        let (relative, agent) = self.activate(task, &attempt)?;
        let id = task.id.clone();
        let record = Record {
            status: Status::Running,
            refuting,
            challenge_note: previous.challenge_note.clone(),
            prior_handoff: if refuting {
                previous.handoff().cloned()
            } else {
                None
            },
            attempt: Some(relative),
            seed: seed.clone(),
            model: Some(runtime.model.clone()),
            started: Some(now()),
            ..Default::default()
        };
        let job = Job {
            assignment: Assignment::ready(self.plan, task, self.report, kind)?,
            outline: self
                .batch
                .and_then(|b| b.outline)
                .filter(|_| !refuting)
                .map(str::to_owned),
            can_challenge: !refuting
                && self
                    .batch
                    .is_some_and(|b| b.conjectures.contains_key(id.as_str())),
            can_replan: !refuting
                && self.batch.is_some_and(|b| {
                    b.can_replan
                        && ((id == b.root && b.conjectures.is_empty())
                            || b.conjectures.contains_key(id.as_str()))
                }),
            seed: seed.map(if seed_as_text {
                Seed::Reference
            } else {
                Seed::Editable
            }),
            repo: args.repo.clone(),
            root: args.run.clone(),
            runtime,
            agent: agent.clone(),
            helper_budget: args.workers.helper_budget,
            helper_model: args.workers.helper_model.clone(),
            attempt,
        };
        checkpoint(&self.receipt(&id), &record)?;
        self.report.tasks.insert(id.clone(), record);
        eprintln!("starting {id}");
        Ok(async move {
            Finished {
                id,
                agent,
                result: job.execute(stop).await,
            }
        })
    }

    fn receipt(&self, id: &str) -> PathBuf {
        self.args.run.join("tasks").join(format!("{id}.json"))
    }

    fn assignment_kind(&self, task: &Task, previous: &Record) -> Result<Kind> {
        let Some(batch) = self.batch else {
            return Ok(Kind::Standard);
        };
        if let Some(policy) = batch.conjectures.get(task.id.as_str())
            && !previous.refuting
        {
            let run = &self.args.run;
            if let Some(flags) = findings::previous(run, previous, task, &self.plan.revision)?
                .and_then(findings::Notes::counterexamples)
            {
                return Ok(Kind::Disprove(Some(flags)));
            }
            if policy.on_stall(previous)
                && (previous.handoff().is_some() || unchanged_at_limit(run, task, previous)?)
            {
                return Ok(Kind::Disprove(None));
            }
        }
        if task.id == batch.root {
            return Ok(batch.root_kind.clone());
        }
        Ok(Kind::Standard)
    }

    fn record(&mut self, done: Finished) -> Result<Option<String>> {
        let Finished { id, agent, result } = done;
        let path = self.receipt(&id);
        let record = self.report.tasks.get_mut(&id).context("missing task")?;
        record.finished = Some(now());
        match result {
            Ok(Outcome::Artifact(status, evidence)) => {
                record.status = status;
                record.evidence = Some(evidence);
            }
            Ok(Outcome::Inconclusive(note)) => {
                record.status = Status::Inconclusive;
                record.challenge_note = Some(note);
            }
            Err(e) => {
                record.status = Status::Failed;
                record.detail = Some(format!("{e:#}"));
            }
        }
        checkpoint(&path, record)?;
        agent.finish(
            &format!("{:?}", record.status).to_lowercase(),
            record.status.complete(),
            record.committed_digest(),
        )?;
        eprintln!(
            "{id} {:?} {}",
            record.status,
            record.detail.as_deref().unwrap_or("")
        );
        Ok(record.status.complete().then_some(id))
    }

    fn refresh_dependencies(&mut self) -> Result<()> {
        for task in &self.plan.tasks {
            if !matches!(
                self.report.tasks[&task.id].status,
                Status::Pending | Status::Blocked
            ) {
                continue;
            }
            let missing: Vec<_> = task
                .depends_on
                .iter()
                .filter(|id| !self.report.tasks[*id].status.complete())
                .map(String::as_str)
                .collect();
            let (status, detail) = if missing.is_empty() {
                (Status::Pending, None)
            } else {
                (
                    Status::Blocked,
                    Some(format!("waiting for {}", missing.join(", "))),
                )
            };
            let path = self.receipt(&task.id);
            let record = self
                .report
                .tasks
                .get_mut(&task.id)
                .context("missing task")?;
            if record.status != status || record.detail != detail {
                record.status = status;
                record.detail = detail;
                checkpoint(&path, record)?;
            }
        }
        Ok(())
    }
}

impl Workers {
    fn for_task(&self, task: &Task, retry: bool) -> super::WorkerOptions {
        let mut runtime = self.runtime.clone();
        let selected = if task.contract.is_some() {
            &self.proof_model
        } else {
            &self.draft_model
        };
        if let Some(model) = self
            .retry_model
            .as_ref()
            .filter(|_| retry)
            .or(selected.as_ref())
        {
            runtime.model.clone_from(model);
        }
        runtime
    }
}

/// The first active lead occupies the question's reserved slot. Permits
/// belong to the group, not a particular worker. Whichever lead finishes
/// first returns one borrowed slot to the other questions.
struct Leads<'a, T> {
    running: JoinSet<T>,
    limit: usize,
    spare: Option<&'a Semaphore>,
    borrowed: Vec<SemaphorePermit<'a>>,
}

impl<'a, T: Send + 'static> Leads<'a, T> {
    fn new(limit: usize, spare: Option<&'a Semaphore>) -> Self {
        Self {
            running: JoinSet::new(),
            limit,
            spare,
            borrowed: Vec::new(),
        }
    }

    /// Launch as many ready jobs as capacity allows. While waiting for
    /// another slot, keep collecting results that could unblock the graph.
    async fn next<F>(
        &mut self,
        stop: &CancellationToken,
        mut launch: impl FnMut() -> Result<Option<F>>,
    ) -> Result<Option<T>>
    where
        F: Future<Output = T> + Send + 'static,
    {
        while !stop.is_cancelled() && self.running.len() < self.limit {
            let permit = if let Some(spare) = self.spare
                && !self.running.is_empty()
            {
                tokio::select! {
                    biased;
                    _ = stop.cancelled() => break,
                    done = self.running.join_next() => {
                        self.borrowed.pop();
                        return Ok(done.transpose()?);
                    }
                    permit = spare.acquire() => Some(permit?),
                }
            } else {
                None
            };
            let Some(job) = launch()? else { break };
            self.borrowed.extend(permit);
            self.running.spawn(job);
        }
        let done = self.running.join_next().await;
        self.borrowed.pop();
        Ok(done.transpose()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::sync::Notify;

    #[tokio::test]
    async fn a_returned_slot_wakes_queued_work_while_the_first_lead_is_busy() -> Result<()> {
        let spare = Semaphore::new(0);
        let mut leads = Leads::new(2, Some(&spare));
        let stop = CancellationToken::new();
        let gate = Arc::new(Notify::new());
        let mut count = 0;
        let mut launch = || {
            count += 1;
            let id = count;
            let gate = gate.clone();
            Ok(Some(async move {
                if id == 1 {
                    gate.notified().await;
                }
                id
            }))
        };
        {
            let next = leads.next(&stop, &mut launch);
            tokio::pin!(next);
            assert!(futures::poll!(&mut next).is_pending());
            spare.add_permits(1);
            assert_eq!(
                tokio::time::timeout(std::time::Duration::from_secs(2), next).await??,
                Some(2)
            );
        }
        assert_eq!(spare.available_permits(), 1);
        stop.cancel();
        gate.notify_one();
        assert_eq!(leads.next(&stop, &mut launch).await?, Some(1));
        assert_eq!(leads.next(&stop, &mut launch).await?, None);
        assert_eq!(count, 2);
        Ok(())
    }

    #[tokio::test]
    async fn a_group_releases_the_borrowed_slot_when_its_first_lead_finishes() -> Result<()> {
        let spare = Semaphore::new(1);
        let mut leads = Leads::new(2, Some(&spare));
        let stop = CancellationToken::new();
        let gate = Arc::new(Notify::new());
        let mut tasks = [1, 2].into_iter();
        let mut launch = || {
            let gate = gate.clone();
            Ok(tasks.next().map(|id| async move {
                if id == 2 {
                    gate.notified().await;
                }
                id
            }))
        };
        assert_eq!(leads.next(&stop, &mut launch).await?, Some(1));
        assert_eq!(spare.available_permits(), 1);
        gate.notify_one();
        assert_eq!(leads.next(&stop, &mut launch).await?, Some(2));
        assert_eq!(leads.next(&stop, &mut launch).await?, None);
        assert_eq!(spare.available_permits(), 1);
        Ok(())
    }
}
