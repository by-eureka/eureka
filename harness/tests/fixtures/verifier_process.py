#!/usr/bin/env python3
"""Record the host runner's argv and return a scripted comparator or export reply."""
import json
from pathlib import Path
import sys

control = Path(sys.argv[0]).parent
args = sys.argv[1:]
export = "--chdir" in args
record = {"args": args}
if export:
    root = Path(args[args.index("--chdir") + 1])
    module = args[args.index("reference") + 2]
    target = Path(args[args.index("reference") + 3])
    record["challenge"] = (root / (module.replace(".", "/") + ".lean")).read_text()
else:
    root = Path(args[args.index("--working-directory") + 1])
    record["candidate"] = (root / "Proofs/Solution.lean").read_text()
with (control / "invocations").open("a") as out:
    print(json.dumps(record), file=out)
mode = (control / "mode").read_text()
if export:
    target.write_bytes(b"" if mode == "empty" else b'{"fixture":"reference"}\n')
    if mode == "build-error":
        sys.exit("reference build unavailable")
elif mode == "accept":
    print("Your solution is okay!")
elif mode == "reject":
    print("Building Proofs.Solution")
    sys.exit("Proofs/Solution.lean:2:1: error: incomplete proof")
else:
    sys.exit("service unavailable")
