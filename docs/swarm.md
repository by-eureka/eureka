# Coordinate a repository proof run

Use the [PETSc example](../README.md#run-a-repository-swarm) to run a group of Lean workers on one host. The coordinator schedules independent tasks up to `--jobs`. Each task has one lead and its own workspace. Each worker uses the CPU, memory and model-turn limits shown by `harness swarm --help`. Source code and peer notes sent to a model go to the configured provider. Docker workers use the dev image with networking disabled.

## Start with your repository

Generate a plan from a local clone. The planner resolves the revision to a full Git commit ID and assigns one task per matching regular file. This command inventories the seven C files under PETSc's adaptation subtree.

~~~bash
source scripts/env.sh
"$HARNESS" swarm plan --repo runs/petsc --revision v3.26.1 \
  --prefix src/ts/adapt --extension c --output runs/inventory.json
~~~

Edit the task goals to name a numerical invariant, boundary condition, or relationship between modules. Split long files using inclusive, one-based line ranges. Group related functions from several files in the same task when their behavior is coupled. Repeat `--extension` to select other file types. Inputs must be UTF-8, with at most 4 MiB per blob. The runner reads Git objects directly, so local source edits do not affect an assignment.

The [pilot plan](../examples/petsc-swarm/plan.json) uses these fields.

| Field | Meaning |
| --- | --- |
| `id` | Unique task address using letters, digits, hyphens or underscores |
| `goal` | Research question for this worker |
| `sources` | Entries of the form `{"path":"src/file.c","lines":[10,48]}`. Omit `lines` for the entire file |
| `depends_on` | Tasks whose reports or verified proofs must be available before this task starts |
| `contract` | Optional operator-authored Lean file and required theorem names, e.g. `{"file":"History.lean","theorems":["History.terminal"]}`. Paths are relative to the plan |
| `imports` | Subset of `depends_on` whose verified Lean modules should be in scope |

The coordinator uses an explicit dependency graph so a run can be inspected, bounded and replayed. Separate assignments, source citations and a synthesis step follow the [orchestrator–worker pattern](https://www.anthropic.com/engineering/multi-agent-research-system). For a numerical example, the PETSc pilot gives the CFL controller and the time-step dispatcher to different workers, then sends both handoffs to the worker checking their combined behavior.

## Share discoveries and reuse proofs

Workers address each other by task ID. The `coordinate` tool can send directly, broadcast, publish or subscribe to a topic, observe events by cursor, discover agents and declarations, and read or update a shared entry by revision. Writes take a request ID. Retrying the same request returns its original action ID. Direct sends allow 32 messages per attempt, each up to 2 KiB. A resource lock expires and supplies a fencing token for guarded writes. The compatibility tools `list_peers`, `send_message` and `read_messages` use the same persistent board. A restarted lead can read messages from an earlier attempt.

Workers can call `flag_finding` to record a concrete concern, an original source line, supporting evidence and assumptions. The controller checks the location against that worker's assigned ranges and saves each observation for human review. Findings survive a later worker failure. Inspect `attempts/*/findings.json` across all attempts, including retries.

A task without a contract runs `autoformalize`. The `reported` status means the worker returned a candidate after Beam synchronized the file. Read the declarations, holes, assumptions and cited C lines before adopting a translation as a contract. A task with a contract gets its statements from the operator and runs the existing independent verifier. The `verified` status covers the named Lean theorems under the contract's model. A C execution or a correspondence review provides separate evidence about that model.

For a proof that builds on another proof, list the parent's ID in both `depends_on` and `imports`. Write the child contract using the parent's declarations directly. The coordinator supplies import headers. It builds the reference from the original parent contracts and exports it before checking the solution against the accepted parent implementations. Transitive imports follow the same rule. Use disjoint Lean declaration names across imported modules. Other dependency artifacts arrive as plain text in the worker's `handoffs.txt` and `handoff-<id>.txt`.

Read the [PETSc trial results and public API reproduction](../examples/petsc-swarm/README.md) for the measured input size, retries, and verified cross-module witness.

## Follow and resume a run

Every attempt has a separate directory under `attempts/`. Read `template/source.txt` for the input and original line numbers. The run stores its source revision and plan fingerprint, immutable image ID, per-task times, attempt paths, evidence hashes and worker notes. While the coordinator is running, inspect its per-task checkpoints and messages.

~~~bash
jq '{status,started,finished,attempt,detail}' runs/tsadapt/tasks/*.json
jq -c 'select(.event == "swarm_message") | {from,to,body}' runs/tsadapt/attempts/*/trace.jsonl
~~~

On exit, `report.json` collects the records, including failed tasks and their blocked dependents. Candidate paths there are relative to the run directory. Inspect the attempt's `store/pool-*/attempts/attempt-000001/result.json` for model usage and the worker verdict. For a verified task, replay the candidate with `scripts/reverify.sh` using that attempt's template.

Interrupt with Ctrl-C to stop dispatch and allow active workers to save their candidates. Repeat the same command and run directory to retry unfinished work. The coordinator checks the plan, contract bytes and completed candidate hashes before reusing evidence. When available it seeds the next attempt from the last saved Lean file. Increase `--max-turns` on a retry if agents exhausted their budgets. A new or edited plan needs a new run directory. The [managed-run guide](runs.md) covers the underlying single-project artifacts and verifier.

## Delegate a proof and inspect its history

The coordinator gives each ready obligation one owner. On resume it prioritizes earlier attempts and shared prerequisites in the initial ready queue. Each lead has a private Lean workspace. Set `--helper-budget 1` to allow one optional helper per obligation attempt. The lead can spawn it from a synchronized seed, continue working, and collect its candidate with `wait_subagents`. The lead chooses which edits to submit. All descendants share the budget. With `--jobs J --helper-budget H` there are at most `J × (1 + H)` active worker sandboxes.

The design borrows ready-leaf selection, exclusive ownership, isolated authoring and repair-first dispatch from AutoformBot. Eureka has one coordinator per run. Its run lock and attempt identities give it local ownership and recovery. Operators can use separate model names for drafting, proof, retry and helper work. The review index counts cached input, input and output by role and recorded model, including workers that ran on unsuccessful attempts. Legacy receipts lacking a model name appear under `unrecorded`. Compare those totals with accepted results, retries and exclusions when evaluating a routing change. [AutoformBot worker](https://github.com/facebookresearch/autoform-bot/blob/00933ba4744655036f777ce15c14e216bf5b8d8c/autoform_cli/work_loop/worker.py) · [AutoformBot claims](https://github.com/facebookresearch/autoform-bot/blob/00933ba4744655036f777ce15c14e216bf5b8d8c/autoform_cli/claims.py) · [Cursor swarm economics](https://cursor.com/blog/agent-swarm-model-economics)

The obligation graph displays sources, targets, blockers and imported results. Its `statements` edges give a worker a trusted statement before the proof is ready. Its `related` edges supply context and may form cycles. The optional coverage ledger records mapped, decomposed, deferred or excluded areas with a rationale. A project profile chooses Core or the pinned Mathlib and gives workers the mathematical context. An obligation can also list assumptions, exclusions and pinned observations.

~~~bash
"$HARNESS" swarm graph --repo . --plan examples/math-swarm/plan.json --query fixed
"$HARNESS" swarm graph --repo . --plan examples/math-swarm/plan.json --run runs/endomaps --actions
~~~

The second command reads a consistent SQLite snapshot. Edges identify per-agent order, delegated workers, collected handoffs, prerequisite results, delivered observations and shared revisions read by a worker. An explicit `after` edge records the worker's declared reliance on a prior action. A commit records the artifact digest and distinguishes a reported draft from a verified contract. A run from an older controller can restore its terminal evidence on resume. Its earlier actions have no recorded history.

## Check a statement against its source

A project can require both a proof check and a faithful source assessment. Start from a completed task, extract the blind statement, and give the reader only `blind.json`. Give a separate reviewer the resulting account and `source.json`. That packet records the Git commit, cited passages, assumptions, exclusions and any assigned observations. Reader and reviewer labels are self-declared. Supply their texts as UTF-8 files.

~~~bash
target=(--repo . --plan examples/math-swarm/plan.json --run runs/endomaps
        --packages runs/empty-packages --task common)
"$HARNESS" swarm prepare "${target[@]}" --output runs/common-review
"$HARNESS" swarm readback --blind runs/common-review/blind.json --reader reader-one \
  --text readback.txt --output runs/common-review/card.json
"$HARNESS" swarm assess "${target[@]}" --source runs/common-review/source.json \
  --card runs/common-review/card.json --reviewer reviewer-two --verdict faithful \
  --rationale rationale.txt --output runs/common-review/decision.json
"$HARNESS" swarm assess "${target[@]}" --check runs/common-review/decision.json --accept
~~~

`assess --check` checks freshness for faithful, gap and inconclusive verdicts. Add `--accept` to require a faithful judgment and proof evidence. For a contract this uses its independently verified receipt and matching candidate hash. For a draft it also kernel-replays the frozen package in a fresh sandbox. `swarm review --check-models` runs independent draft replays in bulk. For Mathlib pass `--packages` with the prepared, pinned packages.

Preview a revision with `swarm revise --repo REPO --from-plan OLD --from-run RUN --plan NEW --dry-run`. Replace `--dry-run` with `--run NEW_RUN` to copy eligible artifacts and write `impact.json`. The old run remains available. Proof reuse requires matching contracts, toolchain, library and dependency fingerprints. A draft also depends on the assignment, cited text and referenced statements. Recheck a source decision against the new run. The probe follows the elaborated statement into project definitions and records its pinned library boundary. If the source coverage changes while the theorem stays the same, its proof and source assessment can have different outcomes. [AutoformBot review procedure](https://github.com/facebookresearch/autoform-bot/blob/00933ba4744655036f777ce15c14e216bf5b8d8c/autoform_cli/reference/skeleton-and-review.md)

## Proposed multi-host execution

The current run lock gives one coordinator ownership of a local run. For a multi-host run, keep the same proof worker and add a Rust worker command that pulls ready obligations from a shared coordinator. A host advertises the toolchain, libraries and execution slots it can supply. Each assignment pins the inputs, names its required evidence and carries a budget. A chapter of mathematics and a directory of source files can both contribute obligations to one run.

Use PostgreSQL for claims, dependency state and completion receipts, and an object store for immutable artifacts addressed by digest. In one short transaction, claim a ready obligation, advance its attempt generation and set a lease expiry using database time. A worker can renew the lease while Lean or the model is busy. It uploads its candidate before submitting the digest. An independent checker reads the pinned inputs and candidate. In one transaction, record the checked result and release each satisfied dependency exactly once. A lost response can repeat the same submission. A replacement generation fences late submissions. Review of source fidelity has its own receipt. [PostgreSQL row locking for queue consumers](https://www.postgresql.org/docs/current/sql-select.html#SQL-FOR-UPDATE-SHARE)

Use ready work and its queue age to size each worker pool. Reserve capacity for checking and source review, account for helpers against the same run budget, and stop admitting new drafts when review backs up. A worker waiting for a delegated lemma can checkpoint and return its slot. Send a handoff to the requesting obligation or its subscribers. The action graph records who used the result. The obligation graph determines which work becomes ready.

The first distributed acceptance test needs two independent hosts. Interrupt a worker after upload, drop a completion acknowledgement and let a replaced worker return late. Check that there is one accepted artifact, its dependent becomes ready once, and an unrelated obligation continues. The PETSc solver plan begins with 42 ready obligations. The Runge–Kutta plan begins with one proof that unlocks twelve, and the endomorphism notes have four initial obligations plus one dependent. These exercise three different demands on the worker pool. Record checked, source-reviewed obligations per hour and per dollar alongside stale work and review queue age.

## Audit a release

Choose a task as a release root. The audit includes its transitive proof imports. Repeat `--task` to assemble more roots, or omit it to require the entire plan. The following example checks both endomorphism theorems and includes the existing review of the common fixed-point characterization.

~~~bash
"$HARNESS" swarm audit --repo . --plan examples/math-swarm/plan.json --run runs/endomaps \
  --packages runs/empty-packages --task common --decision examples/math-swarm/review/decision.json \
  --output runs/common-release
~~~

The Rust controller builds a fresh project from the recorded candidates. After the build container exits, it copies only the expected compiled Lean modules into a new directory. A second offline container loads those objects with the pinned libraries, checks declaration safety and axioms, and replays the root package. For contracts it also builds the operator's original statements separately and compares their elaborated types and reachable definitions. A missing target, a changed definition, an unfinished helper or a failed replay stops the audit. Every advertised target must be a public theorem in its assigned module. Multiple roots in one package must have distinct declaration names.

`audit.json` records the selected targets, source and object digests, kernel result, image, toolchain, checker and per-claim review status. The coverage table gives the count of planned, selected and faithfully reviewed claims in each source area. `observed.json` records the module imports and the constants used by declaration types and bodies. Unclassified public theorems can include generated constructors' equality lemmas. Classify the source-level claims you intend to advertise before interpreting these counts.

For a draft with multiple results, give the task a `claims` array. Each entry has a Lean `name`, an intended `statement`, and optional `assumptions` and pinned `sources`. A task can also list `supporting` declaration names. Contracts take their target list from `contract.theorems`. Legacy drafts use `Swarm.proposal`. See the [two CGNE claims](../examples/petsc-numerics/cgne-claims.json).

Add `--declaration NAME` to `swarm prepare` and `swarm assess` to review a particular theorem. Pass its decision to the package audit with `--decision FILE`. Repeat for each reviewed claim. With `--require-reviews`, any pending, stale, inconclusive or gap decision produces a nonzero exit after the kernel-checked receipt has been written. The decision labels still identify their authors by self-report. Supply `--previous OLD_RELEASE` on a new audit to see which elaborated statements, proofs, source judgments and module import scopes need another look. Each release gets a fresh kernel check.

## Work ahead of an unfinished lemma

A worker can draft against named operator contracts while their proofs are in progress. The command below uses the mathematical example's saved candidate. Omit `--candidate` to start a drafting worker with the ordinary model and runtime options.

~~~bash
"$HARNESS" swarm speculate --repo . --plan examples/math-swarm/plan.json --task common \
  --packages runs/empty-packages --candidate examples/math-swarm/verified/Proofs/Accepted/common.lean \
  --output runs/common-conditional
~~~

The conditional audit opens the named theorem contracts in the transitive import closure, checks the candidate's statement against the operator baseline, and records the actual remaining assumptions in `conditional.json`. The output has its own directory. Supply `--conditional runs/common-conditional` to a normal `swarm` run with the same plan. Once all ordinary prerequisites finish, the coordinator passes the saved proof through its independent comparator with the discharged imports. Only a successful comparator result can supply a verified dependency to another worker.

The [AutoformBot implementation walkthrough](autoform-bot/soundness.md) traces the upstream checks behind this design. The [source index](autoform-bot/source-index.md) links to the exact upstream revision.
