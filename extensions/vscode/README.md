# Eureka for Lean — VS Code preview

Run Eureka's Docker-sandboxed workflows from an existing Lake project using your
own model endpoint. Inspect the live agent timeline, tool arguments and outputs,
Lean diagnostics, token plots, requests, and provider-visible reasoning. Review
candidate diffs and apply them as undoable editor changes.

This extension wraps the **dev** harness and preserves project toolchain pins.
It reuses the trajectory logic from [eureka-web](https://github.com/by-eureka/eureka-web)
(see [THIRD_PARTY.md](THIRD_PARTY.md)).

## Install

Preview packages are built under the `by-eureka/eureka` GitHub repository.
Open the pull request's **tests → vscode** workflow job and download the
`eureka-vscode-linux-<commit>` artifact. It contains:

- `eureka-lean-0.1.0-linux-x64.vsix` for ordinary Intel/AMD Linux machines.
- `eureka-lean-0.1.0-linux-arm64.vsix` for ARM64 Linux machines, including GB10.
- `SHA256SUMS` and `build-info.json` identifying the source commit and package hashes.

Extract the artifact and check it on the Linux machine:

```sh
sha256sum --check SHA256SUMS
code --install-extension eureka-lean-0.1.0-linux-arm64.vsix
```

Use the `linux-x64` filename for an x64 machine. The VS Code GUI equivalent is
**Extensions: Install from VSIX…**. These packages target Linux; installing them
into a local macOS VS Code profile does not provide a native Mac runtime.

For a Mac with an existing Linux box, connect with **Remote-SSH: Connect to
Host…**, open the project there, and install Eureka in the **SSH: host** extension
scope. The UI stays in the Mac window while the extension and harness run on
Linux. `gb10` is an ARM64 execution host, so it needs the ARM64 package even when
the Mac itself has a different architecture.

To build the packages yourself on macOS or Linux, use Node 22.13+:

```sh
cd extensions/vscode
npm ci
npm test
npm run package
```

The source and CI artifacts are backed up on GitHub. Artifacts are retained for
30 days; after Linux preview validation, versioned VSIX files and checksums can
be published as GitHub Release assets. No public release or Marketplace listing
is created by `npm run package` or ordinary CI. Marketplace publication requires
a registered publisher and a distribution license; the `publisher` string alone
does not register either. The package remains `UNLICENSED` pending that decision.

Use this preview alongside the usual Lean 4 extension and its infoview.
See [security review and remaining limits](SECURITY_REVIEW.md).

## Runtime setup

v0.1 runs **locally on Linux**, with Ubuntu 24.04 as the automatic system-install
target. Install the extension in VS Code on your Linux machine. The project,
harness, Docker containers, model API requests and verification all run on that
same machine. In a Remote SSH window, that machine is the SSH host. There is no separate execution-host service to configure.

Running requires Docker, Rust-built Eureka,
elan with the project's toolchain installed, Bubblewrap, and a working systemd
user session. macOS and Windows execution are outside the v0.1 scope.

Run **Eureka: Set Up Local Runtime**, also available in the dashboard and the
extension's Getting Started walkthrough. The managed setup:

- Installs user-scoped Rust 1.91.0 and elan when needed, without changing their
  default toolchains or shell startup files.
- Fetches a pinned Eureka dev revision with its Beam submodule into private
  extension storage, separate from existing checkouts.
- Builds a revision-specific Docker image and prepared packages without
  replacing active/stable runtime directories.
- Tests Docker bind-mount permissions, independent verification of a known
  proof, and matching host/container compiler identities before reporting ready.
- Sets the extension's paths and image automatically after successful setup.

The user-only option reuses installed system tools and working Docker access.
The optional Ubuntu 24.04 system option can install prerequisites and Docker
from its official apt repository, asking for `sudo` in a visible terminal. When
needed, it can add an executable-scoped Bubblewrap AppArmor policy without
replacing an existing profile.
Granting Docker-group access is a host-level permission change and may require
signing out of Linux and reopening VS Code after signing back in. Setup explains
systemd and Bubblewrap permission failures and can be rerun after they are fixed. It does
not disable global kernel protections or remove existing container runtimes.

Automatic setup currently provides the bundled Lean 4.35.0 / Mathlib profile in
`runtime-lock.json`. It refuses incompatible project pins before building.
Other matching runtimes can be supplied through the existing-checkout option.
The installer is a source-build preview; published prebuilt harness binaries
would remove Rust from the normal end-user setup path.

For manual setup, prepare a separate Eureka dev checkout following the
[runtime guide](../../harness/deploy/README.md). Build the harness and initialize
its `lean-beam` submodule. Set these VS Code user settings:

```json
{
  "eureka.harnessPath": "/home/me/eureka-dev",
  "eureka.packagesPath": "/home/me/eureka-dev/lean-packages-dev",
  "eureka.image": "eureka-lean:dev"
}
```

Run **Eureka: Check Runtime Setup**. This checks installation paths, Docker,
the selected image, elan, Bubblewrap and the systemd user session. The harness
then checks the **exact compiler identity and package git revisions** before a
model request. It pins the image to its immutable ID for each run.

Each project needs a runtime image and prepared packages matching its existing
`lean-toolchain` and `lake-manifest.json`. The shipped dev runtime defaults to
Lean 4.35.0; the independent verifier supports 4.35+. An older project needs a
compatible harness/verifier or an explicit port. This extension never silently
upgrades a project, installs a toolchain, pulls an image, or rebuilds dependencies.

## Choose your model

Run **Eureka: Configure Model and API Key**. Enter the API base and model, choose
authentication, and choose whether output token logprobs are required. Keys go
into VS Code SecretStorage, scoped to the exact normalized endpoint, and are
passed only to the controller's environment. Remove one with
**Eureka: Remove Saved API Key**. There are no API keys in workspace settings,
command-line arguments, webview messages, or captured request bodies.

The harness speaks **`POST <baseUrl>/responses`**, including streamed tool calls.
Remote endpoints require HTTPS; HTTP is allowed only at localhost, 127.0.0.1 or
::1 and bypasses inherited proxies. Updated harness builds reject provider redirects;
configure the final API URL.
OpenAI, compatible gateways, and locally served open-weight models can be used
when they implement that protocol and the harness's request options. Native
Anthropic `/messages` and OpenAI-style `/chat/completions` endpoints require a
Responses adapter/gateway. A model name alone does not guarantee compatibility.

Logprobs are required by default, just as in the CLI. Explicitly disable
`eureka.logprobs` if your provider omits them; DeepSeek tool-only turns can do
so. `eureka.noBearerAuth` supports an unauthenticated local model server.
The preview does not yet expose the CLI's custom authentication headers.

## Work on an existing project

Open the Lake project and save its files. Run
**Eureka: Configure Project Proof Targets** and select editable Lean files plus
fully qualified theorem names. Review the resulting `.eureka/project.json`:

```json
{
  "proof_files": ["Demo/Basic.lean", "Demo/Main.lean"],
  "verification": {
    "challenge_module": "EurekaVSCode.Challenge",
    "solution_module": "EurekaVSCode.Solution",
    "theorem_names": ["Demo.main"],
    "definition_names": [],
    "permitted_axioms": ["propext", "Quot.sound", "Classical.choice"]
  }
}
```

List **every required declaration**, including obligations in imported files.
You can add `definition_names` by editing this configuration. For definitions
only, set `theorem_names` to `[]`. The preview's automatic setup supports
root-layout Lake projects in TOML or Lean. For custom `srcDir` layouts or custom
build inputs, prepare a supported Eureka template explicitly.

Existing harness templates with root `config.json` and optional
`proof-files.json` work directly, without `.eureka/project.json`.

Then use the Command Palette or the Lean editor / Explorer context menu:

- **Run Workflow on Current File**: edit one declared proof file.
- **Ask about Selection**: include selected Lean text and line numbers in the
  task; the editable scope remains the whole file.
- **Run Workflow on Selected Files**: select several files in Explorer, or pick
  configured files from the palette.
- **Run Workflow on Project**: edit all configured proof files in one attempt.

Choose among `autoprove`, `prove`, `disprove`, `draft`, `formalize`,
`autoformalize`, `refactor`, `golf`, `review`, `diagnose`, `learn`, and
`checkpoint`, then enter instructions. `disprove` asks which configured theorem
to negate. Informalization is not currently a named harness workflow; use a
`learn` task for an explanation of formal source.

Only the selected files are editable; every configured obligation remains in
scope for verification. A run narrowed to one file can therefore fail verification
if other required proofs still have holes. Use the project scope for those tasks.

## Follow and review a run

The dashboard shows lead/helper relationships, completed model turns, live
provider-visible stream tails, paired tool calls, Lean summaries, compactions,
reports, and output/reasoning token plots. Filter by agent and load earlier
turns or disk-backed historical pages to inspect the full timeline. Live windows
retain at most 1,000 normalized events and 128 agent summaries; nested data and
individual record sizes are bounded. Long event fields are abbreviated in the
view; **Full record**, **Model request**, and **Raw JSONL** expose saved data.
**Provider-visible reasoning** opens text or summaries actually returned by the
provider. Hidden or encrypted reasoning is not available.

**Stop & save candidate** sends SIGTERM to the controller, allowing the harness
to cancel/join agents, capture candidates, and remove their containers. It does
not forcibly kill Docker or unrelated processes. Closing the dashboard leaves
the run active. Extension shutdown requests a graceful stop; if cleanup takes
longer than eight seconds it can finish outside the UI. After a lost extension
host, stored runs are labeled “controller unavailable”; this preview will not
signal a persisted PID that might have been reused. Use the original controller
session and normal harness/Docker recovery tools in that case.

After completion, **Review candidate diff** opens read-only plain-text snapshots
of your working files and the candidate. Generated `.lean` files are never
opened as Lean documents during review, because host Lean tooling can execute
source while elaborating it. **Apply candidate…** explicitly selects an attempt and replaces
all its declared proof files in one undoable workspace edit, leaving them
unsaved. Application refuses if a target changed since the run started.
Applying is an explicit acceptance of code into your trusted project: normal
Lean tooling may execute `#eval`, elaborators or plugins in accepted source,
including source whose named mathematical obligations were kernel-verified.
Candidates from reports or unfinished runs remain visibly **not certified**.
A `verified` trace status describes the completed attempt. Private owned runs
capture persisted SHA-256 receipts; modified candidate bytes are refused, and
legacy candidates without a receipt stay uncertified. Imported trace statuses
are unauthenticated claims. Lean elaboration and a controller exit code alone
do not establish verification.
Verification applies to the captured project: check again after changing other
project files or dependencies.

Runs live in this extension host's private VS Code global storage under
`runs/<uuid>/`, outside the project. Each has a template snapshot, `store/`,
`run.json`, `run.log`, and `trace.jsonl`. Snapshots copy Lean source and root
Lake build inputs only, with the original toolchain and manifest. Caches,
credentials, symlinks and run directories are excluded. Generic Markdown,
assets, custom build data, path dependencies outside the project, and retrieval
services are not included by automatic setup in this preview.

**Eureka: Open JSONL Trajectory** can inspect an existing CLI run without model
credentials or starting the harness. Keep the saved response/request files in the
run directory for artifact inspection. Paths outside that run are refused.
No trace is uploaded to a service by this extension. Trace text is rendered as
literal text in a webview with a restrictive Content Security Policy.

## Develop and verify

`npm test` checks JSONL tailing and rotation, UTF-8 boundaries, turn grouping,
usage aggregation, reasoning/stream extraction, endpoint-scoped credentials,
project snapshots, artifact containment, literal process arguments, graceful
cancellation, and DOM rendering of untrusted trace content. These tests use a
scripted controller; a real model/Docker/Lean end-to-end run is a separate check.
The setup planner and installer syntax/argument rejection are checked here;
full OS installation requires validation on a clean Ubuntu 24.04 machine.

Open this directory in VS Code and launch the extension host with the included
F5 configuration. No publishing or installation into your default profile is
performed by the build scripts. An opt-in real-runtime check is available as
`node test/runtime-e2e.cjs` with the four `EUREKA_TEST_*` variables documented
at the top of that script; it reuses an existing runtime and uses no paid API.

For a bounded paid-model check on the Linux execution host,
`node test/model-e2e.cjs` reads the key from private stdin and uses the
`eureka-local-demo` project. It permits at most six model turns and 2,048 output
tokens per turn, then requires independent verification. Do not place API keys
in shell command arguments or project files.
