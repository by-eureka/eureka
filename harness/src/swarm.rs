//! Schedule distinct repository obligations. Each invocation owns one private run directory.
mod conditional;
mod detector;
mod findings;
mod graph;
mod inventory;
mod job;
mod latex;
mod library;
mod project;
mod revision;
mod scheduler;

use super::WorkerOptions;
use anyhow::{Result, ensure};
use clap::{CommandFactory, FromArgMatches, Parser};
use scheduler::{BatchPlan, schedule};
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio_util::sync::CancellationToken;

impl WorkerOptions {
    /// Planning and counterexample searches share the question's account.
    /// Keep a third of what's left for proof work after each exploration.
    fn for_exploration(&self) -> Self {
        let mut options = self.clone();
        if let Some(budget) = &self.budget {
            options.budget = Some(budget.preserving(budget.remaining().div_ceil(3)));
        }
        options
    }
}

pub fn command() -> clap::Command {
    let command = Swarm::command()
        .name("swarm")
        .subcommand(latex::Batch::command().name("latex"))
        .subcommand(
            clap::Command::new("first-proof").about("Run the Batch 4 submission inside its image"),
        )
        .subcommand(library::Index::command().name("index"))
        .subcommand(conditional::Speculate::command().name("speculate"))
        .subcommand(inventory::Inventory::command().name("plan"))
        .subcommand(graph::Graph::command().name("graph"))
        .subcommand(graph::Revise::command().name("revise"))
        .subcommand_negates_reqs(true)
        .args_conflicts_with_subcommands(true);
    detector::aliases(command)
}

pub async fn dispatch(args: &clap::ArgMatches, stop: CancellationToken) -> Result<()> {
    if let Some(m) = args.subcommand_matches("index") {
        return library::Index::from_arg_matches(m)?.write();
    }
    if let Some(m) = args.subcommand_matches("latex") {
        let _signals = super::listen_for_shutdown(stop.clone())?;
        return latex::Batch::from_arg_matches(m)?.run(stop).await;
    }
    if args.subcommand_matches("first-proof").is_some() {
        let _signals = super::listen_for_shutdown(stop.clone())?;
        return latex::first_proof(stop).await;
    }
    if let Some(m) = args.subcommand_matches("speculate") {
        let _signals = super::listen_for_shutdown(stop.clone())?;
        return conditional::Speculate::from_arg_matches(m)?.run(stop).await;
    }
    if let Some(m) = args.subcommand_matches("plan") {
        return inventory::Inventory::from_arg_matches(m)?.write();
    }
    if let Some(m) = args.subcommand_matches("graph") {
        return graph::Graph::from_arg_matches(m)?.write();
    }
    if let Some(m) = args.subcommand_matches("revise") {
        return graph::Revise::from_arg_matches(m)?.write();
    }
    if let Some((name, options)) = args.subcommand() {
        return detector::forward(name, options);
    }
    let _signals = super::listen_for_shutdown(stop.clone())?;
    let swarm = Swarm::from_arg_matches(args)?;
    let checking_one = swarm.replay.is_some();
    let report = schedule(swarm, None, stop).await?;
    ensure!(
        checking_one || report.tasks.values().all(|r| r.status.complete()),
        "swarm has unfinished tasks"
    );
    Ok(())
}

/// Run a dependency graph of autoformalization and proof tasks on a pinned repository.
#[derive(Parser, Clone)]
pub struct Swarm {
    /// Local Git repository containing the plan's commit.
    #[arg(long)]
    repo: PathBuf,
    /// Trusted JSON plan; contract files are relative to it.
    #[arg(long)]
    plan: PathBuf,
    /// Private evidence directory. Repeat the command to resume.
    #[arg(long)]
    run: PathBuf,
    /// Checked conditional draft directories to replay once their prerequisites are verified.
    #[arg(long)]
    conditional: Vec<PathBuf>,
    #[command(flatten)]
    replay: Option<Replay>,
    #[command(flatten)]
    workers: Workers,
}

#[derive(clap::Args, Clone)]
struct Replay {
    /// Replay one saved Lean file against --task without calling any model.
    #[arg(
        long,
        required = false,
        value_name = "FILE",
        requires = "task",
        conflicts_with = "conditional"
    )]
    verify_only: PathBuf,
    /// Unfinished task to check. Its prerequisites must have finished.
    #[arg(long, required = false, requires = "verify_only")]
    task: String,
    /// Check the negation of the task's single target instead.
    #[arg(long, requires = "verify_only")]
    refute: bool,
}

impl Swarm {
    fn new(
        repo: &std::path::Path,
        plan: &std::path::Path,
        run: &std::path::Path,
        workers: &Workers,
    ) -> Self {
        Self {
            repo: repo.to_owned(),
            plan: plan.to_owned(),
            run: run.to_owned(),
            conditional: Vec::new(),
            replay: None,
            workers: workers.clone(),
        }
    }
}

#[derive(clap::Args, Clone)]
struct Workers {
    /// Maximum concurrent obligation leads. Each may also spend its helper budget.
    #[arg(long, default_value_t = 4)]
    jobs: usize,
    /// Total extra workers per obligation attempt, shared by nested delegations.
    #[arg(long,default_value_t=0,value_parser=clap::value_parser!(u8).range(0..=32))]
    helper_budget: u8,
    /// Model for Lean contracts and decomposition. Defaults to --model.
    #[arg(long)]
    proof_model: Option<String>,
    /// Model for workers without a contract, including translation.
    #[arg(long)]
    draft_model: Option<String>,
    /// Override the lead's model when retrying an obligation.
    #[arg(long)]
    retry_model: Option<String>,
    /// Model for delegated attempts. Defaults to the lead's model.
    #[arg(long)]
    helper_model: Option<String>,
    #[command(flatten)]
    runtime: WorkerOptions,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_requires_both_a_task_and_a_saved_file() {
        let parse = |extra: &[&str]| {
            Swarm::try_parse_from(
                [
                    "swarm",
                    "--repo",
                    ".",
                    "--plan",
                    "p",
                    "--run",
                    "r",
                    "--packages",
                    ".",
                ]
                .into_iter()
                .chain(extra.iter().copied()),
            )
        };
        assert!(parse(&[]).unwrap().replay.is_none());
        assert!(parse(&["--task", "lemma"]).is_err());
        assert!(parse(&["--verify-only", "candidate.lean"]).is_err());
        assert!(parse(&["--refute"]).is_err());
        let check = ["--task", "lemma", "--verify-only", "candidate.lean"];
        assert!(!parse(&check).unwrap().replay.unwrap().refute);
        let negation = [&check[..], &["--refute"]].concat();
        assert!(parse(&negation).unwrap().replay.unwrap().refute);
        assert!(parse(&[&check[..], &["--conditional", "draft"]].concat()).is_err());
    }
}
