"""Check candidate LaTeX in isolation and export one document per input."""
import argparse
import hashlib
import json
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

BLANK = "\\documentclass{article}\n\\begin{document}\nNo solution claimed.\n\\end{document}\n"


def compile_tex(text):
    """No network, credentials, project, writable host files or shell escape."""
    executable = shutil.which("tectonic")
    cache = Path.home() / ".cache/tectonic"
    if not executable or not cache.is_dir():
        raise RuntimeError("Install Tectonic and warm its offline cache first")
    with tempfile.TemporaryDirectory() as dirname:
        source = Path(dirname) / "main.tex"
        source.write_text(text)
        # Only the input, system runtime and pre-warmed bundle enter this jail.
        # Tectonic runs to completion before pdfinfo reads the temporary PDF.
        cmd = [
            "prlimit", "--cpu=20", "--as=1610612736", "--fsize=33554432",
            "--", "bwrap", "--new-session", "--unshare-all",
            "--die-with-parent", "--clearenv", "--setenv", "HOME", "/home/check",
            "--setenv", "PATH", "/usr/bin", "--ro-bind", "/usr", "/usr",
            "--symlink", "usr/lib", "/lib", "--ro-bind-try", "/lib64", "/lib64",
            "--ro-bind-try", "/etc/fonts", "/etc/fonts", "--dev", "/dev",
            "--ro-bind", cache, "/home/check/.cache/tectonic",
            "--ro-bind", executable, "/tectonic", "--ro-bind", source, "/in/main.tex",
            "--size", "100663296", "--tmpfs", "/tmp", "--chdir", "/tmp",
            "--", "/usr/bin/sh", "-ec",
            "/tectonic --untrusted --only-cached -o . /in/main.tex >&2; "
            "exec /usr/bin/pdfinfo main.pdf",
        ]
        with tempfile.TemporaryFile() as diagnostics:
            try:
                result = subprocess.run(cmd, env={"PATH": "/usr/bin"}, timeout=35,
                                        stdout=subprocess.PIPE, stderr=diagnostics)
            except subprocess.TimeoutExpired:
                return None, "timeout"
            diagnostics.seek(0)
            warnings = diagnostics.read(65536).decode(errors="replace")
        if result.returncode:
            return None, warnings[:1200]+warnings[-800:]
        pages = re.search(rb"^Pages:\s+(\d+)\s*$", result.stdout, re.M)
        if not pages or not 1 <= int(pages[1]) <= 20:
            return None, "page limit or missing page count"
        if re.search(r"(?:undefined (?:references|citations)|(?:Citation|Reference).*undefined|"
                     r"Missing character:|errors? (?:were )?issued)", warnings, re.I):
            return None, warnings[:1200]+warnings[-800:]
        return int(pages[1]), ""


def candidates(directory, source):
    report = json.loads((directory / "report.json").read_text())
    if report["input_sha256"] != hashlib.sha256(source.read_bytes()).hexdigest():
        raise ValueError(f"Problem changed for {source.name}")
    eligible = [d for lane in report["lanes"] for d in lane
                if d["passed"] and d["votes"] == ["ACCEPT", "ACCEPT"]]
    # Identical KEEP decisions should not buy another attempt at passing
    # an audit. The first eligible copy owns the verdict for that digest.
    # If two referees support a correction, an unchanged copy of the
    # disputed draft is no longer a safe fallback, even if that copy has
    # its own pair of acceptances. Older reports do not tag revisions.
    revised = any(d.get("unchanged") is False for d in eligible)
    seen = set()
    for item in sorted(eligible, key=lambda d: int(d["id"].split("-", 1)[0][1:])):
        if revised and item.get("unchanged"):
            continue
        if not re.fullmatch(r"r\d+-draft-\d+", item["id"]):
            raise ValueError("Invalid candidate identifier")
        work = json.loads((directory / (item["id"] + ".json")).read_text())
        if hashlib.sha256(work["text"].encode()).hexdigest() != item["sha256"]:
            raise ValueError("Candidate changed")
        if work["incomplete"] is None and item["sha256"] not in seen:
            seen.add(item["sha256"])
            yield item["id"], work["text"]


def package(inputs, run, out, expected):
    sources = sorted(inputs.glob("*.tex")) if inputs.is_dir() else [inputs]
    if len(sources) != expected:
        raise ValueError(f"Expected {expected} LaTeX inputs")
    if any(s.is_symlink() or s.name.startswith(".") for s in sources):
        raise ValueError("Unsafe input path")
    pages, message = compile_tex(BLANK)
    if not pages:
        raise RuntimeError("Sandbox self-test failed. " + message)
    out.mkdir(parents=True, mode=0o700, exist_ok=False)
    log = {}
    for source in sources:
        folder = run / source.stem
        entry = log[source.name] = {"selected": None, "errors": {}, "pages": pages}
        answer = BLANK
        if (folder / "report.json").exists():
            for identifier, document in candidates(folder, source):
                path = folder / f"{identifier}-audit.json"
                audit = json.loads(path.read_text()) if path.exists() else {}
                if not (audit.get("supported") is True
                        and audit.get("challenge", {}).get("survived") is True
                        and audit.get("sha256") == hashlib.sha256(document.encode()).hexdigest()
                        and audit.get("problem_sha256") == hashlib.sha256(source.read_bytes()).hexdigest()):
                    entry["errors"][identifier] = "missing, stale or failed independent audit"
                    continue
                anonymous = re.sub(r"\\author\s*\{\s*\}", "", document)
                if re.search(r"\\(?:author|address|email|thanks|affil|institute)\b", anonymous):
                    entry["errors"][identifier] = "author metadata"
                    continue
                count, error = compile_tex(document)
                if count:
                    answer = document
                    entry.update(selected=identifier, pages=count)
                    break
                entry["errors"][identifier] = error
        (out / source.name).write_text(answer)
        entry["sha256"] = hashlib.sha256(answer.encode()).hexdigest()
        print(source.name, entry["selected"] or "abstain", entry["pages"])
    (run / "packaging.json").write_text(json.dumps(log, indent=2) + "\n")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    for arg in ("inputs", "run", "out"):
        cli.add_argument(arg, type=Path)
    cli.add_argument("--expected", type=int, default=10)
    package(**vars(cli.parse_args()))
