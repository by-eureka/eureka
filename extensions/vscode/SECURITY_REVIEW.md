# Preview security review

A separate reviewer examined the extension, installer, and controller boundary.
The first implementation had security defects and should not be distributed.
This branch addresses the following findings before distribution as a preview.

| Finding | Severity | Change |
| --- | --- | --- |
| Reviewing a generated `.lean` file could activate host Lean tooling and execute top-level IO before acceptance. | High | Both diff sides are now read-only virtual `.txt` snapshots explicitly marked plaintext. Generated Lean file URIs are never opened for review. |
| A remote HTTP endpoint could receive credentials and source in cleartext. | Medium | HTTPS is required outside loopback addresses; loopback requests bypass inherited proxies. The harness rejects all provider redirects to prevent protocol downgrades. Endpoint keys remain scoped in SecretStorage. |
| A candidate could change while retaining its previous verified label. | Medium | Controller-owned runs capture persisted SHA-256 receipts before review/application; changed artifacts are refused. Legacy candidates without receipts stay uncertified. Imported traces are labeled unauthenticated. |
| An imported trace could exhaust extension-host memory or amplify raw JSON through pretty-printing. | Medium | Event text/nesting, live records, agents and rendered pages are bounded. Earlier history is paged from disk. Raw records are displayed without indentation amplification. |
| File checks reopened source paths, leaving symlink/size race windows. | Lower priority; requires concurrent host filesystem mutation | Linux reads now pin directories through file descriptors, reject symlink components with `O_NOFOLLOW`, bound actual reads, and check file identity metadata. Source snapshots use these reads instead of `copyFile`. |

The reviewer confirmed that the high-severity pre-acceptance execution path is
closed. CSP, literal DOM rendering, command whitelisting, direct process
arguments, and the existing Docker environment boundary prevent straightforward
trace/script injection. Controller and setup environments now use an allowlist
instead of inheriting unrelated tokens and interpreter startup hooks.

## Interaction review

The follow-up review examined sidebar messages, inline diffs, acceptance, saving,
and Undo. It found two regressions: Undo did not revalidate its destination path,
and the accepted hash could accidentally include edits made by a save participant.
Both are fixed. Undo rechecks containment and canonical identity. Automatic Undo
is granted only when the post-save document exactly matches the reviewed
candidate and has no newer unsaved edits. Otherwise, newer contents are kept and
the view explains why automatic Undo is unavailable.

The independent reviewer found no remaining blocking security regression in
these changes. Candidate source stays literal and plaintext until acceptance,
and current review IDs, workspace trust and candidate receipts still gate edits.
Discard dismisses the proposal in history and preserves workspace files and
artifacts. Native host tests exercise real saves, asynchronous save participants,
source-path replacement, filesystem aliases, newer edits and discard.

## Notes, CodeLens and project runtime review

The independent follow-up review found no blocking regression. It identified
a notes collector that re-rooted reads below the selected directory and a notes
file limit larger than the harness could read; both are fixed. Selected roots
remain pinned for bounded reads, and each file is limited to 4 MiB. New output
files stay private until acceptance, use createFile with overwrite disabled,
and Undo deletes them only if their accepted bytes remain unchanged. Native
host tests also cover multi-file creation, a substituted symlink parent and
preserving newer edits before batch Undo.

Runtime profiles are machine-scoped and override only image and package paths.
Rust retains its exact compiler and revision checks. Mathlib lemma candidates
need confirmation from Lean’s definition provider; document-version and
cancellation checks discard stale symbol/folding ranges. The reviewer caught
and verified the fix for a stale-range exception during concurrent edits.

Real Lean 0.0.244 extension tests on Linux ARM64 covered Mathlib and Tau Ceti
on Lean 4.37.0-rc1, Aeneas on 4.36.0, and the dataset demos on 4.35/4.36.
These are representative editor integrations, not a claim that every package
or whole-project harness workflow is supported. Scripted real Docker/Beam
runs checked StochBench and both LeetCode examples with their separate runtime
profiles, plus a two-note translation/report workflow. No paid API was used
for these checks.

## Run history and deletion review

The independent reviewer found three issues in the first history implementation:
missing PID evidence allowed ambiguous detached-run deletion, stale windows could
restore deleted entries, and malformed optional metadata could break history.
All three were fixed and re-reviewed with no remaining blocking finding.

Deletion requires workspace trust, a native confirmation, and a second active-run
and path check immediately before removal. Only direct UUID directories beneath
the extension's run storage authorize recursive deletion. Imported traces are
reference-only. Symlinked storage is refused; symlinks inside an owned run are
unlinked without following their targets. Missing PID evidence fails closed
unless durable metadata confirms completion. Per-ID deletion markers are applied
on save, refresh and recovery; partial batch failures report completed removals.
Recovered records are bounded and validated before use. Regression tests use
only temporary synthetic runs, including live PID checks, symlink targets,
malformed records, history beyond 100 entries and stale-window recovery.

## Home and project discovery review

The home screen adds automatic project discovery, including in untrusted
workspaces. Review identified that the old configuration reader followed links
and read without size limits, and lexical workspace membership alone allowed a
nested symlink to point at an external project. Configuration reads now use
bounded descriptors with symlink/special-file rejection, metadata and target-count
limits, and the workspace as the containment boundary. Project selection checks
canonical workspace containment before opening a configured proof file. An
explicitly opened workspace may itself be a symlink alias. Home workflow cards
only compose instructions; model execution still requires Send and existing
workspace trust, scope, runtime and credential checks.

## Trust boundaries and remaining limits

- Applying source is an explicit acceptance action into a trusted Lean project.
  Normal host Lean tooling may execute `#eval`, elaborators, plugins or native
  code in accepted source. Kernel acceptance of named mathematical declarations
  does **not** certify arbitrary source as safe to execute. Review before applying.
- Receipts bind artifacts at the extension's first observation of a completed
  owned run. They detect later modification; they are not verifier-emitted hashes
  of the exact `Frozen` bytes. A stronger attestation should come from the harness.
- A process with the same OS account can alter the extension, its settings, or
  private artifacts. This is not the isolated agent's access level. Stream-tail
  and workspace-configuration operations retain some local filesystem race
  windows and should not be treated as defenses against an already compromised
  host account.
- Setup trusts official upstream Rust/elan installers, package repositories and
  container build inputs. It is not a fully hermetic or offline installer. OS
  package installation, Docker-group access and the scoped AppArmor policy are
  explicit opt-in system changes, not implied by installing the VSIX.
- Files, prompts and provider-visible reasoning are saved privately on the host
  and sent to the configured model provider as required for the workflow.

## Validation

Regression tests cover literal trace rendering, nested/large trace bounds and
historical pages, HTTPS rules, environment filtering, symlink containment,
candidate modification rejection, project snapshots and graceful cancellation.
Native VS Code tests additionally cover Code Actions/CodeLens, plaintext native
comparison documents, accept/save/undo, save-participant changes, path replacement
and protection of newer editor contents.

A real Linux ARM64 test with an existing Lean 4.35 runtime used the extension's
snapshot/invocation/controller/trace code and a scripted loopback Responses API.
It independently verified two Lean proofs, saved a candidate on SIGTERM, confirmed
that both runs' containers were removed, and left workspace source unchanged.
That scripted check used no paid model or API credential. A subsequent bounded
real-model test used DeepSeek V4.1 Flash in the demo project: five turns, 363
output tokens, and both configured proofs independently verified. Its key was
provided through private stdin and passed only in the controller environment,
not saved to project files or logs.

Still required before a general release: a clean Ubuntu 24.04 bootstrap from
missing tools, end-user permission/relogin flows, and a real user-driven review
with the Lean extension installed. This review is not a proof of security or a
claim that accepted Lean source is safe to execute.

The installed production dependency audit reports no known advisories. The dev
packaging tools currently report three moderate transitive glob/minimatch
advisories; `npm audit fix` does not resolve them within the current dependency
constraints. Those development dependencies are excluded from the VSIX.

## Docker execution on macOS

The editor stays on the Mac. Artifact reads retain Darwin O_NOFOLLOW_ANY.
The trusted controller runs in a read-only container with the run storage and
Docker daemon socket. Docker access is privileged orchestration authority; this
container is not a sandbox for model-generated code. The provider key arrives
through stdin and is not recorded in Docker's container environment/arguments.

Agents and independent verifiers receive no socket or provider keys. They use
separate PID namespaces, no network, no capabilities, no-new-privileges, a
read-only image, private scratch space, and memory/CPU/PID limits. Only each
attempt or fresh verification project is writable. Prepared dependencies and
reference exports are read-only. The comparator still checks the exact compiler,
trusted challenge, permitted axioms and exported definitions.

Verifier containers use a vendored Docker seccomp allowlist with the namespace
and mount operations required by unprivileged Bubblewrap added. They disable
Docker's AppArmor mount restriction and masked system paths only for that
container, allowing Lake to mount procfs inside its new PID namespace. Verifiers
must run as a non-root UID with no capabilities. No host AppArmor or sysctl policy
is changed. See harness/deploy/verifier-seccomp.md. No container
requires --privileged or CAP_SYS_ADMIN. The host must support these user namespaces;
setup fails if the sample verification cannot enforce the boundary.

Closing the controller stdin pipe requests graceful cancellation. Its supervisor
removes only worker containers carrying that controller's unique run label.
Saved run deletion checks Docker as well as the local process, and fails closed
when it cannot establish that detached containers stopped. A hard-killed controller
may leave containers requiring explicit cleanup; its run cannot then be deleted.
