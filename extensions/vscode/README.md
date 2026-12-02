# Eureka for Lean — VS Code preview

Run Eureka's Docker-sandboxed workflows from an existing Lake project using your
own model endpoint. Inspect the live agent timeline, tool arguments and outputs,
Lean diagnostics, token plots, requests, and provider-visible reasoning. Review
candidate diffs, accept and save changes, and undo them from the same view.

This extension wraps the **dev** harness and preserves project toolchain pins.
It reuses the trajectory logic from [eureka-web](https://github.com/by-eureka/eureka-web)
(see [THIRD_PARTY.md](THIRD_PARTY.md)).

## Install

Preview packages are built under the `by-eureka/eureka` GitHub repository.
The extension stays at `0.1.0` during unreleased development. Identify preview
builds by their source commit and checksum in `build-info.json` and `SHA256SUMS`;
building or installing a VSIX does not publish a release.
### macOS

Download the `eureka-vscode-darwin-<commit>` artifact from the pull request's
**tests → vscode-macos** job and unzip it. In that directory run:

```sh
shasum -a 256 --check SHA256SUMS
code --install-extension eureka-lean-0.1.0-darwin-arm64.vsix --force
```

Use `darwin-arm64` for Apple silicon VS Code or `darwin-x64` for Intel VS Code.
Reload the window after replacing an earlier preview. Open the local Lake project
in desktop VS Code. The assistant, Lean editor, run history and candidate review
use your Mac workspace.

Install and start Docker Desktop, then choose **Eureka: Set Up Local Runtime**.
The extension downloads a prebuilt **Lean core** or **Mathlib** runtime, validates
its toolchain and dependency pins, and independently verifies a sample proof.
No local Rust build, elan installation for Eureka, or separate VM setup is needed.
The Lean editor continues to use the project's normal local Lean installation.

During development, build an image with `bash scripts/build-docker-runtime.sh core`
from the repository root, then select **Use an existing runtime image** and enter
`eureka-runtime:dev-core`. Published profiles use `ghcr.io/by-eureka/eureka-runtime`;
core previews are published by CI after integration into dev, with other profiles
selected through the image workflow. A preview tag is resolved
to an immutable image ID before setup/run. The extension remains version 0.1.0.

The controller is trusted with the selected API key and Docker access. Each
agent attempt and independent verifier runs in a separate restricted container,
without the key or Docker socket. Only run snapshots are writable; accepted edits
are applied through VS Code. Dependencies live in a read-only Docker volume keyed
by the exact image ID. Different Lean/package profiles never replace an active run.

Choose **Eureka: Configure Model and API Key** after setup. HTTPS endpoints must
be reachable from Docker. On macOS, literal loopback endpoints are forwarded to
Docker Desktop's `host.docker.internal`, so a model server on your Mac can be used.
API keys are sent through a private stdin pipe, not Docker environment metadata.

Use the Mac project path as the key in `eureka.projectRuntimes` for different
projects, and select each project's complete runtime image. The Docker backend
uses dependencies baked into that image; its packagesPath is `/opt/eureka/packages`.
Custom toolchains/dependencies need a corresponding image; the extension checks
exact pins and does not change the project's Lean version or manifest.

### Linux and Remote SSH

Download the `eureka-vscode-linux-<commit>` artifact from **tests → vscode**,
unzip it on the Linux extension host, then run:

```sh
sha256sum --check SHA256SUMS
code --install-extension eureka-lean-0.1.0-linux-arm64.vsix --force
```

Use `linux-x64` for Intel/AMD Linux. The GUI equivalent is **Extensions: Install
from VSIX…**. For an existing remote Linux box, connect with VS Code Remote SSH,
open the project there and install Eureka in the **SSH: host** scope. Reload
the window after replacing an earlier preview.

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

The execution environment is Linux, with Ubuntu 24.04 as the automatic system-install target. On macOS, setup uses the existing Docker Desktop engine. On a Linux desktop or in a Remote SSH window, the extension runs the controller on the extension host.

Running requires Docker, Rust-built Eureka,
elan with the project's toolchain installed, Bubblewrap, and a working systemd
user session.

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

The Mathlib option provides the bundled Lean 4.35.0 / Mathlib profile in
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

For projects with different dependencies or compilers, add host-owned profiles
keyed by the absolute project folder in **Remote Settings (JSON)**:

```json
{
  "eureka.projectRuntimes": {
    "/home/me/math-project": {
      "image": "eureka-lean:mathlib-435",
      "packagesPath": "/home/me/runtimes/mathlib-435/packages"
    },
    "/home/me/rust-proofs": {
      "image": "eureka-lean:aeneas-436",
      "packagesPath": "/home/me/runtimes/aeneas-436/packages"
    }
  }
}
```

Each image must contain a Beam build compatible with its Lean compiler. The
Rust controller receives the selected image and prepared dependencies per run;
each attempt gets a separate container. Global defaults apply when the exact
project path has no profile. Use the path under which you open the project;
symlink aliases need their own entry. Profiles never change an active run.
Automatic Docker setup supports the pinned Mathlib and core images. Arbitrary
project-specific runtime builds are not automated yet.

Run **Eureka: Check Runtime Setup** from a Lean file. This checks the selected
project’s required package directories, installation paths, Docker,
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

For long runs, set `eureka.maxTurns` to `0` (unlimited), `eureka.effort` to
`max`, and `eureka.maxOutputTokens` to the per-response allowance supported by
your provider. DeepSeek's Responses API supports a combined output cap including
reasoning; for example `300000`, not a separate reasoning-only token budget.
There is no cumulative token cap or overall run deadline. Context compactions
have no lifetime count limit and preserve the original task and sandbox files.
Individual API idle, tool and verification timeouts still detect stuck work.
Stop remains available, and extension shutdown still requests cancellation.
Unlimited turns require the updated harness; older checkouts are rejected with
setup guidance before a model call.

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

Click the **Eureka ε** Activity Bar icon (or run **Eureka: Open Assistant**).
Choose a workflow and scope in the composer, describe the task, and press Enter.
Shift+Enter adds a new line. Your draft stays intact while a run is active.
The composer retains the last Lean editor as context when you focus the sidebar.
The model button opens endpoint configuration; setup is available from the menu.

Native entry points also include:

- **CodeLens** above declarations: Prove, Explain, and Refactor. These use the
  Lean extension's document symbols. Mathlib `lemma` macros omitted from those
  symbols are confirmed through Lean’s definition provider and bounded with its
  folding ranges. Actions appear after Lean has processed the declaration.
  Enable **Editor: Code Lens** if they are hidden.
- **Code Actions** for Lean selections and lines, plus editor context actions.
- **Explorer** actions on selected Lean files or a folder of configured files.
- **Command Palette** actions for the current file, a selection, files, or project.
- **Ctrl+Alt+E** to open Eureka, **Ctrl+Alt+Enter** to ask about a selection
  (Cmd+Option on a Mac client).
- A **status bar** entry and native progress with cancellation.

Selection scope includes the passage and line numbers in the task; its editable
scope remains the whole file. Folder scope includes configured proof files
inside that folder. Project scope includes all configured proof files.

Choose among `autoprove`, `prove`, `disprove`, `draft`, `formalize`,
`autoformalize`, `refactor`, `golf`, `review`, `diagnose`, `learn`, and
`checkpoint`, then enter instructions. `disprove` asks which configured theorem
to negate. Informalization is not currently a named harness workflow; use a
`learn` task for an explanation of formal source.

Only the selected files are editable; every configured obligation remains in
scope for verification. A run narrowed to one file can therefore fail verification
if other required proofs still have holes. Use the project scope for those tasks.

## Autoformalize notes

With a destination Lean project open, run **Eureka: Autoformalize Notes into
Lean**, or select notes in Explorer and use its context action. Choose Markdown
(`.md`, `.markdown`), plain text (`.txt`), LaTeX (`.tex`), or a folder containing
them. The preview accepts up to 128 UTF-8 files, 4 MiB per file and 64 MiB total.
PDF and TeX execution are not supported.

Choose a new output folder under a declared Lean library and enter any priorities
or conventions. Each note gets a proposed Lean module. The agent receives the
selected text in a private snapshot, with a manifest mapping inputs to outputs;
it is asked to report coverage, assumptions and remaining proof holes. Your
notes and workspace remain unchanged until **Accept & save** creates the modules.
Review translations as mathematical proposals: Lean type checking does not
establish that the translation faithfully captures the notes. These runs are
report workflows, not independently certified proofs.

Review or discard each file, or **Accept all & save**. Undo removes newly created
modules only while their accepted contents remain unchanged. Existing files are
never overwritten as new note outputs. After accepting, configure proof targets
in the new modules to start a proof workflow.

[Dataset playground instructions](examples/datasets.md) cover StochBench, the
LeetCode/Aeneas examples, notes inputs and their different runtime requirements.

## Eureka home

The sidebar starts on **Home**. Use the Home tab, the ε button, or **Eureka: Open
Home** to return. Workflow cards prepare a draft for Prove, Formalize, Draft,
Refactor or Explain; review the instructions and send when ready. Existing draft
text is preserved. **Notes to Lean** opens the notes selection flow. Recent runs
open directly, and the running count leads to active runs in the browser.

**Choose proof file…** lists configured files across Lake projects in the open
workspace, including nested projects. The current project card shows the compiler,
file, and whether it is a proof target. Setup links show the configured model and
runtime; **Check runtime** performs the actual preflight checks.

If a file is outside the proof scope, Eureka names the allowed files and offers
the picker before checking the runtime. It does not silently add files to the
scope or change verification targets. Discovery reads bounded configuration files,
rejects symlinks outside the workspace, and considers up to 200 configuration
files and 2,000 proof targets. Each project supports up to 512 configured files.

## Browse and delete runs

Open **Runs** in the Eureka sidebar, its history icon, or **Eureka: Browse Runs**
from the Command Palette. Search tasks, file names, projects and models across
all saved runs. Filter by project or status, sort by date, and page through 50
results at a time. Stars pin useful runs; the pencil gives a task a recognizable
name. **Quick switch…** / **Eureka: Switch Run** opens VS Code's searchable picker.
The sidebar and editor keep separate search filters.

Use a row's trash button, or check multiple rows and choose **Delete (N)**.
**Select page** selects eligible runs on that page; selections carry across pages
and clear when you change the filters. **Eureka: Delete Saved Runs** offers a
native multi-select picker. A confirmation names the runs and explains what will
be removed. Deletion permanently removes owned run traces, snapshots and candidates.
Workspace files, including previously accepted changes, stay intact. Imported
trajectories lose only their history entry; their source files stay intact.

Active runs cannot be deleted. Detached runs require evidence that their
controller has exited; when no PID or completion metadata exists, return to the
original window to stop the run. Deletion markers prevent another open window
from bringing deleted entries back. Saved history no longer stops at 100 entries;
older runs with valid metadata are recovered from extension storage on startup.

## Follow and review a run

**Task** shows the instructions, current phase, recent tool activity, and saved
result. **Trace** shows one compact row per model turn. Expand only the turns
you want, then click a tool or Answer / Reasoning / Request to open its inspector.
Search loaded turns, filter edits or Lean diagnostics, choose an agent, or click
the token activity chart. Scrolling up pauses following; **Jump to latest**
resumes it. Earlier pages load from disk. The sidebar's expand button opens the
same task in an editor tab with more space.

Live windows retain at most 1,000 normalized events and 128 agent summaries;
nested data and individual record sizes are bounded. **Full record**, **Model
request**, and **Raw JSONL** expose saved data. **Provider-visible reasoning**
shows text or summaries actually returned by the provider. Hidden or encrypted
reasoning is not available. **Show findings in Problems** publishes the loaded
candidate's diagnostics with an explicit candidate label; source links open only
configured workspace proof files.

**Stop & save candidate** sends SIGTERM to the controller, allowing the harness
to cancel/join agents, capture candidates, and remove their containers. It does
not forcibly kill Docker or unrelated processes. Closing the dashboard leaves
the run active. Extension shutdown requests a graceful stop; if cleanup takes
longer than eight seconds it can finish outside the UI. After a lost extension
host, stored runs are labeled “controller unavailable”; this preview will not
signal a persisted PID that might have been reused. Use the original controller
session and normal harness/Docker recovery tools in that case.

After completion, click **Review changes**. **Changes** contains the file list,
a bounded unified diff, the verification label, and a persistent **Accept & save**
action. Multi-file reviews also offer **Accept all & save**. Acceptance applies
one undoable workspace edit and saves the chosen files. The view then offers
**Open file** and **Undo accepted changes**; Undo restores and saves the previous
contents only if there are no newer edits. The editor's normal Undo also works.
**Discard changes** keeps your workspace source and dismisses the candidate.
The saved run stays available under **Review again**; no artifacts are deleted.
If your files changed since the task began, automatic acceptance is disabled;
**Refresh comparison** rereads the workspace after a conflict or review error.

**Full comparison** opens VS Code's native read-only diff. Both sides are virtual
plaintext snapshots with `.txt` names. Generated `.lean` file URIs are never
opened during review: host Lean tooling can execute source during elaboration.
Accepting is an explicit addition of executable code to your trusted project.
Normal Lean tooling may execute `#eval`, elaborators or plugins in accepted
source, including source whose named mathematical obligations were verified.
Candidates from reports or unfinished runs remain visibly **not certified**.

**Continue from this result** starts a new attempt in the same project and proof
scope, seeded with the previous saved candidate after its integrity check.
It is a new run with new API usage; it does not steer an already-running model.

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
cancellation, conflict detection, bounded diff previews, long-run collapse/filter
behavior, draft retention, keyboard tab navigation, discard, and literal DOM rendering of untrusted trace content. These tests use a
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

Run `npm run test:host` for a native VS Code check (on Linux CI:
`xvfb-run -a npm run test:host`). It downloads VS Code 1.95.3, the minimum
supported series, into the ignored `.vscode-test` directory. To reuse an existing
VS Code binary, set `EUREKA_VSCODE_EXECUTABLE` to its Electron executable.
The runner creates an isolated profile and workspace; no user project, model API
or Docker runtime is used.

This checks native code actions and declaration lenses, plaintext comparison
documents, actual accept/save/undo/discard, asynchronous save participants,
source-path replacement and protection of newer edits. It seeds history with an
in-memory ExtensionContext and uses real VS Code APIs for editor and save
operations. The lower-level `test/host.ts` also accepts `EUREKA_SMOKE_WORKSPACE`
and `EUREKA_SMOKE_RESULT` when invoked directly by `--extensionTestsPath`.

For a real Lean integration check, set `EUREKA_LEAN_PROJECT` to a prepared Lake
project, `EUREKA_LEAN_EXTENSION` to an installed `leanprover.lean4` directory,
and `EUREKA_LEAN_FIXTURE` to a JSON file, then run `npm run test:lean-host`
(under `xvfb-run -a` on headless Linux). Example fixture:

```json
{
  "label": "mathlib",
  "file": "/home/me/mathlib/Mathlib/Data/Nat/Basic.lean",
  "declarations": ["div_right_comm"],
  "lemmas": ["succ_injective", "leRecOn_injective"]
}
```

This uses an isolated VS Code profile with the actual Lean extension, checks
CodeLens/Code Actions and compiler diagnostics, and retains a JSON report.
The pure/native mock-provider tests remain fast CI checks. `test/package-runtime.cjs`
checks an existing configured project in the real Docker/Beam runtime;
`test/notes-runtime.cjs` checks notes capture, multi-file output and reporting.
Both use a scripted loopback endpoint, leave original sources untouched, and
make no paid API calls.
