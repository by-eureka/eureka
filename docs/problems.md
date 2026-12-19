# Prepare a problem

A *template* is the Lake project Eureka copies for each attempt. It supplies the original statements, starting proof files, dependency pins and verification policy. In the [core example](../examples/core), `Proofs/Challenge.lean` defines the statements and `Proofs/Solution.lean` starts with holes. `config.json` names the declarations the verifier must check.

## Start with one Lean file

Save your imports, definitions and theorem statements in `Problem.lean`. Leave a `sorry` where the proof should go. For a file declaring `MyProblem.main_theorem`, run from the repository root:

~~~bash
scripts/new-problem.sh Problem.lean runs/problem MyProblem.main_theorem
~~~

Open `runs/problem/Proofs/Challenge.lean` and read the statement. The script makes a matching starting solution and writes the supplied theorem names to `config.json`. Use the fully qualified names of **all** required declarations. The script starts from the [Mathlib template](../examples/simple), so its toolchain and packages must match the [runtime](../harness/deploy/README.md#setup).

## Allow edits across files

Add `proof-files.json` to the template root. List the existing Lean files the agent may edit, relative to that root. For example:

~~~json
["ExprEval/Basic.lean", "ExprEval/Lemmas.lean"]
~~~

File-specific tools start with the first entry. Without this list, the usual edit target is `Proofs/Solution.lean`. In `config.json`, set `solution_module` to a module importing the proof files. List the obligations from every file in `theorem_names` or `definition_names`. An omitted theorem can be outside the independent check even when its file compiles.

A multi-file attempt saves `candidate/` with the original relative paths. Pass the directory to `--seed` or to [reverification](runs.md#verify-a-saved-candidate).

## Recheck a swarm task with imports

Use the whole attempt template. When a worker imports an earlier proof, the swarm writes a second form of `proof-files.json`.

~~~json
{
  "files": ["Proofs/Solution.lean"],
  "contracts": ["Proofs/Accepted/base.lean"]
}
~~~

Only `files` are editable. The worker sees the checked proof in `Proofs/Accepted/base.lean`. Before exporting the challenge, the verifier puts the original `base.lean.contract` at the same module path in a private copy. This keeps a single Lean name for each dependency, even if several branches of a proof import it. The comparator checks the candidate against that independent export. Keep both files when moving a template.

## Choose a workflow

| Goal | Workflow | Result to look for |
| --- | --- | --- |
| Find a proof | `autoprove` (default), `prove` (guided) | Verified submission, or a handoff when guidance is needed |
| Refute a conjecture | `disprove` | Proof of the negation, or an inconclusive report. Use `--refute Namespace.theorem` to choose among multiple targets. |
| Translate an informal statement | `draft`, `formalize`, `autoformalize` | Elaborated declarations. Draft can leave holes. Review the translation before using it as a trusted challenge. |
| Understand the source | `review`, `diagnose`, `learn` | Source review, diagnostic report or explanation |
| Improve a working proof | `refactor`, `golf` | Independently checked replacement. Pass `--seed` when starting from a separate solution. |
| Record progress | `checkpoint` | Verified proof if complete, otherwise a partial candidate and report |

For a golf run, add `--verify-shorter-at-limit` to verify a shorter candidate saved on the lead’s last turn. Eureka compares total lines across all editable files with their initial contents, including any seed. The ordinary verifier still decides whether to publish. The attempt records `turn_limit` and `submitted: false`.

For example, with the [model and runtime configured](runs.md#start-a-proof-run), ask for a review of an existing candidate:

~~~bash
scripts/run.sh examples/core runs/review --workflow review --seed examples/solutions/core.lean
~~~

A `REPORT` line points to `result.json`. Read `note` and `candidate` to see what the agent established. A `VERIFIED` line identifies an independently accepted proof. For `disprove`, use the saved negated template under the pool's `source/` when rechecking a refutation. Workflow instructions and their attribution live in the [workflow directory](../harness/workflows).

## Import a benchmark problem

The VeriSoftBench preparer needs Python 3.11+ and repositories containing the pinned commits. For a multi-file expression problem:

~~~bash
git clone https://github.com/utopia-group/VeriSoftBench.git
git clone https://github.com/Paul-Passeron/LeanExprEvaluator.git
scripts/prepare-verisoftbench.py VeriSoftBench LeanExprEvaluator runs/expressions --tasks 266 270
~~~

The preparer removes the selected proof bodies at their original locations and checks them against the pinned source. It supports root-layout TOML Lake libraries whose dependencies are available in the dev runtime. When comparing benchmark scores across toolchains, replay the candidate with the project's upstream verifier. Additional importers for PutnamBench, NTP4VC and Verina are in [scripts](../scripts). Run an importer's `--help` for its inputs.
