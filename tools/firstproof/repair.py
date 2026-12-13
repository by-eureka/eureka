"""Recover a promising but rejected argument for a new independent swarm run."""
import argparse
import json
import hashlib
from pathlib import Path
from package import compile_tex


def hints(problem, source, out, critique=None):
    report = json.loads((source / "report.json").read_text())
    if report["input_sha256"] != hashlib.sha256(problem.read_bytes()).hexdigest():
        raise ValueError("Problem changed")
    lanes = report["lanes"]
    repairable = []
    for lane, attempts in enumerate(lanes):
        for item in attempts:
            audit = source / (item["id"] + "-audit.json")
            failed = audit.exists() and not json.loads(audit.read_text())["supported"]
            if "REJECT" in item["votes"] or ("REPAIR" not in item["votes"] and not failed and not critique):
                continue
            text = json.loads((source / (item["id"] + ".json")).read_text())["text"]
            repairable.append((item["votes"].count("REPAIR"), len(text), lane, item["id"], text))
    if not repairable:
        raise ValueError("No draft with just local objections")
    _, _, lane, identifier, text = min(repairable)
    generation = identifier.split("-")[0]
    reviews = []
    for offset in (1, 2):
        path = source / f"{generation}-review-{(lane+offset)%len(lanes)}-of-{lane}.json"
        reviews.append(json.loads(path.read_text())["text"])
    audit = source / (identifier + "-audit.json")
    if audit.exists():
        findings = json.loads(audit.read_text())
        reviews.append(findings["finding"])
        for probe in findings.get("probes", []):
            if probe["witness"]:
                reviews.append("Check the formalization and possible counterexample. " +
                               probe["claim"] + "\n" + probe["formula"] + "\n" + probe["witness"])
        if "challenge" in findings:
            reviews.append(findings["challenge"]["finding"])
    if critique:
        reviews.append(critique.read_text())
    _, error = compile_tex(text)
    out.mkdir(mode=0o700, parents=True, exist_ok=True)
    (out / f"{problem.stem}.txt").write_text(
        "Previous evidence. Recheck from scratch and repair all genuine objections. "
        "Prefer a shorter self-contained proof and remove irrelevant extensions. "
        "Use article, amsmath, amssymb and amsthm. Define all commands and environments.\n"
        f"<earlier>{text}</earlier>\n<compiler>{error}</compiler>\n"
        + "\n".join(f"<report>{review}</report>" for review in reviews))
    return identifier


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    for arg in ("problem", "run", "out"):
        cli.add_argument(arg, type=Path)
    cli.add_argument("--critique", type=Path)
    args = cli.parse_args()
    print(hints(args.problem, args.run / args.problem.stem, args.out, args.critique))
