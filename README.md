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

## Find a guide

| I want to… | Start here |
| --- | --- |
| <a name="setting-up-a-problem"></a><a name="problems-with-several-proof-files"></a>Prove a theorem from my own project | [Prepare a problem and choose the verification targets](docs/problems.md) |
| <a name="lean-workflows"></a>Explain, refactor or refute a theorem | [Choose a workflow and interpret its result](docs/problems.md#choose-a-workflow) |
| <a name="running"></a><a name="watching-a-run"></a>Watch an agent, resume a run or inspect a candidate | [Run a proof and read the results](docs/runs.md) |
| <a name="setup"></a>Set up a remote worker or a model gateway | [Runtime and deployment](harness/deploy/README.md) |
| Give agents lemma search | [Retrieval tools](tools/retrieval/README.md) |
| Answer research problems in natural language | [First Proof](docs/first-proof.md) |
| Test a change or suggest a correction | [Contribute to Eureka](CONTRIBUTING.md) |

If a step fails or uses an unfamiliar term, include the heading, checkout commit and what you saw in a [documentation issue](https://github.com/by-eureka/eureka/issues/new).

## License

Eureka is licensed under the [Apache License 2.0](LICENSE). Bundled third-party code keeps its own license: the [Codex apply-patch adapter](third_party/codex) is Apache-2.0, the [workflow guides](harness/workflows/LICENSE) adapted from lean4-skills are MIT, and the [Lean Beam](https://github.com/leanprover/lean-beam) submodule is Apache-2.0.
