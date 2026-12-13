"""Run a timed batch, audit shortlisted answers, and export anonymous documents."""
import argparse
import hashlib
import json
import os
import subprocess
import sys
import time
from pathlib import Path

from package import BLANK, compile_tex

HERE = Path(__file__).resolve().parent


def prepare_revision(files, board, shortlist, inputs):
    """Only submit digest-matched, exported articles for a final editing round."""
    log = json.loads((board / "packaging.json").read_text())
    inputs.mkdir(mode=0o700)
    count = 0
    for source in files:
        entry = log[source.name]
        if entry["selected"] is None:
            continue
        problem = source.read_bytes()
        report = json.loads((board / source.stem / "report.json").read_text())
        article = (shortlist / source.name).read_bytes()
        if (hashlib.sha256(problem).hexdigest() != report["input_sha256"]
                or hashlib.sha256(article).hexdigest() != entry["sha256"]):
            raise ValueError("Problem or article changed since shortlisting")
        (inputs / source.name).write_bytes(problem)
        count += 1
    return count


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("inputs", type=Path)
    cli.add_argument("run", type=Path)
    cli.add_argument("--expected", type=int, default=10)
    cli.add_argument("--harness", type=Path, default=HERE.parents[1] / "harness/target/debug/harness")
    research = cli.add_mutually_exclusive_group()
    research.add_argument("--database", type=Path)
    research.add_argument("--notes", type=Path)
    revision = cli.add_mutually_exclusive_group()
    revision.add_argument("--polish", type=Path)
    revision.add_argument("--final-review", action="store_true",
                          help="Reserve a last round for local repairs of the audited shortlist")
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
    solver = ["--z3", args.z3] if args.z3 else []

    def attempt(inputs, target, rounds, extra, reserve):
        target.mkdir()
        solved = stage("authors and referees", [
            args.harness.resolve(), "swarm", "latex", "--input", inputs, "--run", target,
            "--model", args.model, "--jobs", str(args.jobs), "--lanes", str(args.lanes),
            "--rounds", str(rounds), *extra], reserve + 2700)
        reasoning = ["--deep"] if "--polish" in extra else []
        audited = stage("dependency checks", [
            sys.executable, HERE / "audit.py", inputs, target, "--model", args.model,
            *web, *solver, *reasoning], reserve + 900)
        return solved and audited

    def export(target, destination, reserve):
        return stage("export", [
            sys.executable, HERE / "package.py", args.inputs, target, destination,
            "--expected", str(args.expected)], reserve + 30)

    if args.final_review:
        initial = args.run / "draft-board"
        shortlist = args.run / "shortlist"
        revision_inputs = args.run / "final-inputs"
        # Both passes share the same clock. Leave two hours for bounded
        # revisions, fresh reviews, independent checks and the final export.
        complete = attempt(args.inputs, initial, args.rounds, options, 7200)
        if export(initial, shortlist, 7200):
            if prepare_revision(files, initial, shortlist, revision_inputs):
                revised = attempt(revision_inputs, board, 1, [*options, "--polish", shortlist], 0)
                complete = complete and revised
            else:
                board.mkdir()
        else:
            board.mkdir()
            complete = False
    else:
        complete = attempt(args.inputs, board, args.rounds, options, 0)
    # All original inputs get output files, even those absent from the
    # shortlist. Never silently fall back to a draft that failed final review.
    if not export(board, output, 0) or not complete:
        raise SystemExit("Incomplete batch. Inspect the stage logs and board before use.")


if __name__ == "__main__":
    main()
