"""Summarize final artifacts and reported tokens without counting checkpoint copies twice."""
import argparse
import json
import re
from collections import Counter
from pathlib import Path


def summary(folder):
    counts = Counter()
    for path in folder.glob("r*.json"):
        name = path.stem
        match = re.fullmatch(r"r\d+-(draft|review)-\d+(?:-of-\d+)?(-attempt|-retry)?", name)
        if not match or (not match[2] and (folder / f"{name}-attempt.json").exists()):
            continue
        data = json.loads(path.read_text())
        if data["request"].startswith("skipped:"):
            counts["skipped"] += 1
            continue
        counts[match[1] + "s"] += 1
        counts["incomplete"] += int(data["incomplete"] is not None)
        counts["tokens"] += data["usage"]["input_tokens"] + data["usage"]["output_tokens"]
    for path in folder.glob("r*-audit.json"):
        counts["audits"] += 1
        counts["tokens"] += json.loads(path.read_text())["usage"]["total_tokens"]
    report = folder / "report.json"
    counts["peer_supported"] = 0
    if report.exists():
        data = json.loads(report.read_text())
        counts["peer_supported"] = sum(int(d["passed"]) for lane in data["lanes"] for d in lane)
    return counts


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("board", type=Path)
    args = cli.parse_args()
    packaging = args.board / "packaging.json"
    exported = json.loads(packaging.read_text()) if packaging.exists() else {}
    fields = ["drafts", "reviews", "skipped", "incomplete", "audits", "tokens", "peer_supported"]
    print("problem", *fields, "export", sep="\t")
    for folder in sorted(args.board.iterdir()):
        if (folder / "trace.jsonl").exists():
            row = summary(folder)
            choice = exported.get(folder.name + ".tex", {}).get("selected", "pending")
            print(folder.name, *(row[k] for k in fields), choice or "blank", sep="\t")


if __name__ == "__main__":
    main()
