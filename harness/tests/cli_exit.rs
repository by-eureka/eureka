//! Exit statuses used by the editor to distinguish a failed launch from an unfinished proof.
use std::process::Command;

#[test]
fn help_and_version_succeed_and_print_to_stdout() {
    for (flag, expected) in [
        ("--help", "--template"),
        ("--version", env!("CARGO_PKG_VERSION")),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_harness"))
            .arg(flag)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(String::from_utf8(output.stdout).unwrap().contains(expected));
        assert!(output.stderr.is_empty());
    }
}

#[test]
fn invalid_arguments_are_launch_failures_and_leave_no_run_files() {
    let dir = tempfile::tempdir().unwrap();
    let required = ["--template", ".", "--store", ".", "--packages", "."];
    for (args, expected) in [
        (vec![], "--template"),
        ([&required[..], &["--typo"]].concat(), "unexpected argument"),
        (
            [&required[..], &["--agents", "several"]].concat(),
            "invalid value",
        ),
        (
            [&required[..], &["--verify-only", "a", "--seed", "b"]].concat(),
            "cannot be used with",
        ),
        (
            [&required[..], &["--agents", "0"]].concat(),
            "--agents must be positive",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_harness"))
            .current_dir(dir.path())
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        let diagnostic = String::from_utf8(output.stderr).unwrap();
        assert!(diagnostic.contains(expected), "{args:?}: {diagnostic}");
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }
}
