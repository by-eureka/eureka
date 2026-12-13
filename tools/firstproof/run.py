"""Run a timed batch, audit shortlisted answers, and export anonymous documents."""
import argparse
import json
import os
import subprocess
import sys
import time
from pathlib import Path

from package import BLANK, compile_tex

HERE = Path(__file__).resolve().parent


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("inputs", type=Path)
    cli.add_argument("run", type=Path)
    cli.add_argument("--expected", type=int, default=10)
    cli.add_argument("--harness", type=Path, default=HERE.parents[1] / "harness/target/debug/harness")
    research = cli.add_mutually_exclusive_group()
    research.add_argument("--database", type=Path)
    research.add_argument("--notes", type=Path)
    cli.add_argument("--polish", type=Path)
    cli.add_argument("--search", action="store_true")
    cli.add_argument("--z3", type=Path)
    cli.add_argument("--jobs", type=int, default=12)
    cli.add_argument("--lanes", type=int, default=3)
    cli.add_argument("--rounds", type=int, default=4)
    cli.add_argument("--model", default="deepseek-v4-pro")
    cli.add_argument("--deep-review", action="store_true")
    args = cli.parse_args()
    if not os.environ.get("DEEPSEEK_API_KEY"):
        cli.error("Set DEEPSEEK_API_KEY")
    if not args.harness.is_file():
        cli.error("Build the harness or pass --harness")
    files = sorted(args.inputs.glob("*.tex"))
    if args.expected <= 0 or len(files) != args.expected:
        cli.error(f"Expected {args.expected} LaTeX problems")
    if any(p.is_symlink() or not p.is_file() or p.name.startswith(".") for p in files):
        cli.error("Expected regular, non-hidden problem files")
    os.umask(0o077)
    args.run.mkdir(parents=True, exist_ok=False)
    deadline = time.monotonic() + 86400
    (args.run / "config.json").write_text(json.dumps(vars(args), default=str, indent=2))
    if not compile_tex(BLANK)[0]:
        cli.error("LaTeX sandbox self-test failed")
    board = args.run / "board"
    notes = args.run / "notes"
    output = args.run / "solutions"
    web = ["--search"] if args.search else []
    options = ["--deep-review"] if args.deep_review else []

    def stage(name, command, reserve):
        seconds = int(deadline - time.monotonic()) - reserve
        if seconds <= 0:
            print(f"{name} skipped at deadline", file=sys.stderr)
            return False
        print(f"Starting {name}", flush=True)
        try:
            subprocess.run(command, timeout=seconds, check=True)
            return True
        except (subprocess.TimeoutExpired, subprocess.CalledProcessError) as error:
            print(f"{name} failed ({type(error).__name__})", file=sys.stderr)
            return False

    if args.polish:
        options += ["--polish", args.polish]
    if args.notes:
        options += ["--notes", args.notes]
    if args.database:
        if stage("research", [sys.executable, HERE / "research.py", args.inputs, notes,
                              "notes", args.database, *web], 82800):
            options += ["--notes", notes]
        else:
            print("Proceeding without research notes", file=sys.stderr)
    board.mkdir()
    solved = stage("authors and referees", [
        args.harness.resolve(), "swarm", "latex", "--input", args.inputs, "--run", board,
        "--model", args.model, "--jobs", str(args.jobs), "--lanes", str(args.lanes),
        "--rounds", str(args.rounds), *options], 2700)
    solver = ["--z3", args.z3] if args.z3 else []
    audited = stage("dependency checks", [
        sys.executable, HERE / "audit.py", args.inputs, board, "--model", args.model, *web, *solver], 900)
    # A failed or interrupted stage must not silently pass as a completed run.
    # Preserve any finished answers. Unchecked or missing attempts become blanks.
    packaged = stage("export", [
        sys.executable, HERE / "package.py", args.inputs, board, output,
        "--expected", str(args.expected)], 30)
    if not (solved and audited and packaged):
        raise SystemExit("Incomplete batch. Inspect the stage logs and board before use.")


if __name__ == "__main__":
    main()
