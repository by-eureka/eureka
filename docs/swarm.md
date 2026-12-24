# Coordinate a repository proof run

Use the [PETSc example](../README.md#run-a-repository-swarm) to run a group of Lean workers on one host. The coordinator schedules independent tasks up to `--jobs`. Each task has one lead and its own workspace. Each worker uses the CPU, memory and model-turn limits shown by `harness swarm --help`. Source code and peer notes sent to a model go to the configured provider. Docker workers use the dev image with networking disabled.

## Start from LaTeX

Prepare the [dev runtime](../harness/deploy/README.md#setup) and export `DEEPSEEK_API_KEY` or [configure another provider](runs.md#use-another-provider). Use one UTF-8 question per `.tex` file. The controller reads text directly. It takes only the immediate `.tex` files in a directory, rejects symlinks and pins the bytes in a private Git snapshot. Keep solutions outside the input directory.

When the question refers to a named object without defining it, you can pass `--references runs/notes`. For `orbit.tex` put the definition and a citation in `runs/notes/orbit.md`. The note is optional for each question. At least one filename must match. Only matching regular UTF-8 notes enter the snapshot under `references/`. Keep answers and private data out of these files.

The translator and root prover can read the note in `observations.txt`. The planner, comparison reviewer and article writer also get it. Both independent readers work without it. Repeat the same `--references` option on resume. A change to a matched note needs a fresh run and review. Plans using `--repo` can cite files in the pinned revision through the task's `observations` field.

For a raw question with local definitions or constructors, budget one additional reader session per new statement. This reader compares the question with the compact Lean declarations and imported predicates, independently of both paraphrases. Can a familiar example satisfy every field? Which operations contribute to a claimed cost?

With references, the same session checks them against the constructors if present. Otherwise it compares the notes to the independent reading of the theorem. The reader can return an empty list. Inspect `review/definitions.json` for objections. The reviewer checks these against the original expressions and question before deciding.

A reference can be wrong and the reader can miss a distinction. In one interpolation problem a reversed inequality changed the rank of the first coordinate of `(0, 2)` from one to zero. A proof of the resulting theorem would still use the wrong nodes.

New translations use Mathlib by default. For a question that needs only Lean Core and Std, pass `--library core` with `--input`. You can then point `--packages` at an empty directory. To add TauCeti, [prepare a separate snapshot](#add-tauceti-and-local-search). A supplied plan chooses its own library.

~~~bash
scripts/build.sh --detector
source scripts/env.sh
batch=(--input runs/questions --run runs/trial --packages "$PACKAGES" --image "$BEAM_IMAGE"
       --model deepseek-flash --jobs 3 --effort low --logprobs=false)
"$HARNESS" swarm latex "${batch[@]}" --review-only
jq . runs/trial/results.json
jq -r '.source_reading.statement, .card.readback, .rationale' \
  runs/trial/p001/translation-1/review/decision.json
~~~

For Amazon Bedrock, set `AWS_REGION`, `MODEL` and `API_KEY_FILE` on the controller. After the same build and `source scripts/env.sh`, use this batch in place of the one above.

~~~bash
batch=(--input runs/questions --run runs/bedrock --packages "$PACKAGES" --image "$BEAM_IMAGE"
       --wire-api converse --base-url "https://bedrock-runtime.${AWS_REGION}.amazonaws.com"
       --model "$MODEL" --api-key-file "$API_KEY_FILE" --logprobs=false
       --jobs 1 --max-output-tokens 8192)
"$HARNESS" swarm latex "${batch[@]}" --review-only
~~~

This command spends model tokens on translation and review. Inspect `runs/bedrock/results.json` before continuing. For a Chat Completions model, use `--wire-api chat` and its [Chat base URL](runs.md#use-another-provider). All worker model overrides share that API and endpoint. The controller contacts Bedrock while the Lean sandboxes stay offline. Both routes use the same statement lock and comparator audit.

Each question goes through `autoformalize`. The detector elaborates the proposed theorem and follows the definitions it uses. One reader gets these expressions without the source, comments or draft report. A second gets only the numbered source. A third sees both originals and both readings and cites source lines and Lean declarations. They use separate sessions without a Lean workspace, peer inbox or shell. The readers can share the same model and make the same mistake.

Read the whole decision alongside the original question. `review/packet/compact.json` shows the same declarations with lambda parameter types and fewer implicit arguments. Use `review/packet/blind.json` to check the full expressions, including typeclass instances. The detector fingerprints the full packet. In one hook coefficient problem, a reader copied a condition from one permutation sum into another and the reviewer accepted the translation. Expressing the input as a polynomial identity and proving the coefficient formula in Lean made the two index conventions explicit.

When `blind.json` exceeds 64 KiB, the Lean reader and comparison reviewer start with all the compact declarations. They can inspect any exact kernel expression with `read_expression` by declaration and field. The tool returns up to 8 KiB at a time. `next_byte` gives the next offset and `find` locates a literal string. Check the reader traces to see which terms they inspected. The source reader never has this tool. An incomplete report cannot approve a statement.

Types and definitions with more than 65,536 nodes when expanded use a numbered expression graph. The first line after the heading gives the root. For an application such as `["app",[42,17]]`, look up `#42 ` for the function and `#17 ` for the argument. Shared subterms appear once. This representation changes the fingerprint of a large statement previously printed as a tree. Use the original detector to replay old evidence or obtain a fresh review in a separate run.

For an imported relation, check the argument order in `review/packet/predicates.json`. The detector prints the bodies of directly used library definitions returning `Prop`, one level deep. For example, `IsExposed ℝ A B` makes `B` the face of `A`. A translator once reversed the two arguments and the first review passed. The definitions then forced every vertex to have zero incident faces. The source reader never sees these Lean expressions.

The batch reserves one slot per active question. By default it starts up to `--jobs` questions. With `--jobs 8 --active-questions 5`, up to five questions start at once and three slots remain available for parallel readers or independent proof tasks. Spare capacity grows as the queue drains. Each reader saves its own result. If one fails, a retry can reuse the other reading after checking its fingerprint. The reviewer waits for both.

On restart, the batch rechecks saved statement packets one at a time, or one for every eight `--jobs`. Each check loads a fresh Lean environment. Readers and provers can start as soon as their own statement passes. New translations and first checks can still run in parallel. Separate batch processes have independent queues, so leave memory for each one.

Check the quantifier order, the exact hypotheses, and both directions of any equivalence. Look for a concrete object that one reading allows and the other forbids. After a `gap`, a new translation starts with an editable copy of the rejected Lean file, the review and any `flag_finding` observations from that translator. Check the examples independently. These notes can be wrong too. The detector elaborates each proposal again. If the question and full statement packet match a previous rejection in this run, the controller keeps the rejection without calling the readers again. Changing a comment or the translator's report cannot earn another verdict. Changing a definition used by the theorem can.

An `inconclusive` review gives a translator one chance to cover both readings if a translation attempt remains. For example, a single construction may work whether or not a dimension can vary. The translator and comparison reviewer see the earlier objection. The two independent readers still get only their own side. If that draft still receives an adverse review, translation stops even on restart. A supplied plan never changes. Review-only mode succeeds if all the questions have decisions, including adverse ones. Use the paths in `results.json` to see the selected translations.

A draft can compile in the worker's project and still fail the independent check, for example if the theorem ends up named `Swarm.Swarm.proposal` or the question is written as a `def` instead of a theorem. The next translator gets that draft with the checker's output, within the same `--attempts`. A failed setup, such as a missing image, still ends the question with `error`.

When `translator_findings` appears in `results.json`, read it alongside the decision. The readers never receive these notes. The proof planner gets them as unverified observations and the root prover can inspect `concern.json`. In one run a translator proposed a binomial formula for a counting problem and gave a small counterexample to its own answer. The source review accepted the scope of the question. Only a proof would establish the proposed formula.

For an algorithm, follow one step through its helper definitions. Check what quantity the theorem bounds and where the computation incurs that cost. In a test about computing `2n` by repeated addition, a reviewer accepted a step that copied the loop index into a counter. It also rejected a valid helper that updated `(value, count)` to `(value + 2, count + 1)`. Doubling the work inside a step would leave the copied index unchanged. This kind of check needs the definitions in `review/packet/blind.json`, even when the final formula looks right. Lean checks that formula under the stated cost model.

To prove the questions judged faithful, repeat the command without `--review-only`. Add `--decompose 4` to [let Flash propose lemmas](#ask-for-a-proof-plan) before proof search.

~~~bash
"$HARNESS" swarm latex "${batch[@]}"
jq -r 'to_entries[] | [.key, .value.status, (.value.project // .value.detail // "")] | @tsv' \
  runs/trial/results.json
~~~

| Status | What to inspect |
| --- | --- |
| `untranslated` | The draft report and the last saved Lean file. `review/refusal.txt` holds the checker's output if it refused the draft |
| `reviewed` | The verdict and findings in the decision. No proof is certified |
| `refuted` | The checked negation of the translator's proposed answer. The question is still open in this run |
| `unproved` | The proof report, failed attempts and blocked dependencies |
| `proof_limit` | The per-question allowance in `proof-budget.json` |
| `verified` | The decision, independent audit, complete Lake project and root candidate digest |
| `error` | The recorded error and the diagnostic output of the command |

If the model server goes away, each request waits up to 20 minutes for it to answer again, then retries as usual. A local server that restarts by itself does not end the questions in progress.

Full mode exits unsuccessfully if any question is unfinished. Keep the whole run private. A retry rebuilds `results.json` as each question finishes. It reuses matching decisions and checked work, then replays the final audit. Previous exports stay in their release directories. `--attempts` limits rounds per phase per invocation. Reading a locked translation costs no attempt, so a restart after a gap can generate a new proposal. `--seconds` sets the budget from the first start in this directory, including time between invocations. Cancellation stops dispatch and lets active work drain. Use a new run if you change the source, statement or plan.

A question that runs out of attempts waits until the slowest one has finished, and the GPUs may have little to do in the meantime. Add `--rounds 100` to start its next round at once, as if you had repeated the command for that question. It continues until the question is verified, its `--proof-tokens` are spent or `--seconds` run out. Three rounds in a row of less than ten minutes also end it, because they usually have a cause that another round will not fix.

One swarm rarely keeps more than one or two requests per question going, whatever you set `--jobs` to. Add `--seeds 4` to give each question four independent tries, each with its own translation, plan and proofs. The first verified answer ends the others. Separate tries solve different questions. Four of our runs, three at low and one at maximum effort, proved 2, 3, 1 and 4 of the same 22 questions, five in total. Each try has its own `--proof-tokens`, and its files go to `p001`, `p001s2` and so on.

### Check the answer against the question

A proof can reveal a translation error. For example, suppose the proof of a universal statement works because its hypotheses contradict each other. Does the source describe an empty class, or did a translated definition rule out the intended examples?

~~~bash
"$HARNESS" swarm latex "${batch[@]}" --review-proof --decompose 8 --attempts 3
~~~

With `--review-proof`, one more reader looks at each approved statement before anyone proves it, and asks whether a proof of it would answer the question. It is told to look for three mistakes: a requested value that is left to be evaluated, a definition weaker than the ones in `--references`, and a claim that holds for an empty reason. In our tests it reliably caught only the first, so expect it to miss the others. If it reports a gap, a second reader gets the same packet, and only two gaps send the statement back. Without them the log notes the doubt and the proof goes ahead, because the finished proof gets its own review. A fresh reader also checks a source discrepancy quoted by the strategist before anyone critiques the outline or plans the Lean reduction. A prover working directly on the question can also flag an issue and request a new plan. Before replanning, a reader gets the flagged observations alongside the source and statement. The same check applies to a specific counterexample after an inconclusive attempt to verify it. Observations about a helper go to the planner. The reader judges whether proving the target would answer the question. Only a checked negation establishes a refutation.

After the release audit another session gets the original question, the declarations and the exact audited proof modules. It checks which hypotheses the proof used and whether it answers every part. A successful entry in `results.json` links both the original `decision` and the later `proof_review`. Inspect the evidence in `review/reconsider/` alongside each judgment. The model can still misread the question.

An adverse decision blocks release and article writing. The original decision and any audit stay on disk. Look for `review/objection.json`. A raw question can go back to translation under the usual retry rules. On resume the same rejection applies to the same source and elaborated statement. Keep `--review-proof` on subsequent proof runs in this directory. These extra reviews use model calls outside the proof allowance.

### Produce anonymous articles

Add `--writeups DIR` to a full run or resume a completed run with a fresh output directory. This step is optional. It needs Linux with user namespaces enabled, `prlimit`, `bwrap`, `pdfinfo` and Tectonic on the host. I tested Tectonic 0.17.0 with bubblewrap 0.9.0 and Poppler 24.02.0. Populate a private cache once using the trusted sample. Keep this cache separate from other runs.

~~~bash
export XDG_CACHE_HOME="$PWD/runs/tex-cache"
mkdir -p "$XDG_CACHE_HOME"
tectonic --untrusted -o "$XDG_CACHE_HOME" examples/firstproof/warmup.tex
"$HARNESS" swarm latex "${batch[@]}" --writeups runs/edition-1
jq . runs/edition-1/manifest.json
~~~

Open `tex/` for the documents and `pdf/` for the renderings. Raw inputs keep their names. A supplied plan produces `<task>.tex`. Each manifest entry records the page count and both file hashes. An article that passes review gets the status `draft` and the hash of its Lean audit. Nothing is submitted.

After a fresh audit the author sees the question and every local proof module, checked against the receipt. A referee reads the original question and the article alone. In a trial a referee who saw the Lean proof passed an incorrect expansion in the article. Once the proof in the article passes, a second reader checks whether the title, headings and summaries claim more than the argument establishes. This costs one more model call per approved draft in the usual case. In one trial a heading turned an existence claim into a universal one.

The readers see the same text independently. Anyone can abstain. Only a request for revision needs a specific objection. A TeX error in the text or an objection goes back to the author with the draft. The author also gets earlier objections. A fresh referee can miss an issue that survived a partial edit.

The author can patch the previous body in memory or supply a complete replacement. Only the article text is editable. The controller saves the full revision, compiles it and sends the entire article through both checks again. Restarting with the same proof, question and article reuses each completed review. A draft in the results links to both reports in `review` and `claims_review`.

The compiler runs offline with a read-only cache, a temporary filesystem and resource limits. The harness checks for missing references, author metadata and a length of 1 to 20 pages. If a font is missing, inspect the private compiler log, add a sample to a trusted warmup document and rerun with the populated cache. The harness will retry the same draft. Keep model output out of the online warmup. Treat the generated files as untrusted. Check the mathematics, attribution, citations and anonymity before sharing them. The Lean kernel checks none of the exposition.

`results.json` keeps the proof's `verified` status even if `writeup.status` is `abstained`. Inspect the detail there and the private `writeup/` directory for the drafts, compiler logs and referee reports. The edition includes a one-page abstention for every unfinished question, including those never started when the batch runs out of time. Any abstention gives the command a nonzero exit status. To allow more revisions increase `--attempts` and use a new output directory. This budget counts earlier rounds with the article referees. TeX errors do not use it up. They have their own limit of ten repairs. Leave time for the last audit and compilation to finish.

### Add TauCeti and local search

Start with the prepared dev Mathlib packages and a fresh destination. This downloads the pinned [TauCeti release](https://github.com/TauCetiProject/TauCeti/tree/040e460d13a512f97280ca701265d75f71114490), restores its compiled modules and builds a local search index. Allow about 25 GiB of free space during setup. The finished snapshot used 16 GiB on Linux. The script needs Git, jq and the matching Lean toolchain.

~~~bash
scripts/build.sh --detector
source scripts/env.sh
snapshot="$PWD/runs/dependencies/tauceti-dev"
scripts/setup-tauceti.sh "$snapshot"
~~~

Use `--library tauceti --packages "$snapshot/packages"` for a new LaTeX batch. In the [strategist settings](#choose-a-mathematical-strategist) set `library_index` to the path of `$snapshot/library.db`. Use the expanded absolute path or a path relative to the settings file. The index covers both libraries. Workers can import individual modules such as `TauCeti.Algebra.AddCircle`. The upstream root module exports nothing. Keep the original snapshot and binaries for existing runs.

Use the original Mathlib package directory when resuming a Mathlib plan. The two manifests pin the same Mathlib commit but spell its Git URL differently. Lake tries to update the remote on a mismatch, which fails on a read-only mount. The controller checks both the revision and the remote before launching workers.

### Choose a mathematical strategist

To have a separate session work out the argument, add `--math-planner FILE` to the proof command. The [First Proof comparison](../examples/firstproof/strategy.md) includes a tested Flash configuration and two questions. Without this option the workers can still plan in Lean with `--decompose`.

The strategist gets the question, locked files and any previous proof evidence. It can suggest an approach, return an empty outline to leave a viable plan in place, or supply a proof when `--decompose` is enabled. A prose answer can only advise. A proposed split goes through the same [Lean check](#ask-for-a-proof-plan) as a worker proposal. When a premise is refuted the planner sees the old argument and the counterexample. The workers stop receiving that outline as advice.

Look in `mathematics/` under the translation or its revision. Read `packet.json` and `settings.json` to see the inputs, `trace.jsonl` for research calls and `jq '.note | fromjson' result.json` for the report. Check any `strategy_findings` in the question's result. The strategist can quote a conflict between the question and the Lean file. This keeps the concern separate from both the original decision and proof acceptance.

Set `provider`, `model`, `effort`, `max_turns` and `max_output_tokens` in the JSON file. The output limit applies per turn. All other fields are optional.

* `"provider": "worker"` uses the worker endpoint, credentials and proof allowance. The strategist can still use a different model. `--proof-model` selects the Lean planner and proof workers independently.
* `"provider": "openai"` uses the OpenAI Responses endpoint and `OPENAI_API_KEY` with its own limits. Worker headers and endpoints stay with the workers. Supply an exact model ID available to your account. Source material, proof drafts and research results in this session go to that provider. Leave keys out of the file.
* `max_sessions` defaults to one per reviewed question. Each revision can use at most one session. The controller reserves it before making a request. A crash or an exhausted turn limit still consumes that slot. Resuming reuses any saved advice. Set `questions` to a list of source paths such as `["b2-06.tex"]` to restrict consultations.
* `library_index` names a trusted `swarm index` database relative to the settings file. Translators and provers share the read-only index with the strategist, mathematical peers, outline reviewer and Lean planners. A signature excerpt may omit assumptions from the enclosing section.
* `lean_experiments` sets a single allowance of disposable Lean files for each fresh strategy session. Peers, outline review, Lean planning, corrections and split review share the remaining checks in that session. Resuming a saved consultation gives the planner no further experiments. Each file runs offline in a new workspace with the question's library and a four-minute command limit. The dev image uses `stdbuf` to preserve earlier compiler messages when a later calculation runs out of time or memory. Exit 137 can leave partial output. No files become proof inputs.
* Add `"peer_questions": {"max_calls": 3, "max_turns": 16}` to let the strategist ask up to three questions per session. Each `ask_peer` call sends a question and the locked Lean files to a fresh `--model` worker for up to 16 turns. The strategist can set `include_goal` to false to send just the question. A peer never receives the strategist's conversation history. Peers share the remaining Lean experiments and proof token budget. They cannot ask more workers, use web search or edit a project. A reply is unverified and can be empty. Inspect `mathematics/peers/1/packet.json` and `result.json` for the first exchange.
* Add `"outline_review_turns": 20` to ask a fresh worker to test each nonempty outline without a Lean proposal. It gets the question, locked files, outline and remaining Lean experiments. It uses `--model` and the worker proof allowance, with no web search. An observation in `mathematics/critique/result.json` accompanies the outline as unverified advice. An empty note leaves the outline alone. If the reviewer runs out of turns, the planner can still see its last completed Lean experiment and diagnostics from `critique/trace.jsonl`. Check the code and output together. The experiment may contain errors.
* For OpenAI only, `"web_search": {"allowed_domains": ["leanprover-community.github.io"], "max_calls": 2}` permits hosted search with a per-session cap. Use bare domains. Omitting the list permits unrestricted domains. Omit the entire field to keep hosted search off. Check `web_search` and `citations` events in the trace. Hosted calls can incur additional charges.
* To use [standalone DeepSeek Search and Fetch](https://api-docs.deepseek.com/guides/search/) with a self-hosted model, choose `"provider": "worker"`, set `"deepseek_papers": {"before_year": 2026, "max_calls": 6}` and omit `web_search`. Set `DEEPSEEK_SEARCH_KEY_FILE` to a private file on the controller. Keep the model's own key in a separate file passed to `--api-key-file`. Both tools share the per-session allowance. Failed or interrupted requests consume a slot. Count their charges separately from model tokens.

Only the strategist gets the paper tools. The controller sends a short search query or a first-version arXiv URL to DeepSeek. It filters titles by the submission month encoded in modern arXiv IDs and requests HTML or the abstract on fetch. The example cutoff excludes submissions from 2026 onward. This limits exposure to prior solutions without ruling out all leakage. Treat the returned text as untrusted. Check `search_papers` and `fetch_paper` events in `mathematics/trace.jsonl`. Omit both search settings to keep external research off.

Use `--proof-tokens N` to share a worker output allowance across proof planning, provers, helpers, counterexample searches, repairs and compaction for one question. This includes strategy with the worker provider, replies to the strategist and reviews of mathematical outlines. Translation, review, article writing and a separately configured OpenAI strategist have their own costs. The ledger records both reported tokens and charges. A request reserves its maximum before dispatch and returns the unused part once usage arrives. An interrupted stream can leave the whole reservation charged. Omit the flag to keep a previous limit on resume, or pass a larger total to continue. Usage carries over.

Use the final model endpoint in `--base-url`. The client stops on HTTP redirects. A failure to establish a connection releases the reservation and appears as a connection failure in `request_retry`. A connection lost after dispatch keeps the reservation, even if the client never received response headers.

When a proof limit applies, each planning pass and counterexample search leaves a third of the remaining balance available for proof work. This limits what the exploratory session can spend. Concurrent workers can use that balance immediately. If an optional revision runs out of tokens, the last viable checked split remains available.

### Ask for a proof plan

Use this for the first proof attempt or on a [stalled proof](#when-a-worker-runs-out-of-turns). The number limits how many new lemmas the planner may propose in one split. Reusing a checked lemma takes no new slot.

~~~bash
"$HARNESS" swarm latex "${batch[@]}" --decompose 4
~~~

The planner sees the original question, the locked Lean files, the project profile and the root assignment. In a supplied plan, put a mathematical outline in `profile.context` to share it with both the planner and the workers. The root task's `goal` and `statement` reach the planner and the root prover. A lemma worker gets its own assignment and the planner's hint, if any.

The planner can leave the question intact, try a direct proof or propose a list of lemmas and a proof of the question from them. A direct proof goes straight to the comparator. On rejection a prover can repair the saved file with Lean feedback.

For a split, the detector first elaborates the locked statement with the new imports. It checks the existing review against the result because an imported definition or instance can change what a statement means. It then checks the proposed proof, allowing only the named prerequisites to remain open. If the premises fail or change the reviewed statement, the planner gets the diagnostics. If only the proof fails, the next planning attempt goes to a single worker in a private Beam workspace. It starts from the failed proof with the same open premises. The detector checks the entire reduction again before any premise can start. Proposals and repairs share the `--attempts` limit. After spending that budget the swarm tries the original question directly. A detector failure stops that question.

Contracted task IDs become Lean module names. If the planner chooses a reserved name such as `aux`, it can correct the ID and imports before the build. Within one planning round, resubmitting the same rejected Lean files returns the earlier diagnostics immediately. Changing only a worker hint cannot fix an elaboration error. The planner can try a different edit in the same conversation, subject to the turn and token limits.

Sometimes a plan gives one worker the whole question under a new name. If Lean sees a bare reference to a single open lemma in the initial proof, the planner gets one chance to reconsider when the attempt and lemma limits allow it. It can keep that plan. The receipt names the lemma in `open_alias`.

When a new proof leaves part of a split unused, Eureka tries the smaller split before dispatch. It keeps the modules referenced by the root file's compiled types and proofs, including shared definitions, and all their declared prerequisites. Only generated tasks can be dropped. The detector checks the same statement and proof again with the shorter import list. If Lean still needs an import, for example for notation, the original checked split stands. This check costs no model calls. It leaves saved plans intact.

For a difficult split, add `--review-lemmas` to ask a fresh Lean planner to check the open statements before dispatch.

~~~bash
"$HARNESS" swarm latex "${batch[@]}" --decompose 16 --review-lemmas --attempts 5
~~~

The reviewer gets the source, locked files, outline if any, checked reduction and list of open lemmas. It uses `--proof-model` or the usual `--model`. It can correct hypotheses and their uses, add prerequisites within the lemma limit, or keep the split with `{"amend":[]}`. The controller skips review when no open lemma or planning attempt remains. It offers one review per split. A proposed change spends a planning attempt and must pass the full Lean check. If the corrections fail that check, workers get the original checked split. Review and repairs share the worker token allowance.

Look in the translation directory, or the run directory for a supplied plan.

* `planner-*/` holds the proposals, model usage and any Lean errors. Compare `candidate.lean` with `repaired.lean` when the worker made an edit. `attempt/` contains the repair session.
* `planner-*/inspection/packet.json` names the open lemmas. Its `ready` map shows which other open tasks depend on each ready lemma, including through an intermediate proof awaiting replay. A reviewer can change a worker's hint or move shared definitions to a short proved prerequisite. Compare `inspection/result.json` with `decomposition/sketch.json` to see which changes passed.
* `repair.json` records the split under revision and the feedback on it. The planner can correct a few imports or lines with `amend`, or replace the plan. If the same obligations return after a handoff or interruption, it gets that feedback alongside the latest draft. A new proof, refutation or change in the lemma limit calls for a fresh plan. Every correction still needs the full check.
* `decomposition/plan.json` and `decomposition/conditional/conditional.json` appear for a checked split. The conditional receipt lists the open premises. `replay_imports` identifies complete proofs to replay once their own dependencies close. The conditional check alone certifies no answer.
* `proof/tasks/` tracks the actual proofs. Each lemma has a private workspace. The parent proof goes back through the comparator with the verified imports. A separate release audit checks the entire result. That audit refuses `partial` and `unsafe` declarations, even unused ones, so a lemma that has one goes back to its prover.

A restart reuses the selected plan. To replace it by hand, supply the revised plan in a fresh run. The same `--jobs` budget covers readers and proof leads across all questions. Planning costs an additional model session and checking the reduction takes two builds.

You can also supply a partial argument. Put the lemmas you want to keep in a new plan and leave the root open. Run `--review-only`, then [carry matching proofs](#check-a-statement-against-its-source) with `swarm revise` or [check saved files](#check-a-saved-file-in-a-paused-run) with `--verify-only`. Use the new run's `locked/plan.json` as the destination plan. Even a change in JSON key order can give your input file a different digest. Once all the imports are verified, resume with `--decompose N` before the first root attempt. The planner can add intermediate steps to finish the argument. Look in `revision-1/` for its choice and the list of proofs that carried over.

### When a proposed answer is false

For a direct proof from raw LaTeX, a failed prover can flag a counterexample to the translator's conjecture. The next proof attempt uses `disprove`. If the comparator accepts the full negation, `refuted.json` pins the proof run and digest. A translator's own concern alone cannot trigger this switch.

The next translation attempt receives the old draft and a separate `counterexample.txt`. It must still answer the original question. For instance, refuting one formula for a sequence leaves the task of finding the right formula. The replacement gets a fresh lock and independent review. Restarting follows the checked refutation even in review-only mode. An operator-supplied answer stays fixed.

### When a proposed lemma is false

Lean can check a reduction even if one of its premises is false. In the weighted tree example a planner tried to prove that **every** vertex of weight at least its degree was irreducible. The question needs **one** irreducible vertex. On a single edge with weights 1 and 2 the second vertex splits as `(-e₁) + (e₁ + e₂)`. The summands are nonzero and orthogonal.

If the prover has a counterexample to its exact Lean target, it can save its work and set `counterexample` to true in `flag_finding`. The attempt ends with `abstained` once the finding is recorded. The task stays unfinished. The next round spends that task's attempt on `disprove`. An isolated worker reads the proposed counterexample and the prior draft. Lean derives the full negation from the type of the proposed theorem, including its implicit binders. The worker can report that the objection was mistaken. Only a proof of the negation accepted by the comparator can mark the lemma as refuted.

Look for `"counterexample": true` in `attempts/*/findings.json`. Other notes stay available for review and do not trigger a refutation attempt. This includes older records without the field. For example, Flash found a weighted star with a reducible center and an irreducible leaf. That example refutes a proposed lemma about the center. The leaf witnesses the existence claim in the question. A prover working on the existence claim can save the same observation without asking to disprove it.

* A `refuted` receipt records the negative proof. Its dependents stay blocked. Inspect `proof/tasks/<id>.json` and the referenced candidate under `proof/`.
* If the last round refutes a lemma, the question stays `unproved` and `results.json` names the `refuted_lemma`. The evidence stays in that run.
* If the worker reports observations without a proof, the task receipt records `inconclusive`. Its `challenge_note` reaches the next prover in `challenge.txt` and the planner in `previous_split.unverified_challenges`. Neither can import the attempted negation. The next prover resumes from the last positive draft. In a split only the planner's lemmas are eligible for this retry.

With `--decompose`, the next round or restart gives the planner the reviewed question again, the previous conditional proof, the lemma files and statuses, and the checked proof of each negation. A stalled worker's `flag_finding` notes travel in `previous_split.unverified_observations` alongside its proof handoff. Only a checked negation can retire a lemma as false. The planner can name verified lemmas from that split in `reuse`. The controller restores their exact declarations and prerequisites and checks the new reduction against the original review.

A direct attempt between two splits can hide why the first one failed. The planner also gets up to 64 KiB of earlier refuted or stalled claims from the same translation. Checked negations come first. For stalled claims the planner sees the theorem and any handoff and counterexample search notes. Only the immediate successor gets the draft proof. A statement and its evidence travel together or stay on disk. These older IDs are local to their own split. They give the planner context only.

Each replacement goes in `revision-1/`, `revision-2/` and so on. Inspect `proof/impact.json` there to see which proofs carried over under the usual `swarm revise` rules. If you restart without `--decompose` after a refutation, the controller follows any saved revision and tries the original plan in `fallback/` when no replacement exists. It resumes a started fallback even if you later set `--decompose`.

### Check a saved file in a paused run

If a standalone `autoprove` or `disprove` attempt solved a task, check its Lean file against the plan that actually needs it. For a generated split in the first translation, use the following command. Set `task` to the ID in `decomposition/plan.json`.

~~~bash
dir=runs/trial/p001/translation-1
task=lemma
"$HARNESS" swarm --repo runs/trial/source --plan "$dir/decomposition/plan.json" \
  --run "$dir/proof" --packages "$PACKAGES" --image "$BEAM_IMAGE" \
  --task "$task" --verify-only runs/candidate.lean
~~~

Use the active `revision-N` directory for a replacement split. For a plain repository swarm pass its original `--repo`, `--plan` and `--run`. Add `--refute` for the file from `disprove` on a single-target task.

The coordinator takes the run lock, checks that the task is ready and rebuilds its comparator project from the contract and verified imports. A rejected file leaves the last task receipt and draft in place. Success records one proof or refutation and makes no model calls. A refutation cannot satisfy a dependency. Resume the original command for the remaining work and the release audit.

### When a worker runs out of turns

A swarm proof or refutation lead can spend its final turn on an edit. The controller checks its frozen file even if the lead ran out of turns before calling `submit`. The receipt records why the conversation ended in `termination` and the verifier's verdict in `status`. A helper's draft stays with its lead.

* `turn_limit` means the worker used its `--max-turns` budget.
* `empty_turn_limit` means the model repeatedly reached a response limit without returning a message or tool call. A message or tool call resets the count. Swarm Lean workers stop after four consecutive such replies by default. Use `--max-empty-turns 0` to disable the limit. Standalone attempts default to zero. The readers and proof planner have their own turn budgets.

Inspect the last saved file and the worker's `trace.jsonl` before retrying. A long stretch without a Lean query can be a reason to split the lemma.

Before starting another prover, the controller rechecks the saved file. A passing proof needs no model call. If independent verification rejects it, the next prover can read the diagnostic in `verifier.txt` alongside `Proofs/Challenge.lean`. A file can compile in Beam and still disagree with the contract. For example, adding a helper before a definition can change the auxiliary proof terms that Lean generates for that definition.

For a single-file lead, each successful `write_file` or `apply_patch` also replaces `progress.lean` in the private attempt directory. If the process dies before it saves a candidate or result, the next worker can resume this draft. A frozen candidate takes precedence. Helper edits, multi-file work and shell commands have no such checkpoint. A `checkpoint_error` in the trace means the workspace edit succeeded but its recovery copy failed. Recovery leaves the verifier and the proof ledger in force.

With `--decompose`, a prover working on the root or a planner's lemma can use `request_replan` to ask for a different argument or split. This records `needs_plan`. The planner gets the reason and draft under `previous_split.unverified_handoffs`. Other workers cannot import a draft. If the planner declines to intervene, a prover can continue from that file. A worker that just needs more turns can keep editing. The last saved file survives the turn limit without a report.

A later round can try a different split when each unsuccessful prover handed off a draft, reached a limit without changing its starting file or raised a counterexample that the challenger could neither prove nor dismiss. The planner gets the unchanged tasks in `previous_split.exhausted`, any saved positive drafts in `unverified_drafts` and the disputed observations in `unverified_counterexamples`. It can reuse verified siblings. Exhaustion says nothing about whether a lemma is true.

If the reduction still holds, the planner can amend just the stalled step. For example, it can add two smaller lemmas, import them in that step and leave the proof of the question alone. Eureka checks the full revised plan in Lean and carries proofs only when their contracts and dependencies still match. A checked counterexample calls for a new proposal.

Add `--challenge-stalled` to test a planner's lemma when its first prover asks for a new plan or runs out of turns with the original file. This uses one ordinary proof round, including on restart. It leaves the question and operator-supplied tasks alone. Only a checked negation retires the split as refuted.

If the search is inconclusive, the planner still gets the original handoff. Without a handoff the next prover resumes from the positive draft. An infrastructure failure leaves a failed receipt and supplies no mathematical observation.

A new edit without a handoff keeps the current plan. On retry the controller compares the final candidate with the draft that worker received. An unchanged retry can now prompt a new plan. A pending challenge, an unfinished worker or a failed operator-supplied prerequisite also keeps the plan. If Lean rejects every proposed replacement, the workers retry the stalled plan with its verified siblings intact. To give them another round without asking for a new split, resume without `--decompose`. The command follows revisions already saved on disk.

A long calculation can time out independently of the worker. The default is 180 seconds per command. Workers can set `timeout_seconds` from 1 to 1800 on `lean_check` and the four Beam `lean_run_*` probes. Checking a whole file with `lean_sync`, `lean_save` or `lean_refresh` takes the same setting and defaults to 600 seconds. A `timed_out` reply gives no mathematical verdict. After the batch of commands finishes, the harness resets that worker's Beam session. Handles expire, completed replies and source edits survive, and the same worker can try a smaller example. If the reset fails, the attempt stops.

A saved draft can hold a command that never ends, such as a large `#eval`. The next worker starts from that draft. If Lean cannot check it within 600 seconds, the harness resets Lean, records `initial_sync_timeout` in `trace.jsonl` and tells the worker to repair the file first.

### Inspect a library lookup

In a worker's `trace.jsonl`, a broad `lean_workspace_symbols` query returns names in Beam order. The worker can narrow the query or continue with `offset` set to `next_offset`. A search with `locations: true` includes the source ranges. For example, a worker found `SimpleGraph.card_neighborFinset_eq_degree` and used `read_file` with `path` set to `.lake/packages/mathlib/Mathlib/Combinatorics/SimpleGraph/Finite.lean` and `line` set to 243. Both tools use zero-based lines. Docker workers can read the mounted sources. Use `lean_check` to confirm the type with the imports and instances of the target.

### Supply a proof plan

Start from the chosen translation's `locked/plan.json` and Lean file. Copy them to a separate directory. Preserve the root theorem and definitions. Add [tasks](#start-with-your-repository) with exact Lean statements for the lemmas. Each task needs a contract. Connect all of them to the root through `imports` and `depends_on`. Keep one full `.tex` source and one advertised theorem at the root. Pass `--plan` and `--task` with the original `--input`, or use `--repo runs/trial/source` for its pinned revision. The [First Proof plans](../examples/firstproof/README.md) show both the decomposition and what was supplied to the workers.

The swarm checks the proposed statement before scheduling `autoprove` on the graph. The reviewer judges the root. Each proof still has to pass Lean's bundled comparator against its contract. The [release audit](#audit-a-release) replays the entire import closure and checks the source decision against the resulting root. Keep the exported `project/` together for multi-module proofs. A root file alone depends on its imports.

To supply your own assessment, [prepare a packet](#check-a-statement-against-its-source) using `--image "$BEAM_IMAGE"` in place of `--run` for both `prepare` and `assess`. Use the reader's card and your written rationale. Pass `--decision path/to/decision.json` with the plan in a fresh run. The command checks both fingerprints before using the judgment. `--accept` requires a completed run.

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

Leads receive prerequisite files and notes automatically. `list_peers` lists other unfinished tasks, including those waiting to start. For a question, set `active_only` to find peers currently working. Keep going while waiting for a reply. Use `coordinate` with `discover` to search the full catalog, including completed work. `send_message` queues a note by task ID and checks that the recipient is still unfinished. A lead can send up to 32 per attempt, each up to 2048 UTF-8 bytes.

Between turns the lead gets a count and an inbox offset for new notes. Opening the inbox with `read_messages` returns the text as unverified tool output and records which notes were read. A restarted lead can revisit earlier notes. Helpers work on their own copies and return their work to their lead.

The `coordinate` tool uses the same board. It also supports discovery, broadcasts, topic subscriptions, event cursors and shared entries with revisions and expiring locks. Writes take a top-level `request_id`. Retrying an identical request returns its original action ID.

~~~json
{"request_id":"sum-1","operation":{"op":"send","to":"second","body":"Use Finset.sum_subset to discard indices above k."}}
~~~

The optional top-level `after` lists action IDs this call depends on. Inside `observe`, `after` is an event number. Only direct notes produce notices. Reading a suggestion never counts as proof evidence.

Workers can call `flag_finding` to record a concrete concern, an original source line, supporting evidence and assumptions. The controller checks the location against that worker's assigned ranges and saves each observation for human review. Findings survive a later worker failure. Inspect `attempts/*/findings.json` across all attempts, including retries.

A task without a contract runs `autoformalize`. The `reported` status means the worker returned a candidate after Beam synchronized the file. Read the declarations, holes, assumptions and cited C lines before adopting a translation as a contract. A task with a contract gets its statements from the operator and runs the existing independent verifier. The `verified` status covers the named Lean theorems under the contract's model. A C execution or a correspondence review provides separate evidence about that model.

For a proof that builds on another proof, list the parent's ID in both `depends_on` and `imports`. Write the child contract using the parent's declarations directly. The coordinator supplies import headers. The worker builds the accepted proofs in its private workspace while the verifier exports the original contracts in a separate directory. Both finish before the first model request. The comparator checks the submitted source in a fresh build against that export.

The comparator checks the named theorems throughout the import closure. A permutation can use a proved lemma as its inverse law. The lemma’s statement and the permutation’s definition stay fixed while the lemma’s proof replaces the original hole. A refutation changes only the local target.

Use `private` for helpers that only one proof needs. Two workers on the weighted tree question each proved a lemma called `Split.gram_symm`. Each file passed its own check. Lean refused to import them together. Making the local helpers private and checking the edited files against their contracts resolved the conflict. Put shared lemmas in a common dependency.

Read `handoffs.txt` for the exact paths of the imported modules, including transitive imports. For example, `Proofs.Accepted.«sum-step»` lives at `Proofs/Accepted/sum-step.lean`. A prerequisite outside the import graph arrives as plain text in `handoff-<id>.txt`. A counterexample worker may also have `previous-draft.txt`, an unchecked attempt at the positive proof.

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

Eureka has one coordinator per run. Its run lock and attempt identities give it local ownership and recovery. Operators can use separate model names for drafting, proof, retry and helper work. The review index counts cached input, input and output by role and recorded model, including workers that ran on unsuccessful attempts. Legacy receipts lacking a model name appear under `unrecorded`. Compare those totals with accepted results, retries and exclusions when evaluating a routing change. [Cursor swarm economics](https://cursor.com/blog/agent-swarm-model-economics)

The obligation graph displays sources, targets, blockers and imported results. Its `statements` edges give a worker a trusted statement before the proof is ready. Its `related` edges supply context and may form cycles. The optional coverage ledger records mapped, decomposed, deferred or excluded areas with a rationale. A project profile chooses Core or the pinned Mathlib and gives workers the mathematical context. An obligation can also list assumptions, exclusions and pinned observations.

~~~bash
"$HARNESS" swarm graph --repo . --plan examples/math-swarm/plan.json --query fixed
"$HARNESS" swarm graph --repo . --plan examples/math-swarm/plan.json --run runs/endomaps --actions
~~~

The second command reads a consistent SQLite snapshot. Edges identify per-agent order, delegated workers, collected handoffs, prerequisite results, delivered observations and shared revisions read by a worker. An explicit `after` edge records the worker's declared reliance on a prior action. A commit records the artifact digest and distinguishes a reported draft from a verified contract. A run from an older controller can restore its terminal evidence on resume. Its earlier actions have no recorded history.

## Check a statement against its source

Build the standalone detector with `scripts/build.sh --detector` and source `scripts/env.sh` to set `$DETECTOR`. A project can require both a proof check and a faithful source assessment. Start from a completed task, extract the blind statement, and give the reader `blind.json` with `compact.json` as a reading aid. Keep `source.json` separate until the reader returns an account. Then give a reviewer that account and all three files. The source packet records the Git commit, cited passages, assumptions, exclusions and any assigned observations. Reader and reviewer labels are self-declared. Supply their texts as UTF-8 files.

~~~bash
target=(--repo . --plan examples/math-swarm/plan.json --run runs/endomaps
        --packages runs/empty-packages --task common)
"$DETECTOR" prepare "${target[@]}" --output runs/common-review
"$DETECTOR" readback --blind runs/common-review/blind.json --reader reader-one \
  --text readback.txt --output runs/common-review/card.json
"$DETECTOR" assess "${target[@]}" --source runs/common-review/source.json \
  --card runs/common-review/card.json --reviewer reviewer-two --verdict faithful \
  --rationale rationale.txt --output runs/common-review/decision.json
"$DETECTOR" assess "${target[@]}" --check runs/common-review/decision.json --accept
~~~

`assess --check` checks freshness for faithful, gap and inconclusive verdicts. Add `--accept` to require a faithful judgment and proof evidence. For a contract this uses its independently verified receipt and matching candidate hash. For a draft it also kernel-replays the frozen package in a fresh sandbox. `eureka-detector review --check-models` runs independent draft replays in bulk. For Mathlib pass `--packages` with the prepared, pinned packages.

Preview a revision with `swarm revise --repo REPO --from-plan OLD --from-run RUN --plan NEW --dry-run`. Repeat the `--from-plan OLD --from-run RUN` pair in priority order to combine independent runs. Replace `--dry-run` with `--run NEW_RUN` to copy eligible artifacts and write `impact.json`. The old runs remain available. Proof reuse requires matching contracts, toolchain, library and transitive inputs. A draft also depends on the assignment, cited text and referenced statements. Recheck a source decision against the new run. The probe follows the elaborated statement into project definitions and records its pinned library boundary. If the source coverage changes while the theorem stays the same, its proof and source assessment can have different outcomes.

If a verified proof needs replacing, add `--redo TASK` to the revision command. This schedules the named task and its dependents again while carrying unrelated results. Repeat the option to replace more than one proof. For a LaTeX run, run the new plan with `--review-only` first. Revise from the old `locked/plan.json` and `proof/` into the new `locked/plan.json` and `proof/`, then resume without `--review-only`. Use the files in `locked/` for both plan paths. The fingerprint covers the exact plan bytes and contract files, so even a different JSON layout can change it.

## Proposed multi-host execution

The current run lock gives one coordinator ownership of a local run. For a multi-host run, keep the same proof worker and add a Rust worker command that pulls ready obligations from a shared coordinator. A host advertises the toolchain, libraries and execution slots it can supply. Each assignment pins the inputs, names its required evidence and carries a budget. A chapter of mathematics and a directory of source files can both contribute obligations to one run.

Use PostgreSQL for claims, dependency state and completion receipts, and an object store for immutable artifacts addressed by digest. In one short transaction, claim a ready obligation, advance its attempt generation and set a lease expiry using database time. A worker can renew the lease while Lean or the model is busy. It uploads its candidate before submitting the digest. An independent checker reads the pinned inputs and candidate. In one transaction, record the checked result and release each satisfied dependency exactly once. A lost response can repeat the same submission. A replacement generation fences late submissions. Review of source fidelity has its own receipt. [PostgreSQL row locking for queue consumers](https://www.postgresql.org/docs/current/sql-select.html#SQL-FOR-UPDATE-SHARE)

Use ready work and its queue age to size each worker pool. Reserve capacity for checking and source review, account for helpers against the same run budget, and stop admitting new drafts when review backs up. A worker waiting for a delegated lemma can checkpoint and return its slot. Send a handoff to the requesting obligation or its subscribers. The action graph records who used the result. The obligation graph determines which work becomes ready.

The first distributed acceptance test needs two independent hosts. Interrupt a worker after upload, drop a completion acknowledgement and let a replaced worker return late. Check that there is one accepted artifact, its dependent becomes ready once, and an unrelated obligation continues. The PETSc solver plan begins with 42 ready obligations. The Runge–Kutta plan begins with one proof that unlocks twelve, and the endomorphism notes have four initial obligations plus one dependent. These exercise three different demands on the worker pool. Record checked, source-reviewed obligations per hour and per dollar alongside stale work and review queue age.

## Audit a release

Build the detector with `scripts/build.sh --detector` and source `scripts/env.sh`. Choose a task as a release root. The audit includes its transitive proof imports. Repeat `--task` to assemble more roots, or omit it to require the entire plan. The following example checks both endomorphism theorems and includes the existing review of the common fixed-point characterization.

~~~bash
"$DETECTOR" audit --repo . --plan examples/math-swarm/plan.json --run runs/endomaps \
  --packages runs/empty-packages --task common --decision examples/math-swarm/review/decision.json \
  --output runs/common-release
~~~

The detector builds a fresh project from the recorded candidates. After the build container exits, it copies only the expected compiled Lean modules into a new directory. A second offline container loads those objects with the pinned libraries, checks declaration safety and axioms, and replays the root package. For contracts it also builds the operator's original statements separately and compares their elaborated types and reachable definitions. A missing target, a changed definition, an unfinished helper or a failed replay stops the audit. Every advertised target must be a public theorem in its assigned module. Multiple roots in one package must have distinct declaration names.

`audit.json` records the selected targets, source and object digests, kernel result, image, toolchain, checker and per-claim review status. The coverage table gives the count of planned, selected and faithfully reviewed claims in each source area. `observed.json` records the module imports and the constants used by declaration types and bodies. Unclassified public theorems can include generated constructors' equality lemmas. Classify the source-level claims you intend to advertise before interpreting these counts.

Independent modules can generate the same equation theorem using different private names for a helper. The detector keeps the proof digest and dependencies of each copy. When the digests differ, `shared_proof` names the module whose proof term Lean matched against the others. For this comparison the probe can rename a reference to an identical private definition in the other module. It checks the helper's type, value, universes, safety and reducibility hints before comparing the entire proof term. A different proof still fails the audit. An advertised theorem must always have one owner.

For a draft with multiple results, give the task a `claims` array. Each entry has a Lean `name`, an intended `statement`, and optional `assumptions` and pinned `sources`. A task can also list `supporting` declaration names. Contracts take their target list from `contract.theorems`. Legacy drafts use `Swarm.proposal`. See the [two CGNE claims](../examples/petsc-numerics/cgne-claims.json).

Add `--declaration NAME` to `eureka-detector prepare` and `eureka-detector assess` to review a particular theorem. Pass its decision to the package audit with `--decision FILE`. Repeat for each reviewed claim. With `--require-reviews`, any pending, stale, inconclusive or gap decision produces a nonzero exit after the kernel-checked receipt has been written. The decision labels still identify their authors by self-report. Supply `--previous OLD_RELEASE` on a new audit to see which elaborated statements, proofs, source judgments and module import scopes need another look. Each release gets a fresh kernel check.

## Work ahead of an unfinished lemma

A worker can draft against named operator contracts while their proofs are in progress. The command below uses the mathematical example's saved candidate. To start a drafting worker, use `harness swarm speculate` with the ordinary model and runtime options and omit `--candidate`. The worker hands the saved candidate to the detector.

~~~bash
"$DETECTOR" speculate --repo . --plan examples/math-swarm/plan.json --task common \
  --packages runs/empty-packages --candidate examples/math-swarm/verified/Proofs/Accepted/common.lean \
  --output runs/common-conditional
~~~

The conditional audit opens the named theorem contracts in the transitive import closure, checks the candidate's statement against the operator baseline, and records the actual remaining assumptions in `conditional.json`. The output has its own directory. Supply `--conditional runs/common-conditional` to a normal `swarm` run with the same plan. Once all ordinary prerequisites finish, the coordinator passes the saved proof through its independent comparator with the discharged imports. Only a successful comparator result can supply a verified dependency to another worker.
