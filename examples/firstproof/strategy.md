# Compare proof strategies

How much work can the swarm do when we give it only the theorem? Compare two runs on [weighted trees](b2-06/Challenge.lean) or [determinant tensors](b1-09/Challenge.lean). Both use the same `Challenge.lean`. The question is already formalized. To test translation as well, [start from LaTeX](../../docs/swarm.md#start-from-latex) in a separate run.

| Run | Supplied to Eureka | Who chooses the intermediate results |
| --- | --- | --- |
| A | `question.json` | Flash |
| B | The same `question.json` | A separately configured strategist, with Flash for Lean work |
| C | `plan.json` and its lemma files | The person who prepared the plan |

Use fresh run directories. Keep prior proofs, plans and notes out of A and B. The harness reads the files named by the plan and the pinned source. Neither the strategist nor a worker has a checkout of these examples.

## Prepare the experiment

Follow the [setup and question download](README.md#start-with-the-public-text). Run the commands below in Bash at the repository root with `DEEPSEEK_API_KEY` exported. These steps use paid inference once review starts.

~~~bash
scripts/build.sh --detector
source scripts/env.sh
id=b2-06
root=tree
base=examples/firstproof/$id
out=runs/compare-$id
mkdir -m 700 "$out"
"$HARNESS" swarm index --source "$PACKAGES/mathlib/Mathlib" \
  --exclude FirstProof --exclude 1stProof --output "$out/catalog.db"
cat > "$out/flash.json" <<'JSON'
{
  "provider": "worker",
  "model": "deepseek-flash",
  "effort": "low",
  "max_sessions": 4,
  "max_turns": 24,
  "max_output_tokens": 32768,
  "library_index": "catalog.db",
  "lean_experiments": 10
}
JSON
~~~

Use `id=b1-09` and `root=tensor` for the other question. The index reads committed Lean files at HEAD in a Git checkout. To include another library, add another `--source` with the path of its module directory. Exclusions skip files whose path or contents contain the named text, ignoring case and punctuation. Inspect the library yourself for prior solutions. Search results give the module path and a signature excerpt. Always check the full type in Lean.

## Compare the statements

~~~bash
common=(--input "runs/public/bench/$id.tex" --task "$root"
        --packages "$PACKAGES" --image "$BEAM_IMAGE"
        --model deepseek-flash --logprobs=false --effort low
        --jobs 3 --max-turns 200 --max-output-tokens 32768
        --attempts 5 --seconds 21600 --proof-tokens 1250000)
a=(--run "$out/a" --plan "$base/question.json")
c=(--run "$out/c" --plan "$base/plan.json")
"$HARNESS" swarm latex "${common[@]}" "${a[@]}" --review-only
"$HARNESS" swarm latex "${common[@]}" "${c[@]}" --review-only
cat "runs/public/bench/$id.tex"
echo
cat "$base/Challenge.lean"
jq '{verdict, source_reading, card, rationale}' "$out"/{a,c}/review/decision.json
cmp "$out/a/locked/$root.lean" "$out/c/locked/$root.lean"
~~~

Read both decisions. Check the [interpretation](README.md#check-the-interpretation) and confirm that the statement fingerprints match. Each decision also covers the assignment. The two assignments can have different source fingerprints because the curated root has a hint. Use each decision only with its own inputs. A reader can still pass an incorrect translation.

## Run the proofs

~~~bash
"$HARNESS" swarm latex "${common[@]}" "${a[@]}" \
  --math-planner "$out/flash.json" --decompose 32 --challenge-stalled
"$HARNESS" swarm latex "${common[@]}" "${c[@]}"
~~~

An unfinished proof gives a nonzero exit code. Keep its artifacts and run the other condition too. The six-hour clock starts at the first invocation for each run, including review. To avoid counting a long pause, use fresh output directories and pass `--decision` with the path of the corresponding completed review. Use the same time allowance and available resources in both runs.

To try B, use another fresh directory, the same question plan and the same options as A. Change only the [strategist settings](../../docs/swarm.md#choose-a-mathematical-strategist) and record the model and limits. Calls to a strategist on the worker endpoint share the Flash output allowance. A direct OpenAI strategist has a separate budget. Report that additional cost and keep the worker allowance fixed. We have run A and C with Flash. We have no live result for B.

## Read the evidence

~~~bash
jq . "$out"/{a,c}/results.json
jq '.note | fromjson' "$out/a/mathematics/result.json"
cargo run --locked --manifest-path harness/Cargo.toml --example compare_plans -- \
  "$out/a" "$out/c" > "$out/comparison.json"
jq '.question, (.runs[] | {run, status, elapsed_seconds, proof_budget, work})' \
  "$out/comparison.json"
~~~

The [Rust example](../../harness/examples/compare_plans.rs) reads stopped, single-question runs with a plan and an output limit. It checks each review against its own packet. It rejects differences in the question passages, locked file bytes, statement fingerprint, image ID or proof limit. Check the commands, package versions and settings separately. It reads receipts and does no proof checking.

* Count a solved problem once, when `results.json` points to a verified release. Read the audit. A checked reduction can still have false premises.
* `work.by_model` separates strategy, planning, repair and proof sessions across revisions. It excludes translation, review and articles. `unfinished_sessions` counts missing receipts. Compare usage with the ledger when a stream broke or a process stopped.
* `proof_graphs` shows which lemmas were verified, refuted, blocked or carried forward. Follow a refuted task into the next revision to see what changed. `failed_checks` counts rejection logs for proposed reductions, including compiler failures. It does not count false conjectures.
* `elapsed_seconds` uses the batch start and the last modification time of `results.json`. It includes review, audits and pauses. Measure on the original filesystem before copying results.

For a cost estimate add `--rates rates.json` after `--`. Set prices per million tokens for each model in the receipts. For example, one [DeepSeek tariff](https://api-docs.deepseek.com/quick_start/pricing/) gives `{"deepseek-flash":{"input":0.30,"cached":0.006,"output":1.20}}`. The estimate charges uncached input, cached input and output separately. It uses one rate per category throughout. Discounts, tool fees and unreported usage can change the invoice.

## What the runs showed

A fresh run of C on commit `0af26ad` with the settings above and previously checked decisions gave the following results. Each task used one worker attempt.

| Question | Verified tasks | Flash turns | Output tokens | Elapsed seconds |
| --- | ---: | ---: | ---: | ---: |
| Weighted tree | 16/16 | 320 | 412,257 | 1,853 |
| Determinant tensor | 21/21 | 393 | 280,243 | 1,566 |

We also tried restarting from a stalled Flash plan for the tree. The plan required every nonzero lattice vector to have norm at least the minimum weight. After a prover handed back that step, a different Flash worker found and proved a counterexample in 69 turns. Take a star with centre weight 2 and leaf weights 2, 2, 2 and 3. The vector `(2, 1, 1, 1, 1)` has squared norm 1. The comparator accepted the negation of the proposed lemma. The next strategist received the proof, kept the bilinearity result and switched to comparing two summands of the exceptional vertex. That still left a gap in the integer minimization argument. We count the restart separately from A. A refuted premise earns no credit for solving the question.

A smaller test isolates [one of the tree lemmas](b2-06/lemmas/Potential.lean). With a hint about Cramer's rule, Flash proved it in 18 turns and 10,453 output tokens. Given just the statement, one Flash strategy produced six lemmas and a detour through the rationals. That run took 93 turns and 64,298 output tokens. In a later run with Lean experiments, Flash checked that the determinant criterion works over an integral domain. It stayed over the integers and supplied a direct proof in 15 turns and 15,010 output tokens. All three proofs passed replay. There were changes to the harness between runs. These observations explain a proof choice and give no estimate of the average benefit of the tool.
