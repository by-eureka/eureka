# Solve a batch of LaTeX research problems

The [Fourth Batch call](https://1stproof.org/assets/docs/batch4-call-for-submissions.pdf) describes a 24-hour test with ten problems, a 20-page limit per answer and a penalty for incorrect answers. A referee ultimately decides correctness. Peer support and an independent model audit are fallible filters. No Lean kernel checks a LaTeX argument.

## Prepare a rehearsal

Run these commands from the dev checkout. Build with the Rust toolchain required by the harness. Use Linux with Python 3.11 or newer, SQLite FTS5, Bubblewrap with user namespaces, util-linux, Poppler and Tectonic 0.17. Put the executables on PATH. Keep the Tectonic cache in the default location under your home directory.

~~~bash
cargo build --locked --manifest-path harness/Cargo.toml --bin harness
python3 tools/firstproof/corpus.py runs/public
bash tools/firstproof/warm.sh
mkdir -p runs/rehearsal
cp runs/public/bench/b1-*.tex runs/rehearsal/
~~~

The download script verifies pinned source digests. It extracts ten items from the first paper, reads ten LaTeX fields from the second batch and keeps the third batch's ten source files. The early statements may refer to macros from a shared preamble. They are model input, not standalone articles. The source manifest, original licenses and official one-shot prompt stay alongside the inputs. Keep the archive separate from the input directory.

The statements come from the authors and First Proof [batch one](https://github.com/1stproof/batch-1), [batch two](https://github.com/1stproof/batch-2) and [batch three](https://github.com/1stproof/batch-3). See their DATA-LICENSE files and [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). No reference solution is downloaded. Public problems may already be in a model's training data.

## Run a batch

Load DEEPSEEK_API_KEY from a secret manager into the environment. The following command spends API credits. Start with a separate directory containing just one problem and add `--expected 1 --rounds 1` for a smaller trial.

~~~bash
python3 tools/firstproof/run.py runs/rehearsal runs/trial --rounds 2
python3 tools/firstproof/report.py runs/trial/board
~~~

Use a fresh run directory and one UTF-8 .tex file per problem. Keep filenames anonymous. The wrapper checks the count, allows up to an hour for optional research and reserves time for audit and export within the 24 hours. It exits unsuccessfully on an interrupted stage. Inspect any partial outputs before reuse.

* `solutions/` contains one article per input, including a short explicit abstention where checks failed. Confirm the organizer's preferred representation of a blank before submission.
* `board/packaging.json` records the selected IDs, checksums, page counts and any compilation failures. An audit is specific to a problem and document digest. Test the offline package cache before a timed run. Only trusted fixed templates are warmed online. Generated TeX runs inside a network-isolated sandbox with a read-only cache, empty environment apart from HOME and PATH, and bounded CPU, time, memory and temporary storage.
* `board/<problem>/` contains final responses, token counts, the coordination database, per-author histories, reports and an action graph. The report tool counts recorded model tokens including reasoning, excluding search fees, note generation and unreported retries. It does not save private reasoning. The raw candidate is provisional. The exporter tries supported articles in generation and author order and falls back to another eligible article on audit or compilation failure. This keeps a later, shorter draft from automatically displacing an earlier proof. Inspect identity disclosures manually even when author commands were absent.

The authors start separately. Each sends its draft to two neighbors on a ring and reviews two drafts. Messages name immutable responses by digest. The persistent board deduplicates handoffs. Each author independently decides whether to start over, repair, or adapt a promising argument it examined. A local [UCB1](https://abbeel.berkeley.edu/cs287-fa09/readings/Auer%2Bal-UCB.pdf) score uses the mean review reward plus the exploration bonus. Each review contributes 0.5 for acceptance, 0.25 for a suggested repair and zero for rejection. Previously untried available actions go first. This is a heuristic with correlated reviewers and changing proposals. Classical independent-reward guarantees do not carry over. For background on decentralized exploration see [Chawla et al.](https://arxiv.org/abs/2001.05452).

The defaults are three authors, four rounds, twelve simultaneous requests across the batch and DeepSeek V4 Pro. Per problem each round costs up to three draft calls and six reviews, plus retries. Empty or truncated drafts get a separate attempt with reasoning disabled. Missing documents skip paid reviews. By default both reviewers write directly. Use `--deep-review` for one reasoning referee per draft. Two matching acceptances only qualify an answer for the independent audit. The audit first checks dependencies, then asks a fresh reasoning referee to find counterexamples. A failed or incomplete check blocks export. These checks can still miss a false statement or reject a sound argument.

Use `--final-review` for a fully automatic last round of bounded edits. The initial run goes to `draft-board/` and the first export goes to `shortlist/`. Only problems with an audited, compilable answer enter the final round. Each author starts from the chosen article, makes local edits or keeps it and gets two fresh peer reports. Each distinct eligible article gets one audit, even if multiple peers return the same text. For the final round and for an explicit polish run, the dependency check and the counterexample challenge both use reasoning and run in parallel. Either can block export. Pass `--deep` to the standalone audit to use the same settings. A failed final review yields a blank. The two passes share the 24-hour deadline, with two hours reserved for the last round. Report both boards to account for the calls. This costs extra and can reject a correct draft.

For a separate arithmetic check, pass `--z3 /absolute/path/to/z3` to the batch runner or audit. This asks one model call to extract a small scalar claim and another to translate its negation. A local Z3 process checks a restricted arithmetic input in a network-isolated sandbox. A probe skips formulas with division or remainder and requires each variable in the final assertion to appear in an earlier constraint. A satisfying assignment on an eligible probe triggers abstention. Inspect the extraction, translation and witness under `probes` in the audit. A witness can expose an error in the translation itself. A timeout, skipped test or lack of a witness never certifies the proof. To add these checks to an already audited board, run the audit with `--probe-only --z3 /absolute/path/to/z3` and export again into a new directory.

## Use background sources

With Mathlib already extracted in the dev checkout, index it and a separate checkout of [Tau Ceti](https://github.com/TauCetiProject/TauCeti). The index reads source text. It does not load compiled libraries, change the active toolchain or certify theorem statements.

~~~bash
source scripts/env.sh
git clone --filter=blob:none https://github.com/TauCetiProject/TauCeti.git runs/tauceti
git -C runs/tauceti checkout --detach f9d9081050d3243675ad586a8f7481a9876ed281
python3 tools/firstproof/library.py runs/library.db "$PACKAGES/mathlib/Mathlib" runs/tauceti/TauCeti
python3 tools/firstproof/run.py runs/rehearsal runs/with-notes --database runs/library.db --search
~~~

The database option sends each problem to DeepSeek Flash for short topic queries. `--search` also sends topic queries to [DeepSeek Search](https://api-docs.deepseek.com/guides/search/). Unlike [hosted web tools](https://api-docs.deepseek.com/guides/web_tools/), this lets the caller filter results before placing them in context. We accept arXiv identifiers predating 2026 and exclude explicit First Proof matches. The authors see title leads. The audit may also see search excerpts. A date on an identifier does not date the excerpt. This filter cannot rule out contamination. Keep search disabled when a protocol forbids outside access. Inputs, selected library excerpts and proposals are sent to DeepSeek for inference even with search off.

## Compare, resume or revise

Run the [official one-shot prompt](https://1stproof.org/assets/docs/openai-system-c-prompt.txt) on identical inputs with the same model, author effort and per-call output limit. This measures a different total inference budget. Score blinded outputs separately, including abstentions, and check against human solutions only after freezing the runs.

~~~bash
python3 tools/firstproof/research.py runs/rehearsal runs/control baseline runs/public/sources/baseline-prompt.txt
~~~

For finer control, invoke the Rust command directly. Repeat the same command in the same directory to resume within its original wall-time budget. Cached responses must match the request and content digests. The wrapper itself always starts a fresh directory.

~~~bash
source scripts/env.sh
"$HARNESS" swarm latex --input runs/rehearsal --run runs/board --rounds 2 --jobs 12
python3 tools/firstproof/audit.py runs/rehearsal runs/board
python3 tools/firstproof/package.py runs/rehearsal runs/board runs/export
~~~

For a draft with fixable objections, use `python3 tools/firstproof/repair.py runs/rehearsal/b1-10.tex runs/board runs/feedback`. Supply that folder with `--notes` for a new run on just that problem. This passes in the draft, peer reports, compiler diagnostics and audit when available. Record use of `--critique` for human feedback and keep those assisted results separate from blind runs.

To preserve a useful proof while looking for local defects, put earlier articles in their own directory with the same filenames as the problems. Pass `--polish runs/earlier --rounds 1` to the batch runner. Each lane can keep its article, declare a gap or replace up to three short line ranges. Overlapping or malformed edits fail closed. Both referees receive the resulting article and issue new verdicts. If an edit repeats the opening of a display with an exact first line, the parser can include the preceding delimiter. Otherwise, when an edit would nest an entire display or erase a list opener, it must match one nearby block of the same length as the replacement. At least 80% of lines must match exactly, including a line of five or more characters. Otherwise the edit is rejected. When a revision gets two acceptances, the original text is excluded from export even if other reviewers accepted it. This prevents fallback to a known disputed draft. The draft files stay in the new run. Original articles are never overwritten.

## Check changes offline

~~~bash
python3 -m unittest discover -s tools/firstproof -v
cargo test --locked --manifest-path harness/Cargo.toml --bin harness swarm::latex
~~~

The tests use scripted model responses. They exercise retries, review disagreement, digest checks, deadlines and replay without API keys or paid calls.
