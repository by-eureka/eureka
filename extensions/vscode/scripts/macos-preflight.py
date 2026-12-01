"""Check the guest paths and Linux tools before starting a model run."""
import json
import os
from pathlib import Path
import subprocess
import sys

source, packages, image, unlimited, runs, names = sys.argv[1:]
if not os.path.ismount(runs):
    sys.exit("Eureka's private run directory is not mounted. Run Eureka setup in this VS Code profile.")
if not Path(source, "lean-beam/skills/lean-beam/SKILL.md").is_file() or not Path(packages).is_dir():
    sys.exit("Check the guest harness and packages paths in Eureka settings.")
harness = Path(source, "harness/target/debug/harness")
if not os.access(harness, os.X_OK):
    sys.exit("The guest harness is missing. Run Eureka setup.")
missing = [name for name in json.loads(names) if not Path(packages, name).is_dir()]
if missing:
    sys.exit("The guest runtime is missing packages: " + ", ".join(missing))
os.environ["PATH"] = os.path.expanduser("~/.elan/bin") + ":" + os.environ["PATH"]
if unlimited == "true" and "--unlimited-turns" not in subprocess.check_output([harness, "--help"], text=True):
    sys.exit("Update the guest harness for unlimited turns.")
for command in (["elan", "--version"], ["bwrap", "--version"],
                ["systemd-run", "--user", "--wait", "--pipe", "--quiet", "true"],
                ["docker", "image", "inspect", "--format", "{{.Id}}", "--", image]):
    subprocess.run(command, check=True)
