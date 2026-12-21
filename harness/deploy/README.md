# Native Lean and Beam runtime

By default the harness starts a local Docker container for each attempt. For remote execution it can create a [TACC pod per attempt](#tacc-proof-pods). Each container runs its own Beam MCP server and has a private writable Lean project with read-only prepared dependencies. Model credentials stay on the controller. Local Docker containers use `--network none` by default.

This runtime belongs to the `dev` channel. Keep it in a separate checkout from
stable `main`; see [development and promotion](../../CONTRIBUTING.md).

## Setup

Start from the root of a separate Linux dev checkout with Rust 1.91+, Python 3.10+, Docker, elan and Bubblewrap. Check that `docker info` and `systemd-run --user --wait --pipe --quiet true` succeed as the user who will run Eureka. The host verifier uses the template’s Lean toolchain.

```bash
elan toolchain install "$(cat examples/simple/lean-toolchain)"
git submodule update --init --recursive
scripts/build.sh
scripts/setup-runtime.sh
```

`setup-runtime.sh` builds `eureka-lean:dev` from the pinned Beam submodule revision, verifies the downloaded Lean release checksum, prepares the pinned Mathlib cache, and extracts packages into `lean-packages-dev/`. Set `IMAGE` and `PACKAGES` to use different names. Package extraction publishes the directory only after it completes; an existing destination is never overwritten.

The default template, image and packages must be upgraded together. Before calling the model, the harness checks package git revisions and compares the image's compiler commit with the template's host compiler. It then uses the image's immutable ID for the run.

After setup, look for the printed **Runtime image** and **Prepared packages** paths. [Start a proof run](../../docs/runs.md#start-a-proof-run) using the same checkout.

If Docker startup and cleanup both fail, the attempt's `result.json` records both errors and the path to the retained workspace. The controller retries container removal by run label before exiting.

### Change the toolchain

Read the template’s `lean-toolchain` and `lake-manifest.json` together. For an upgrade, pin Mathlib, regenerate the manifest, then build into a new image tag and package directory. The setup script reads the compiler from `examples/simple/lean-toolchain`. Add official archive digests for new releases to [lean-releases.json](lean-releases.json). The [native test matrix](../../.github/workflows/test.yml) records the compiler versions exercised by CI.

## LiteLLM and Tapis authentication

Set `BASE_URL` to the model gateway's API base (including `/v1` if the route uses it). Eureka appends `/responses`. For a gateway that authenticates solely with a Tapis token, export `TAPIS_TOKEN` privately on the controller and run:

```bash
BASE_URL=https://gateway.example/v1 MODEL=served-model NO_BEARER_AUTH=true \
  scripts/run.sh examples/simple runs/gateway --header-env X-Tapis-Token=TAPIS_TOKEN
```

If LiteLLM also requires a bearer key, omit `NO_BEARER_AUTH` and supply the LiteLLM key through `API_KEY_FILE`. Each `--header-env HEADER=ENV_VAR` reads its value on the controller. Use the gateway's final URL. Model requests stop on redirects to keep the prompt and credentials on the configured endpoint. Pass the same header flags when calling `scripts/restart.sh`. The `TAPIS_TOKEN_FILE` configured for provisioning proof pods is independent of model authentication.

## Nix environment for CRAFT

Use Nix 2.27+ with flakes enabled and a Git checkout with submodules. For a downstream flake, use `git+https://github.com/by-eureka/eureka?ref=dev&submodules=1` and commit the consumer's lock file.

```bash
nix build --no-link .#runtimeSource .#buildTools
nix develop
```

The shell sets `EUREKA_NIX_SOURCE_PATH` to the packaged source under `share/eureka`. CRAFT can copy that tree to a writable installation for the build and run scripts. For a worker image build from that copy, set `BEAM_REV` to the consuming Eureka revision's `lean-beam` gitlink (`git rev-parse HEAD:lean-beam` in the pinned checkout). Use the runtime setup above for the matching Lean SDK, worker image and packages. Running the verifier requires Linux with a working user systemd manager and unprivileged user namespaces.

## Verification

Lean 4.35+ supplies `lake comparator --config config.json`, its matching exporter and kernel checker. The separate Comparator checkout, `--comparator` flag and Landrun dependency are removed. Lake uses Bubblewrap to build and export untrusted code; systemd bounds the entire process tree. Shared packages are mounted read-only, and verification starts from a fresh trusted template with only the candidate source substituted.

A successful compile or speculative probe is not a verified proof. Publication requires matching statements and dependencies, permitted axioms, and independent kernel acceptance. There is no custom `allow_bv_decide` exemption: native assertions must satisfy the bundled verifier's axiom policy. Old `enable_nanoda` configurations should use `external_kernels` instead.

Lean 4.35's exporter can panic when a named declaration is missing. The harness records that as an operational failure, retries once, and never publishes the candidate. Known proof rejections remain distinct from infrastructure failures.

## Optional retrieval

For lemma search, [set up the retrieval service](../../tools/retrieval/README.md). It runs on a separate internal network and mediates outbound searches for the agents.

## Migrating existing runs

The former Beam fork's gateway, remote workers and Tapis attachment format are not supported by current upstream Beam. The corresponding setup and bridge scripts are removed. Existing services and run directories are not changed by this migration. Stop old runs using their original checkout before retiring those services.

Old proof sources and handoff notes can be reused, but their Lean 4.33 project manifests and prepared packages cannot. Create a new template with the current build files, port the trusted challenge and candidate, and pass `--seed /path/to/candidate.lean` for a new run. Keep the original theorem statements intact. Run the same harness on a Docker-capable remote host when execution needs to happen there; `BASE_URL` independently selects a remote model provider.

## Tests

Run the offline Rust and Python tests from the repository root. The ignored verifier, sandbox and lifecycle tests additionally need the corresponding Linux runtime.

```bash
cargo test --locked --manifest-path harness/Cargo.toml --lib --test responses
python3 -m unittest discover -s harness/tests -p 'test_*.py'
cargo test --locked --manifest-path worktrees/Cargo.toml
cargo test --locked --manifest-path harness/Cargo.toml --test lake_verifier -- --ignored --nocapture
HARNESS_IMAGE=eureka-lean:dev cargo test --locked --manifest-path harness/Cargo.toml --test sandbox -- --ignored --nocapture
python3 -m venv .venv
.venv/bin/pip install -r harness/tests/requirements.txt
scripts/build.sh --detector
HARNESS_PACKAGES="$PWD/lean-packages-dev" HARNESS_IMAGE=eureka-lean:dev .venv/bin/python harness/tests/lifecycle.py -v
```

### Coverage

CI fails when a gated module drops below its threshold. Most controller modules, the verifier, the worktrees library, the Python helpers and retrieval require full line coverage. The CLI, model client and search have slightly lower floors, set in the [workflow](../../.github/workflows/test.yml). The README badge records the combined first-party line coverage of the Rust, Python helper and retrieval reports at commit `dd533f6`: 6,032 of 6,046 lines (99.7%). Update it from the same CI artifacts when the figure changes.

The `rust-unit-coverage` CI job reports lines, functions and regions per source file for the harness library, CLI and worktrees library. It includes in-source test code compiled into those targets. The [workflow](../../.github/workflows/test.yml) pins the coverage tool and records two LLVM JSON reports. To reproduce the reports on Linux with the same `cargo-llvm-cov` and `llvm-tools-preview` installed, run these from the repository root:

```bash
cargo llvm-cov --locked --manifest-path harness/Cargo.toml --lib --bins
cargo llvm-cov --locked --manifest-path worktrees/Cargo.toml --lib
```

On Linux, install the measurement and dashboard dependencies with `python -m pip install coverage==7.13.4 -r harness/requirements.txt` in your test virtual environment. Run `bash harness/tests/python-coverage.sh /tmp/eureka-helper-coverage` with the environment active. The `harness-python-coverage` CI artifact contains `unit.json` for isolated tests and `regression.json` for the full helper suite. Both reports count every tracked Python program in `scripts/` and `harness/` outside the tests. Retrieval has its own report.

The lifecycle suite uses scripted HTTP responses with real Docker, Beam and verification. The prepared Mathlib CI job also runs the model smoke CLI and checks the saved proof for each example. The optional retrieval case runs only when `HARNESS_RETRIEVAL_IMAGE` is set and its service is running. To test a host native Beam installation, set `HARNESS_BEAM_MCP` to its executable and `HARNESS_PACKAGES` to matching dependencies, then run `cargo test --locked --manifest-path harness/Cargo.toml --test beam_surface -- --ignored --nocapture`. Its `lean-toolchain` selector must resolve to that installation through elan.

For a bounded real-model check, set `DEEPSEEK_API_KEY` in the environment and run:

```bash
python3 scripts/smoke-model.py --packages "$PWD/lean-packages-dev" --output runs/model-smoke
```

This checks arithmetic and Mathlib proofs with `deepseek-flash`, at most 12 turns each. It explicitly disables logprobs because DeepSeek tool-only responses can omit them. Normal runs retain the strict logprob default. Results and proof artifacts are saved under the chosen output directory; credentials are not saved.

Pass `--template /path/to/template` with the corresponding image and packages to check another compiler.

## TACC proof pods

To give each lead or helper a remote worker, follow [Run proof attempts on TACC pods](tapis/README.md). It covers image preparation, resource settings, a two-pod test and cleanup receipts.
