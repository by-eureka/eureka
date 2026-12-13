"""Reproduce the three public batches, keeping reference solutions out of the inputs."""
import argparse
import concurrent.futures
import hashlib
import json
import re
from pathlib import Path
from urllib.request import urlopen

SOURCES = json.loads(Path(__file__).with_name("sources.json").read_text())


def fetch(root, key):
    path = root / key
    spec = SOURCES[key]
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.exists():
        data = path.read_bytes()
    else:
        with urlopen(spec["url"], timeout=60) as response:
            data = response.read()
    if hashlib.sha256(data).hexdigest() != spec["sha256"]:
        raise ValueError(f"Source digest mismatch for {key}")
    if not path.exists():
        path.write_bytes(data)


def split_first(paper):
    section = paper.split(r"\section{The questions}", 1)[1]
    questions = section.split(r"\begin{enumerate}", 1)[1].split(r"\end{enumerate}", 1)[0]
    items, depth = [], 0
    for line in questions.splitlines(keepends=True):
        if not depth and re.match(r"^\s*\\item\b", line):
            items.append([])
            line = line.split(r"\item", 1)[1]
        depth += line.count(r"\begin{itemize}") - line.count(r"\end{itemize}")
        if items:
            items[-1].append(line)
    if depth or len(items) != 10:
        raise ValueError("Unexpected question structure")
    return ["".join(item).strip() + "\n" for item in items]


def collect(root):
    with concurrent.futures.ThreadPoolExecutor(5) as pool:
        list(pool.map(lambda name: fetch(root, name), SOURCES))
    first = root / "sources/b1.tex"
    second = root / "sources/b2input.json"
    items = json.loads(second.read_text())["problems"]
    if [p["id"] for p in items] != [f"prob-{n:03}" for n in range(1, 11)]:
        raise ValueError("Unexpected problem IDs")
    for batch, questions in enumerate(
            [split_first(first.read_text()), [p["latex"] for p in items]], 1):
        for number, text in enumerate(questions, 1):
            (root / f"bench/b{batch}-{number:02}.tex").write_text(text)
    manifest = {}
    for filename in sorted((root / "bench").glob("*.tex")):
        key = {"1": "sources/b1.tex", "2": "sources/b2input.json"}.get(
            filename.name[1], f"bench/{filename.name}")
        manifest[filename.stem] = {
            "sha256": hashlib.sha256(filename.read_bytes()).hexdigest(),
            "source": SOURCES[key]["url"],
            "license": "https://creativecommons.org/licenses/by-sa/4.0/",
            "credit": f"First Proof batch {filename.name[1]} and the contributing authors",
            "extraction": {"1": "enumerate item without shared preamble",
                           "2": "latex field", "3": "verbatim"}[filename.name[1]],
        }
    if len(manifest) != 30:
        raise ValueError("Use a dedicated corpus directory")
    (root / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("directory", type=Path)
    collect(cli.parse_args().directory)
