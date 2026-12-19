# Compare proof strategies

How much work can the swarm do when we give it only the theorem? Compare two runs on [weighted trees](b2-06/Challenge.lean) or [determinant tensors](b1-09/Challenge.lean). Both use the same `Challenge.lean`. The question is already formalized. To test translation as well, [start from LaTeX](../../docs/swarm.md#start-from-latex) in a separate run.

| Run | Supplied to Eureka | Who chooses the intermediate results |
| --- | --- | --- |
| A | `question.json` | Flash |
| B | The same `question.json` | A separately configured strategist, with Flash for Lean work |
| C | `plan.json` and its lemma files | The person who prepared the plan |

Use fresh run directories. Keep prior proofs, plans and notes out of A and B. The harness reads the files named by the plan and the pinned source. Neither the strategist nor a worker has a checkout of these examples.

## Prepare the experiment

Follow the [setup and question download](README.md#start-with-the-public-text). Run the commands below in Bash at the repository root. The comparison uses `DEEPSEEK_API_KEY`. A [Chat deployment](#let-one-deployment-do-the-planning-and-proving) uses its own credentials. Both workflows spend tokens from the first `--review-only` command.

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

## Let one deployment do the planning and proving

To start from LaTeX, set `HPC_BASEURL` to the [Chat Completions base](../../docs/runs.md#use-another-provider), `HPC_MODEL_ID` to the served Flash model ID and `API_KEY_FILE` to a private key file outside the checkout. Use the index and settings above. The strategist inherits the worker connection and takes its model ID from the JSON file.

~~~bash
reply=131072
jq --arg model "$HPC_MODEL_ID" --argjson limit "$reply" \
  '.model = $model | .max_output_tokens = $limit | .outline_review_turns = 24 |
  .peer_questions = {max_calls:3, max_turns:16}' "$out/flash.json" > "$out/chat.json"
raw=(--input "runs/public/bench/$id.tex" --run "$out/raw"
     --wire-api chat --base-url "$HPC_BASEURL" --api-key-file "$API_KEY_FILE"
     --model "$HPC_MODEL_ID" --effort '' --logprobs=false
     --packages "$PACKAGES" --image "$BEAM_IMAGE" --jobs 2 --helper-budget 0)
"$HARNESS" swarm latex "${raw[@]}" --review-only --attempts 1 --max-turns 30 --max-output-tokens 16384
jq . "$out/raw/results.json"
~~~

Read the question, locked file and decision together. After a gap, repeating the review command lets Flash revise the translation. Once the statement is faithful, run the proof. Choose `reply` to fit the server's output limit. It covers reasoning and the answer together. Use the same value for the strategist and the workers, including peers.

~~~bash
"$HARNESS" swarm latex "${raw[@]}" --math-planner "$out/chat.json" \
  --decompose 32 --review-lemmas --challenge-stalled --attempts 5 \
  --max-turns 200 --max-output-tokens "$reply" --seconds 28800 --proof-tokens 1250000
~~~

Inspect `p001/translation-*/mathematics/packet.json` under `$out/raw` for any hints. Check that the first strategy uses just the question, the locked file and the general assignment. Translation and review fall outside the proof allowance. Run [the measurement](#read-the-evidence) on `"$out/raw"` alone and check the model names in both `preparation.by_model` and `work.by_model`.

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

The [Rust example](../../harness/examples/compare_plans.rs) reads stopped, single-question runs with a reviewed target and an output limit. Give it a single directory to measure one run, including a run that started from LaTeX. With two or more directories it compares the final locks. It checks each review against its own packet. It rejects differences in the question passages, locked file bytes, statement fingerprint, image ID or proof limit. Check the commands, package versions and settings separately. It reads receipts and does no proof checking.

* Count a solved problem once, when `results.json` points to a verified release. Read the audit. A checked reduction can still have false premises.
* `preparation.by_model` includes translation and review for each draft, including rejected ones. A supplied decision consumes no reader turns in the measured run.
* `work.by_model` separates strategy, peer questions, planning, repair and proof sessions across revisions, including work on a subsequently refuted answer. Neither count includes article writing. `unfinished_sessions` counts missing receipts. Compare usage with the ledger when a stream broke or a process stopped.
* `proof_graphs` shows which lemmas were verified, refuted, blocked or carried forward. Follow a refuted task into the next revision to see what changed. `failed_checks` counts rejection logs for proposed reductions, including compiler failures. It does not count false conjectures.
* `elapsed_seconds` uses the batch start and the last modification time of `results.json`. It includes review, audits and pauses. Measure on the original filesystem before copying results.

For a cost estimate add `--rates rates.json` after `--`. Set prices per million tokens for each model in the receipts. For example, one [DeepSeek tariff](https://api-docs.deepseek.com/quick_start/pricing/) gives `{"deepseek-flash":{"input":0.30,"cached":0.006,"output":1.20}}`. `estimated_token_cost_usd` covers proof work and `estimated_preparation_cost_usd` covers translation and review. Each estimate charges uncached input, cached input and output separately. It uses one rate per category throughout. Discounts, tool fees and unreported usage can change the invoice.

## What the runs showed

For the controlled runs on commit `0af26ad`, I supplied the checked decisions and set the same 1,250,000 output token allowance for A and C. In A the strategist used high effort, up to 20 turns and 65,536 tokens per turn, with library search and no Lean experiments. Provers used the settings above. The example configuration now lets the strategist try ideas in Lean. I ran each condition once. Elapsed time includes contention with other jobs.

| Question | Plan | Root | Flash turns | Output tokens | Elapsed seconds |
| --- | --- | --- | ---: | ---: | ---: |
| Weighted tree | C | Verified | 320 | 412,257 | 1,853 |
| Weighted tree | A | Open | 115 | 998,004 | 6,770 |
| Determinant tensor | C | Verified | 393 | 280,243 | 1,566 |
| Determinant tensor | A | Open | 340 | 1,250,000 | 4,547 |

Each curated task took one attempt, 16 for the tree and 21 for the tensor. In the tensor run with plan A, three workers spent a combined 468,966 tokens proving versions of the same injectivity result. Only one finished. In the tree run the planner repeatedly relied on a false lower bound. The last prover abstained before the token allowance ran out.

### Where the tensor argument came from

Flash proposed testing the $5 \times 5$ minors of restricted matrix flattenings of the tensor. The outline left a gap in the converse. A prover found a way to compare two column blocks and sent the argument back to the planner. The rank bound gives a common subspace $M$ of dimension at most four. For every index $a$, it contains the graph of $w \mapsto r_a w$ on the three-dimensional row space $H_a$. Here $r_a$ is the ratio of the two block multipliers. If $r_a \ne r_b$, then

$$
(u,v) \mapsto (u+v, r_a u+r_b v)
$$

injects $H_a \times H_b$ into $M$. This would put six independent vectors in a space of dimension at most four. That forces the ratios to agree. The next plan separated this dimension argument from the work of establishing the required spaces and maps.

I restarted from the first handoff and four rejected revisions of the split, with a newer harness (`1cc58f7`). Flash reused three checked tasks and proved injectivity once for all the modes. The comparator accepted the full theorem against the same lock. The audit covered 241 declarations and 14 targets, including two `True` declarations used to share definitions.

The proof uses four families of minors of degree at most five. It does not need the outline's claim that the full flattenings fail on constant tuples. That claim was mistaken. A determinant with four rows from the same three-row matrix is already zero.

The successful branch recorded 22 Flash sessions, 349 turns and 937,780 output tokens including the shared history. The ledger charged 970,548. Two other restarts with different remaining allowances ran out of tokens. I selected the checkpoint. I kept the curated plan and prior solutions outside the model inputs. These restarts show one way to finish from a promising partial argument. Counting them as fresh runs would overstate how often the swarm finds the argument.

### A fresh start on the same tensor theorem

In a separate run on `6459331`, Flash used the original lock and no prior proof files. The planner introduced a single lemma with the same mathematical content as the goal. The prover reached 200 turns with a partial proof. The next worker started from those exact bytes and finished in 55 turns. The proof uses the normal vector to each three-row space to handle triples with three equal labels. Comparator accepted the result and the release audit covered 162 declarations. Including planning, the run took 258 turns, 313,478 output tokens and 2,040 seconds. A single large task can work. Eureka now asks the planner to reconsider a bare reference to one open lemma, but lets the planner keep it.

In a second fresh run on `09e5471`, the strategist used the example configuration above. It proposed the slice argument described below, with eight intermediate results. A worker repaired the reduction in seven turns. Comparator accepted all nine targets, and the release audit covered 204 declarations. The run took 340 turns, 414,799 output tokens and 1,606 seconds. Both fresh runs used the original lock and the same allowance as C. We changed the harness between runs.

### From LaTeX to a different argument

I also tried the original tensor question without a supplied Lean file. The first translation let the number of output coordinates vary with $n$. Review was inconclusive. I kept that draft and its review, changed the translation workflow in `848aff9` and restarted. Flash stated both readings as a conjunction. The second review passed. No proof, outline or lemma file from another run entered this one.

Flash fixed two distinct labels and two rows in a determinant. The remaining two slots give an alternating form on a quotient of dimension two. This leads to tests by $3 \times 3$ minors. On the generic set each block supplies two independent rows. Vanishing of all the minors forces the corresponding slice of the multiplier array to factor. The worker responsible for the converse combined the six families of slices, including the cases with repeated labels. The sum of squares of the minors gives **one polynomial of total degree at most six**.

The two translations and their reviews took 40 turns and 72,014 output tokens. Planning, repair and proof took another 178 turns and 290,445 output tokens. Two reductions failed Lean checks before the workers began. The proof ledger charged 355,981 tokens including reservations. Comparator accepted all eight targets, and the release audit covered 313 declarations. The root had a source review. The other seven targets are internal to the proof. This is a separate experiment because the reviewed Lean statement differs from the one used in A and C.

Does “the degrees ... do not depend on $n$” require the same actual degree at each size? I gave Flash a stronger statement with one polynomial of total degree exactly six for every $n \ge 5$. I also supplied the seven checked lemmas from the previous run. Flash observed that if the degree is lower, adding the sixth power of a diagonal variable leaves the test unchanged. Every admissible input is zero at that coordinate. Comparator accepted the eight targets. This took four review turns and 26 turns of planning and proof.

### When to keep a draft

A fresh run from the same LaTeX chose a uniform degree bound and allowed the number of output coordinates to vary. The strategist chose a flattening argument. After 198 turns a prover returned a draft with two local Lean errors and the last part of the argument still to write. A counterexample search was inconclusive. I compared two continuations from that point.

| Remaining work | Additional Flash turns | Additional output tokens | Final audit |
| --- | ---: | ---: | --- |
| Let the swarm replan | 232 | 495,746 | 281 declarations, 7 targets |
| Continue the saved file | 28 | 49,654 | 252 declarations, 5 targets |

Both passed comparator. In the first run Flash kept three proofs and separated the generic polynomial from the argument for a single mode. Starting at the LaTeX, it took 11 turns for translation and review and another 536 turns for planning and proof. In the second run I selected the checkpoint, disabled replanning and set a 30-turn limit. The prover fixed both errors and used row permutations for the remaining modes. This was a comparison of two continuations with different limits. A local compiler error can be a poor reason to start a new mathematical argument.

### The tree counterexample

We also tried restarting from a stalled Flash plan for the tree. The plan required every nonzero lattice vector to have norm at least the minimum weight. After a prover handed back that step, a different Flash worker found and proved a counterexample in 69 turns. Take a star with centre weight 2 and leaf weights 2, 2, 2 and 3. The vector `(2, 1, 1, 1, 1)` has squared norm 1. The comparator accepted the negation of the proposed lemma. The next strategist received the proof, kept the bilinearity result and switched to comparing two summands of the exceptional vertex. That still left a gap in the integer minimization argument. We count the restart separately from A. A refuted premise earns no credit for solving the question.

In another fresh run, I set `outline_review_turns` to 20. The strategist made the same false minimum-weight claim. In six turns the reviewer found the same five-vertex star before any proof worker started. The Lean planner discarded that claim and kept the weight-one case. Almost the entire remaining argument still went to a single worker. This check can detect a gap without finding a good decomposition.

In a fresh test with `"peer_questions": {"max_calls": 3, "max_turns": 16}`, Flash used `ask_peer` on its first turn. It asked whether any basis vector had to be shortest. The peer found the star above in one turn from 617 input tokens and used 10,764 output tokens. Flash included the example in its next question and asked how irreducibility might survive the failure of minimality. That exchange happened before the first Lean plan. Only the earlier, separately checked refutation establishes that the proposed lemma was false.

### A tree proof from LaTeX

In a separate run Flash translated the tree question and chose its own lemmas. The first two plans stalled on an estimate for a branch. I resumed with a newer harness, enabled peer questions and lemma review, and kept the original allowance. The planner carried forward the proofs of positive weights and the weight-one case. I supplied no mathematical hints or proof files.

The strategist asked a peer about the inverse matrix $B$ of a rooted branch. The peer suggested proving

$$
z^T B z \ge |e_u^T B z|
$$

for every integer vector $z$, where $u$ is the branch root. Flash computed both sides recursively in Lean and proved the bound by induction. When all weights exceed one, let $r$ be the unique vertex of weight below its degree. The bound helped prove that only $e_r$ and $-e_r$ minimize the form on $e_r + 2L(T)$. Equality matters because a decomposition with pairing zero still counts.

Translation and review took 14 Flash turns and 11,214 output tokens. Planning and proof across all three splits took 425 turns and 1,112,975 output tokens. Comparator accepted the eleven targets and the release audit covered 182 declarations. The restart and the new translation make this a separate result from A.

### A fresh tree plan on self-hosted Flash

I used [one Chat deployment](#let-one-deployment-do-the-planning-and-proving) of DeepSeek V4.1 Flash throughout. The first translation read “a single vertex” as “at least one”. A separate Flash reviewer caught the difference and the translator revised the hypothesis to require exactly one. The two drafts and their reviews took 25 turns and 41,794 output tokens.

I started a fresh planning run at `9f98a07` with that lock, the original question and a Mathlib index. I withheld previous proof plans, proofs and hints. The strategist proposed a branch estimate but left a gap in the rounding argument. The lemma reviewer added a shortest-vector claim for the inverse form. A worker independently derived the stronger bound above and proved the claim in 129 turns. The final worker reached 200 turns with six Lean errors and an open theorem. Its successor received the same 2,566 lines and finished in 30 turns.

Comparator accepted all six lemmas and the original theorem. The release audit replayed 260 declarations. Planning through verification took 8,604 seconds, 449 turns, 63,373,203 input tokens and 620,236 output tokens. These counts exclude earlier planning attempts on the same translation.

I used equality of the two forms on every pair of vectors to transport the proof to [the existing challenge](b2-06/Challenge.lean). Comparator accepted that proof too. Both statements use the same reading of “a single vertex”, so interpreting the source still needs judgment.

### When a new split helps

Flash also solved the same reviewed statement by revising an earlier plan. I restarted planning with longer replies and resumed after fixing the controller. Flash supplied the mathematics.

Let $p$ be the unique vertex of weight below its degree. When every weight is at least two, the plan requires $x \cdot e_p < x \cdot x$ for every $x$ other than zero and $e_p$. A worker spent 140,688 output tokens on this step and asked for a new plan. A counterexample search was inconclusive.

Flash kept three verified lemmas and added five prerequisites. The key one says that $2x-e_p$ has greater squared length than $e_p$ for those same $x$. With that result and the quadratic expansion, the next worker proved the strict inequality in eight lines on its first edit. Comparator accepted all ten targets. The assembly proof was unchanged. The release audit covered 178 declarations.

The last worker used 1,659 output tokens. The revision as a whole took 728,218, including planning, peer questions and proofs. Across all restarts this path used 1,575,536 reported output tokens, plus 294,912 reserved for interrupted requests. These counts exclude the shared translation and review. The two plans had different allowances and controller versions.

### What a second reader can catch

I supplied a different argument for the tree and four previously proved Flash lemmas. In one split Lean accepted the reduction from seven premises. Four were false. One case allowed a zero summand, two graph lemmas allowed extra edges, and a sum estimate treated an integer recurrence as an arbitrary rational sequence. For example, a triangle can have a spanning tree whose parent map misses an edge. The energy of the missing edge disappears from the sum. Flash workers proved all four negations and the comparator accepted them.

In a separate test I gave a fresh Flash session the proposed files without those counterexamples. It identified all four omissions. A second planner also fixed them without seeing the reader's notes. It missed two uses in the final proof. A Beam worker repaired those calls in eleven turns. This motivated [optional lemma review](../../docs/swarm.md#ask-for-a-proof-plan). The review can still miss a problem. Only a checked proof closes a premise.

In the tensor run with eight intermediate results, a slice identity had the same corner twice. The resulting lemma was provable but too restrictive to apply. The final worker proved the right identity privately and supplied a new argument. An independent reader later spotted the repeated corner. Counting completed workers alone would miss the duplicated effort.

### A smaller test of mathematical search

A smaller test isolates [one of the tree lemmas](b2-06/lemmas/Potential.lean). With a hint about Cramer's rule, Flash proved it in 18 turns and 10,453 output tokens. Given just the statement, one Flash strategy produced six lemmas and a detour through the rationals. That run took 93 turns and 64,298 output tokens. In a later run with Lean experiments, Flash checked that the determinant criterion works over an integral domain. It stayed over the integers and supplied a direct proof in 15 turns and 15,010 output tokens. All three proofs passed replay. There were changes to the harness between runs. These observations explain a proof choice and give no estimate of the average benefit of the tool.
