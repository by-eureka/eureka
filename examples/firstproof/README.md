# First Proof in Lean

Start with the mathematical statement you want checked. Each directory contains a challenge with one open theorem, a standalone proof, and a plan for workers to find proofs from scratch.

| Question | What to inspect | Tasks | Named theorems |
| --- | --- | ---: | ---: |
| [Determinant tensors](b1-09/Challenge.lean) | [One equation of degree ten](b1-09/Solution.lean) · [plan](b1-09/plan.json) | 21 | 22 |
| [Weighted trees](b2-06/Challenge.lean) | [An irreducible generator](b2-06/Solution.lean) · [plan](b2-06/plan.json) | 16 | 17 |

## Check the saved proofs

Run from the repository root after [preparing the dev runtime](../../harness/deploy/README.md#setup). These checks use Lean's bundled comparator and the pinned Mathlib packages. They need no model or API key.

~~~bash
scripts/build.sh --detector
source scripts/env.sh
export PACKAGES
for id in b1-09 b2-06; do
  base=examples/firstproof/$id
  scripts/new-problem.sh "$base/Challenge.lean" "runs/check-$id" Swarm.proposal
  scripts/reverify.sh "runs/check-$id" "$base/Solution.lean" "runs/replayed-$id"
done
~~~

Look for `VERIFIED` on both runs. Use fresh output directories to repeat the check. It covers the named theorem and its dependencies. The files also include explanatory lemmas that are useful to read separately.

## Start with the public text

The [Rust example](../../harness/examples/firstproof.rs) checks [pinned downloads](../../harness/examples/firstproof/sources.json) and writes thirty questions to a fresh directory. Its manifest gives the source and digest for each question. The inputs exclude the author solutions.

~~~bash
cargo run --locked --manifest-path harness/Cargo.toml --example firstproof -- runs/public
cat runs/public/bench/b2-06.tex
~~~

To regenerate from a local cache, use `runs/copy --offline runs/public` as the arguments after `--`. Pass a single file to the [LaTeX workflow](../../docs/swarm.md#start-from-latex) to try a fresh translation. Allow for different choices of definitions and statements on each run.

To answer a whole directory of questions with one command, use the [offline First Proof scripts](../../docs/firstproof-offline.md).

## Prove a decomposition

To test what Flash can discover starting from the same theorem, [compare proof strategies](strategy.md). Each `question.json` keeps the reviewed statement and omits the intermediate results and hints.

The plans provide the root translation, intermediate statements and mathematical hints. They record how we split the work after examining the translations and failed attempts. Workers get the statements, hints and relevant checked imports. They do not get `Solution.lean`. These are assisted runs. The standalone files combine, edit and simplify proofs from several runs, including `refactor` and `golf` attempts. New proofs will have different digests.

With `DEEPSEEK_API_KEY` exported, run the following for the tree. For the tensor use `id=b1-09` and `root=tensor`. The plan is pinned to a Git snapshot of just that question, so pass the file itself.

~~~bash
id=b2-06
root=tree
args=(--input "runs/public/bench/$id.tex" --plan "examples/firstproof/$id/plan.json"
      --task "$root" --run "runs/prove-$id" --packages "$PACKAGES" --image "$BEAM_IMAGE"
      --model deepseek-flash --logprobs=false --effort low --max-output-tokens 20000
      --jobs 3 --max-turns 60 --attempts 2)
"$HARNESS" swarm latex "${args[@]}" --review-only
jq -r '.source_reading.statement, .card.readback, .rationale' "runs/prove-$id/review/decision.json"
~~~

Read the question beside the review before starting proof search. If the reading is satisfactory, resume in place.

~~~bash
"$HARNESS" swarm latex "${args[@]}"
jq . "runs/prove-$id/results.json"
~~~

A verified result points to the complete Lean project and a separate audit. The audit checks the whole import graph in a clean workspace, compares all named theorems with their contracts, and checks the root against the reviewed statement. Its `open_evidence` must be empty. Only the root is advertised as a translation of the question. The helper lemmas have proof checks but no independent source assessments. Their `claim_reviews` entries remain `pending`.

For a separate mathematical article, follow the [offline TeX setup](../../docs/swarm.md#produce-anonymous-articles) and add `--writeups runs/papers-$id` to the proof command. A rejected article leaves the Lean result intact.

## Check the interpretation

**Determinant tensors.** The bound on the degree is chosen before the dimension. For each dimension the polynomial family is chosen before the matrices. The genericity condition uses the nonvanishing of a nonzero real polynomial. “Not identical” excludes just the constant quadruples. The proof goes further than the degree bound in the translation. `TensorProof.single` gives one nonzero homogeneous polynomial of degree ten on every finite index set of size at least two. It combines degree-five minors by summing their squares.

**Weighted trees.** We read “a single vertex” in the hypothesis as exactly one, and “a vertex” in the conclusion as at least one. An early translation lost the uniqueness requirement and several reviews passed it. The [proof](b2-06/Solution.lean) includes `Swarm.separation`, which checks the distinction on a five-vertex path with weights `3, 1, 5, 1, 3`. The form is positive definite and two vertices meet the degree condition. This separates the hypotheses. It does not refute the conclusion for that tree.

The comparator checks the formal theorem. The correspondence with the original text remains a mathematical judgment, including when the three model sessions agree.

## Sources

The problem statements are by First Proof and the contributing authors of [batch one](https://github.com/1stproof/batch-1/blob/11a4d2cbe41d9ca1a21ec7b99b025a529d206ea4/First_Proof.tex) and [batch two](https://github.com/1stproof/batch-2/blob/274625a22e4748d5f9264ba3614353461520bd20/batch-2-raw-outputs/Batch2Problems/problems.json). The Lean statements are adaptations, with notation, definitions and quantifiers made explicit. The statements and their adaptations are under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). See the provenance notes for [batch one](https://github.com/1stproof/batch-1/blob/11a4d2cbe41d9ca1a21ec7b99b025a529d206ea4/DATA-LICENSE.md) and [batch two](https://github.com/1stproof/batch-2/blob/274625a22e4748d5f9264ba3614353461520bd20/DATA-LICENSE.md). The downloader also preserves the [batch three notice](https://github.com/1stproof/batch-3/blob/5908aab1a1067d0e858294950537d0c471d7bb7f/DATA-LICENSE.md).
