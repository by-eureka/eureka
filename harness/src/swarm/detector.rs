//! Compatibility aliases for operators with commands saved from older swarm runs.
use anyhow::{Context, Result};
use clap::{Arg, ArgMatches, Command};
use std::{env, ffi::OsString, os::unix::process::CommandExt, path::PathBuf};

pub(super) fn executable() -> Result<PathBuf> {
    let path = match env::var_os("EUREKA_DETECTOR") {
        Some(path) => PathBuf::from(path),
        None => env::current_exe()?.with_file_name("eureka-detector"),
    };
    path.canonicalize().with_context(|| {
        format!(
            "cannot locate detector at {}; run scripts/build.sh --detector or set EUREKA_DETECTOR",
            path.display()
        )
    })
}

pub(super) fn aliases(mut command: Command) -> Command {
    for name in ["audit", "prepare", "readback", "assess", "review"] {
        command = command.subcommand(
            Command::new(name)
                .about("Run this command in eureka-detector")
                .disable_help_flag(true)
                .arg(
                    Arg::new("options")
                        .num_args(0..)
                        .trailing_var_arg(true)
                        .allow_hyphen_values(true)
                        .value_parser(clap::value_parser!(OsString)),
                ),
        );
    }
    command
}

pub(super) fn forward(name: &str, options: &ArgMatches) -> Result<()> {
    let error = std::process::Command::new(executable()?)
        .arg(name)
        .args(
            options
                .get_many::<OsString>("options")
                .into_iter()
                .flatten(),
        )
        .exec();
    Err(error).context("start eureka-detector")
}
