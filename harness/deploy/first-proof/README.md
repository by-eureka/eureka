# Eureka for First Proof Batch 4

Eureka starts with the LaTeX in the organizers' input file. It attempts each problem once. The Rust controller runs the Lean swarm and an independent mathematical author in parallel. It publishes one anonymous answer per problem and records which checks it passed.

## Model and access

| Roles | Model | Weights | Provider | Identifier sent to Chat Completions |
|---|---|---|---|---|
| Translation, statement review, planning, critique, proving, compaction, writing and article review | DeepSeek V4.1 Flash Eureka v1 Mixed | [Mixed checkpoint](https://huggingface.co/By-Eureka/DeepSeek-V4.1-Flash-Eureka-v1-Mixed) | TACC via By-Eureka | `By-Eureka/DeepSeek-V4.1-Flash-Eureka-v1-Mixed` |
| Final review of independently written articles | Kimi K3.1 Pro Highspeed | [Kimi K3.1 Pro](https://huggingface.co/moonshotai/Kimi-K3.1-Pro) | [Amazon Bedrock US](https://docs.aws.amazon.com/bedrock/latest/userguide/model-card-moonshot-ai-kimi-k3-1-highspeed.html) | `us.moonshotai.kimi-k3.1` |

The [Eureka fine-tune](https://huggingface.co/By-Eureka/DeepSeek-V4.1-Flash-Eureka-v1) derives from [DeepSeek-V4.1-Flash-1214](https://huggingface.co/deepseek-ai/DeepSeek-V4.1-Flash-1214). Both models use Chat Completions with high reasoning effort. Flash calls go to `https://firstproof.by-eureka.org/v1`. The last readers of independent articles use `https://bedrock-runtime.us-east-1.amazonaws.com/openai/v1`. Both share the same request limit. A failed final review leaves the last accepted copy in place. There is no fallback provider.

Library search uses a local SQLite index of Mathlib and TauCeti. The independent author can search arXiv via HTTPS and check cited results against the source. The cutoff is December 31, 2025. Only passages matched to the paper are passed on as quotations.

Provide `API_KEY` for Flash and `AWS_BEARER_TOKEN_BEDROCK` for Kimi in a separate `secrets.env` via the agreed secure channel. Keep it outside the repository. Both credentials must cover the full run. The entry point stores them in separate private files and removes them from the environment before any workers start. The Python workflow sends requests to Rust over private pipes.

## Run on Ubuntu 24.04, x86-64

Use the standard Docker installation on the host. The image needs the kernel's Landlock ABI 4 or later. All build dependencies, including the TeX bundle, are fetched during the build. No GPU, nested Docker daemon, privileged mode, Docker socket or additional mounts are needed.

The build copies only `/project/.lake/packages` from the public [Infinilean snapshot](https://hub.docker.com/r/debganguly/infinilean/tags), pinned by digest in the Dockerfile. This preserves the compiled dependencies of [TauCeti v4.35.0+patch1](https://github.com/TauCetiProject/TauCeti/tree/040e460d13a512f97280ca701265d75f71114490) when upstream caches change. The controller checks each package's Git revision and origin against the [Lake manifest](src/examples/tauceti/lake-manifest.json) before the first model call. All proof workers run inside the submitted container.

```sh
sudo docker build -t submitter-run .
mkdir output
sudo docker run --rm \
  -v "$PWD/input.json:/data/input/input.json:ro" \
  -v "$PWD/output:/data/output" \
  --env-file ../secrets.env submitter-run
```

Use a fresh output directory. The same command accepts a shorter preflight set or all ten problems in a single file. The container reads the `problems` array, with a string `id` and `latex` in each entry. Every ID must be unique and usable as a visible filename. Source text is preserved byte for byte after JSON decoding.

## What gets submitted

1. The controller assigns each question a private workspace. A translator proposes a Lean statement. Separate readers compare the question with the elaborated definitions, hypotheses and conclusion.
2. After a faithful assessment, a strategist and critic can explore the argument. Lean checks any proposed reduction before workers take on its premises. Each question has one seed. If a phase uses its eight attempts, the swarm can continue from its saved drafts, reviews and proof graph within the same run. The search ends on verification, after three consecutive rounds of less than ten minutes each, at the shared deadline or after 1,000 rounds, whichever comes first.
3. Lean's Comparator checks the proof in a clean project. The release audit checks the assembled proof and a reviewer reconsiders the original question in light of that proof. The allowed axioms are `propext`, `Classical.choice` and `Quot.sound`.
4. An author writes the solution. Tectonic compiles it offline and Poppler checks the page count. Separate readers assess the argument and its advertised claims. The template uses 10-point Latin Modern on A4. If a reviewed paper exceeds 20 pages, the controller saves its complete PDF before requesting a shorter exposition. A revision must pass the same checks.

In parallel, [Aman Goel’s independent article workflow](src/articles/scripts/firstproof-ask.py) starts from the same question. Flash writes three definition notes, searches for papers and writes a complete article. Referee reports can prompt up to seven revisions of that article. After eight initial referees, three thorough referees and three readers checking for overstated theorems can each send the article back. Other readers check the answer against the question, critique it and reconstruct the hardest steps and individual lemmas. The last five readings use Kimi. Two negative votes at that stage reject the article. Each improvement must clear the same checks. Three more Flash readers compare a proved Lean statement with the original question. A majority finding a gap withholds that paper.

An accepted article can be published while the Lean search continues. Three readers also assess the Lean write-up using only the question and the text. If at least two find a missing step, the controller records `thin_writeup` and uses that paper only until an accepted informal article is available. Otherwise the reviewed, audited Lean-backed solution takes precedence. An informal article has no proof or audit digest.

Comparator checks the formal theorem. The correspondence of that theorem to the original question and the correctness of the separate exposition still require judgment.

The controller allows three concurrent model calls per input question, up to 32 total. The Lean scheduler can use up to 12 worker slots. The ten-question batch starts all ten questions and can lend spare slots to any active question. The batch has a 23 hour 30 minute work budget. The launcher reserves the remaining time for shutdown and imposes a final stop before the 24 hour deadline.

## Files in `/data/output`

| File | Contents |
|---|---|
| `<id>.tex` | A complete anonymous document. Until a solution clears all checks it says “No solution claimed.” Each update uses an atomic rename. |
| `<id>.pdf` | The typeset copy of the submitted solution, with at most 20 pages. |
| `full/<id>.pdf` | Optional supplementary copy of the first reviewed paper over 20 pages. It stays available even if no shorter version passes review. The only scoring entry for that question is the top-level TeX file. |
| `progress.json` | UTC timestamp, run status, call counts and a map from internal task IDs to the organizers' IDs. Each entry records the source digest, Lean status, article status and published route. The paper includes page count and file digests. Only the Lean route includes proof and audit digests. Updated every minute and on each result. |
| `tokens.jsonl` | One row per model request, including retries. Each records the step, agent, requested model, provider, returned model when available, time, HTTP status, input, cached input, output, hidden reasoning and total token counts. |
| `p001-lean.tar.gz`, … | The latest audited Lean project for each internal task ID, saved immediately after the audit. Use `progress.json` to match IDs. The archive survives a later rejection during correspondence review or typesetting. |
| `evidence.tar.gz` | At normal or controlled shutdown, the controller saves inputs, available Lean sources, plans, reviews, article drafts, logs and JSONL traces. It skips symlinks, build caches and large intermediate declaration exports. |

Extract each proof archive in its own directory with `mkdir p001 && tar -xzf p001-lean.tar.gz -C p001`. The Lake project is in `p001/project/`, the proof sources are in `p001/project/Proofs/Accepted/` and the audit report is `p001/audit.json`. A successful audit alone does not establish correspondence with the question.

When available, the service reports reasoning in `usage.completion_tokens_details.reasoning_tokens`. Reasoning is included in output, and cached input in input. Do not add those fields twice. Missing counts remain `null`, including for interrupted requests for which the service gave no final usage. The heartbeat counts completed calls with missing input, output or reasoning counts. The public logs omit prompts and response bodies.

## Review guide

Start with [the launcher](entrypoint.sh), [the competition profile and delivery checks](src/harness/src/swarm/latex/competition.rs), [the batch scheduler](src/harness/src/swarm/latex/mod.rs) and [per-request token accounting](src/harness/src/responses/tokens.rs). The general harness has other provider adapters. The container command accepts no model overrides. The [local launcher](src/harness/src/bin/confine.rs) runs untrusted tools under separate users and enforces filesystem and socket restrictions. [The Dockerfile](Dockerfile) pins the Lean and Beam runtime, builds the Rust binaries using the lockfiles and prepares the libraries. The source revision is recorded in [src/REVISION](src/REVISION).

The [container checks](src/harness/tests/first_proof_container.py) exercise Lean, Comparator and worker isolation with the network disabled. From the repository root, use the image built above and a disposable test value. No provider account is needed.

```sh
sudo docker run --rm --network none -e API_KEY=canary-key \
  -v "$PWD/src/harness/tests:/tests:ro" --entrypoint python3 submitter-run \
  -I /tests/first_proof_container.py
```

This export of Eureka is licensed under [Apache-2.0](LICENSE). The bundled [workflow material](src/harness/workflows/LICENSE), [audit probes](src/detector/probes/vendor/LICENSE) and [Codex code](src/third_party/codex/NOTICE) retain their own licenses and notices.
