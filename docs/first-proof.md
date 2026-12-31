# Answer First Proof Batch 4

## Competition profile

Run `scripts/first-proof-export.sh runs/first-proof` on a clean competition revision. Use the Dockerfile, hardware declaration, license and instructions in that export. The [competition profile](../harness/deploy/first-proof/README.md) runs the Rust swarm and the independent article workflow on the same questions. Rust owns credentials, the request limit, the deadline and paper delivery.

## Standalone OpenRouter profile

The following instructions describe the separate, configurable OpenRouter build. Export it with `scripts/first-proof-export.sh PROVIDER OUT`. Its defaults for providers, models, restarts and parallel attempts differ from the fixed competition profile.

[First Proof](https://1stproof.org/) builds a submission with `docker build`, starts it once with a plain `docker run` on an EC2 instance with 8 vCPUs, 64 GB of memory and no GPU, and stops it after 24 hours. The models are open-weight and are called at a public provider.

[harness/deploy/first-proof.Dockerfile](../harness/deploy/first-proof.Dockerfile) is that image, and [first-proof-hardware.json](../harness/deploy/first-proof-hardware.json) its `hardware.json`. [first-proof-export.sh](../scripts/first-proof-export.sh) writes the repository to submit: these two at the root, [a README.md](../harness/deploy/first-proof-README.md) with the list of models, and the current commit under `src/`.

~~~bash
docker build -f harness/deploy/first-proof.Dockerfile -t submitter-run .
docker run --rm -v "$PWD/input.json:/data/input/input.json:ro" -v "$PWD/output:/data/output" \
  --env-file secrets.env submitter-run
~~~

`secrets.env` holds `API_KEY` and can set the other variables that [scripts/first-proof.py](../scripts/first-proof.py) lists, such as `MODEL`, `PROVIDER` and `MAX_REQUESTS`.

## What runs

`first-proof.py` writes "No solution claimed." for every problem at once, then starts [firstproof-run.sh](../scripts/firstproof-run.sh). The [swarm](swarm.md) looks for Lean proofs, and `firstproof-ask.py` asks for whole articles in plain language, which eight quick referees, three thorough ones and two critics read. Three readers check that it gives [what the question asks for](firstproof-offline.md#check-that-the-article-answers-the-question), and three more [compare the known theorems](firstproof-offline.md#compare-the-known-theorems) that it uses. Others then have to [prove its steps](firstproof-offline.md#make-readers-prove-the-steps) themselves, and a [second model](firstproof-offline.md#ask-a-second-model) reads it last. A rejected article goes back to its author with the report, up to twice. The author of an accepted one [goes over it once more](firstproof-offline.md#go-over-an-accepted-article-once-more). After eight failed attempts at a problem, new ones [start from notes on the failed ones](firstproof-offline.md#start-again-from-what-failed) until the run ends. Author and readers see definition notes and [published results](firstproof-offline.md#quote-published-results) that the run finds on arXiv. An answer is replaced only by an article that passed all of its checks. One with a Lean proof also has to [prove every step on the page](firstproof-offline.md#read-its-article-alone) before it replaces an answer in plain language. The run ends by itself after 23.5 hours.

| Output | Content |
| --- | --- |
| `<id>.tex` | the answer, at most 20 pages |
| `tokens.jsonl` | one line per model call: step, model, provider, input, cached, output and reasoning tokens, and the provider's own report |
| `progress.json` | rewritten every minute, with the answers so far, the token counts and the last call that the provider refused |
| `run.log` | what happened when |

All model calls pass through a proxy inside `first-proof.py`. It listens on 127.0.0.1 in a container that publishes no port. Only that process holds the provider's key. It pins one host, limits the calls at once and repeats calls that the provider turned away.

## Isolation without Docker, Bubblewrap and systemd

A plain container can start none of the three. [harness/src/bin/confine.rs](../harness/src/bin/confine.rs) stands in for `bwrap` and `systemd-run` under their own names, so Lake's comparator, the release audit and the TeX step call it as they always do. With `--image local`, proof attempts run under it too.

| Threat | What stops it |
| --- | --- |
| Proof code reads the key, other attempts or the answers | Every attempt and every check has its own user. Landlock allows reading only the system, the Lean packages and its own project |
| It changes trusted files | Landlock allows writing only in the build directory, or in an attempt's own project |
| It uses the network | Landlock denies TCP, and a seccomp filter denies every socket other than `AF_UNIX`, `io_uring` and the x32 system calls |
| It keeps running | At the end or the deadline, everything of that user is killed in one call |
| It leaves a process behind that changes a build after the check has read or built it | Each step of a check ends with everything that it started, before the next step begins |
| It takes all the memory | Each check has a limit (12 GiB unless the caller sets one), and so has each attempt. Below 3 GiB of free memory, on the machine or under the container's own limit, the largest attempt ends |
| It fills the disk | Below 10 GiB of free space, the attempt that holds the most ends and loses its files above 1 MiB |

The launcher needs Landlock ABI 4 (Linux 6.7) and refuses to run anything on an older kernel. It also refuses every option it does not know, a `--tmpfs` that would have to hide something readable, and a check that would own a system directory or `/data`. It accepts these options without enforcing them:

- `--size`: a temporary directory has no size limit. The callers limit the size of each file and the run time.
- `--share-net`: the network stays closed. Lake would allow it for resolving dependencies, which the image already has.
- `--new-session`: there is no terminal to protect.
- `--dev`, `--proc` and `--dir`: the container's own `/dev` and `/proc` stay in place. Only the null, zero, full and random devices are open.
- `--user`, `--wait`, `--pipe`, `--quiet`, `--collect` and `--expand-environment=no` of `systemd-run`: it always behaves that way.

Compared with Bubblewrap and systemd, this protection is missing:

- Hidden paths give an error instead of being absent, and `/proc` lists the other processes. Their memory and environment stay closed.
- There is no CPU limit.
- A command of an attempt can leave processes behind, as in a Docker container, because Lean's server has to survive it. They end with the attempt and cannot reach the files of a check.
- Before Linux 6.12 (Landlock ABI 6), nothing but the separate users stops signals and abstract sockets between processes.

## Test the image

[first_proof_container.py](../harness/tests/first_proof_container.py) attacks all of this inside the image. The forged proofs of [lake_verifier.rs](../harness/tests/lake_verifier.rs) and the harness's Lean, TeX and audit suites run there too, with `HARNESS_IMAGE=local`. After the image itself:

~~~bash
docker build -f harness/deploy/first-proof.Dockerfile --target harness -t submitter-build .
docker build -f harness/deploy/first-proof-tests.Dockerfile -t submitter-tests .
docker run --rm -e API_KEY=canary-key submitter-tests
~~~
