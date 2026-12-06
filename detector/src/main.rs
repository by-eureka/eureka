//! Independent verification of a completed campaign or a conditional candidate.
mod assessment;
mod audit;
mod review;

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(version, about)]
/// Check swarm evidence and its correspondence to the source.
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Audit(audit::Audit),
    Review(review::Review),
    Prepare(assessment::Prepare),
    Readback(assessment::Readback),
    Assess(assessment::Assess),
    /// Check a saved draft against its named open contracts.
    Speculate(audit::conditional::Speculate),
}

#[tokio::main]
async fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Review(args) => args.write(),
        Command::Audit(args) => args.run().await,
        Command::Prepare(args) => args.run().await,
        Command::Readback(args) => args.write(),
        Command::Assess(args) => args.run().await,
        Command::Speculate(args) => args.run().await,
    }
}
