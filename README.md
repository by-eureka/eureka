# Eureka

[![Tests](https://github.com/by-eureka/eureka/actions/workflows/test.yml/badge.svg?branch=dev)](https://github.com/by-eureka/eureka/actions/workflows/test.yml?query=branch%3Adev)
[![Line coverage: 99.7%](https://img.shields.io/badge/line%20coverage-99.7%25-brightgreen)](harness/deploy/README.md#coverage)

Eureka runs Lean proof workflows from the command line. Give it a Lake project and the declarations you need proved. An agent works on a copy, and Lean independently checks the candidate against the original challenge. Prefer working in the editor? Use [Eureka for VS Code](https://github.com/by-eureka/eureka-vscode).

This guide follows `dev`. For a stable installation, use the [instructions on main](https://github.com/by-eureka/eureka/tree/main#readme). For an older run, open the documentation at the commit that produced it.

## Quick start

**Verify a known proof on Linux.** You need Git, Rust 1.91 or newer, Python 3.10 or newer, elan, Bubblewrap (`bwrap`) and a working systemd user session. This example uses only Lean's core library. It runs without Docker or a model account.

1. Clone the development branch into its own directory and build the controller.

   ~~~bash
   git clone --branch dev --recurse-submodules https://github.com/by-eureka/eureka.git eureka-dev
   cd eureka-dev
   elan toolchain install "$(cat examples/core/lean-toolchain)"
   scripts/build.sh
   ~~~

2. Compare the [completed arithmetic proofs](examples/solutions/core.lean) with the two [original theorem statements](examples/core/Proofs/Challenge.lean). Run the independent verifier from the repository root.

   ~~~bash
   check_dir=$(mktemp -d)
   mkdir "$check_dir/packages"
   PACKAGES="$check_dir/packages" scripts/reverify.sh examples/core examples/solutions/core.lean "$check_dir/result"
   ~~~

3. Look for `VERIFIED` followed by the path to the accepted file. The check covers `add_comm_nat` and `two_mul_eq`, the declarations named in the [example configuration](examples/core/config.json). The empty packages directory works for this dependency-free example.

To have a model **find** a proof, [prepare the Docker runtime](harness/deploy/README.md#setup) and [start a proof run](docs/runs.md#start-a-proof-run). The same independent check decides whether a candidate can be published.

## Start from a question in LaTeX

With the dev runtime ready and `DEEPSEEK_API_KEY` exported, give the swarm one self-contained question per file. For example, try a question whose answer is negative.

~~~bash
scripts/build.sh --detector
source scripts/env.sh
mkdir -p runs/questions
echo 'If $p$ and $q$ are primes, must $p^2+q^2$ be even?' > runs/questions/primes.tex
"$HARNESS" swarm latex --input runs/questions/primes.tex --run runs/primes \
  --packages "$PACKAGES" --image "$BEAM_IMAGE" --model deepseek-flash --effort low --logprobs=false
~~~

Read `runs/primes/results.json`. A `verified` entry links the statement review, checked Lean project and independent audit. Lean checks the proof against the locked statement. To have a fresh reader compare the entire proof with the question before release, add [`--review-proof`](docs/swarm.md#check-the-answer-against-the-question). Inspect both decisions. The translation still needs mathematical judgment.

[Review a statement before spending time on proofs](docs/swarm.md#start-from-latex) · [Replay complete First Proof examples without a model](examples/firstproof/README.md)

## Run a repository swarm

After setting up the [dev runtime](harness/deploy/README.md#setup) and exporting your model key, run the PETSc time-step adaptation example from the repository root.

~~~bash
git clone --depth 1 --branch v3.26.1 https://github.com/petsc/petsc.git runs/petsc
source scripts/env.sh
"$HARNESS" swarm --repo runs/petsc --plan examples/petsc-swarm/plan.json \
  --run runs/tsadapt --packages "$PACKAGES" --image "$BEAM_IMAGE" --jobs 4 --logprobs=false
~~~

Each worker gets source lines from the pinned commit and its own Lean workspace. Read `runs/tsadapt/report.json` for the proposals, independently verified contracts and unfinished tasks. [Generate a plan for another repository, inspect messages or resume a run](docs/swarm.md).

The same scheduler can start from an informal mathematical note. The endomap example shows a worker reusing a checked lemma and a reviewer comparing the resulting statement to the original passage. The larger PETSc campaign includes solver models, captured coefficients and executable checks. [Mathematics example](examples/math-swarm/README.md) · [PETSc numerical campaign](examples/petsc-numerics/README.md)

## Find a guide

| I want to… | Start here |
| --- | --- |
| <a name="setting-up-a-problem"></a><a name="problems-with-several-proof-files"></a>Prove a theorem from my own project | [Prepare a problem and choose the verification targets](docs/problems.md) |
| <a name="lean-workflows"></a>Explain, refactor or refute a theorem | [Choose a workflow and interpret its result](docs/problems.md#choose-a-workflow) |
| <a name="running"></a><a name="watching-a-run"></a>Watch an agent, resume a run or inspect a candidate | [Run a proof and read the results](docs/runs.md) |
| <a name="setup"></a>Set up a remote worker or a model gateway | [Runtime and deployment](harness/deploy/README.md) |
| Answer a directory of questions on another machine, with or without internet access | [Run First Proof offline](docs/firstproof-offline.md) |
| Answer First Proof Batch 4 in its plain container, without a GPU | [Answer First Proof Batch 4](docs/first-proof.md) |
| Give agents lemma search | [Retrieval tools](tools/retrieval/README.md) |
| Test a change or suggest a correction | [Contribute to Eureka](CONTRIBUTING.md) |

If a step fails or uses an unfamiliar term, include the heading, checkout commit and what you saw in a [documentation issue](https://github.com/by-eureka/eureka/issues/new).
