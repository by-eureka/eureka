# Coordinate a repository proof run

Use the [PETSc example](../README.md#run-a-repository-swarm) to run a group of Lean workers on one host. The coordinator schedules independent tasks up to `--jobs`. Each task has one lead, one isolated workspace, and the CPU, memory and model-turn limits shown by `harness swarm --help`. Source code and peer notes sent to a model go to the configured provider. Docker workers use the dev image with networking disabled.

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

Workers address each other by task ID. The model can use `list_peers`, `send_message` and `read_messages` during a run. Inboxes support pagination and repeat reads. A task can send up to 32 messages of 2 KiB each per invocation. Inboxes live in the coordinator process. The sender's trace records deliveries. Task completion makes the candidate and note available to dependents on disk across restarts.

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
