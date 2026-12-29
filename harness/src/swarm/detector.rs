//! Locate the separate detector binary, which checks conditional drafts.
use anyhow::{Context, Result};
use std::{env, path::PathBuf};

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
