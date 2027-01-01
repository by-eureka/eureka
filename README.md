# Eureka for First Proof Batch 4

Eureka makes one attempt per problem. The Lean swarm and [Aman Goel’s article workflow](src/articles/scripts/firstproof-ask.py) start from the same LaTeX and pursue independent solutions in parallel.

When the swarm splits a proof into lemmas, it checks in Lean that they imply the goal before assigning them to workers.

## Run on Ubuntu 24.04, x86-64

The [host](hardware.json) needs Docker and a kernel with Landlock ABI 4 or later. Both models run remotely.

- Put `input.json` beside the [Dockerfile](Dockerfile). Each entry in the `problems` array has two string fields, `id` and `latex`. IDs must be unique and usable as visible filenames.
- Keep the separately supplied `secrets.env` one directory above the checkout. It contains `API_KEY` for Flash and `AWS_BEARER_TOKEN_BEDROCK` for Kimi, one `KEY=value` per line.

Run these commands from the repository root for both the preflight and the full batch. Move the preflight output aside before the full run.

```sh
sudo docker build -t submitter-run .
mkdir output
sudo docker run --rm \
  -v "$PWD/input.json:/data/input/input.json:ro" \
  -v "$PWD/output:/data/output" \
  --env-file ../secrets.env submitter-run
```

## Models and access

| Roles | Model | Weights | Provider | Identifier sent to Chat Completions |
|---|---|---|---|---|
| Translation, statement review, planning, critique, proving, compaction, writing and article review | DeepSeek V4.1 Flash Eureka v1 Mixed | [Mixed checkpoint](https://huggingface.co/By-Eureka/DeepSeek-V4.1-Flash-Eureka-v1-Mixed) | TACC via By-Eureka | `By-Eureka/DeepSeek-V4.1-Flash-Eureka-v1-Mixed` |
| Final review of independently written articles | Kimi K3.1 Pro Highspeed | [Kimi K3.1 Pro](https://huggingface.co/moonshotai/Kimi-K3.1-Pro) | [Amazon Bedrock US](https://docs.aws.amazon.com/bedrock/latest/userguide/model-card-moonshot-ai-kimi-k3-1-highspeed.html) | `us.moonshotai.kimi-k3.1` |

The [Eureka fine-tune](https://huggingface.co/By-Eureka/DeepSeek-V4.1-Flash-Eureka-v1) derives from [DeepSeek-V4.1-Flash-1214](https://huggingface.co/deepseek-ai/DeepSeek-V4.1-Flash-1214). Both models use Chat Completions with high reasoning effort. There is no fallback provider.

- Flash uses `https://firstproof.by-eureka.org/v1`.
- Kimi uses `https://bedrock-runtime.us-east-1.amazonaws.com/openai/v1`.

## What gets submitted

First Proof grades one anonymous `<id>.tex` per problem. Until a paper passes review and fits the 20-page limit, the file reads “No solution claimed.”

Eureka can submit a reviewed informal paper while the Lean search continues. A Lean submission must pass Comparator, the proof audit and [statement review](src/articles/examples/firstproof/lean.md).

If both papers pass, Eureka prefers the Lean write-up unless at least two of three [readers](src/articles/examples/firstproof/written.md) flag a missing step in the exposition (`thin_writeup`).

<details>
<summary>Search and review settings</summary>

The [scheduler](src/harness/src/swarm/latex/mod.rs) starts all ten problems together. They share up to 12 Lean workers and 30 concurrent model calls (three times the batch size, capped at 32). Work stops after 23 hours 30 minutes to allow shutdown within 24 hours.

Each Lean search uses one seed. A round allows up to eight attempts per phase and resumes saved work. Search ends when the proof checks or the budget runs out. It also stops after 1,000 rounds or three consecutive rounds under ten minutes each.

Proof workers search Mathlib and TauCeti locally. The only permitted axioms are `propext`, `Classical.choice` and `Quot.sound`.

The article workflow checks citations against [arXiv sources](src/articles/scripts/firstproof_papers.py) available through December 31, 2026. Flash can revise the article up to seven times. Two negative votes in the five final Kimi reviews reject a draft.

Tectonic typesets papers offline in 10-point Latin Modern on A4. Poppler checks the 20-page limit.

</details>

## Files in `/data/output`

In `progress.json`, `problems.p001.id` identifies the first input problem. For a submitted paper, `problems.p001.paper.route` is `lean` or `informal`.

If the first problem has an audited proof, run `mkdir p001 && tar -xzf p001-lean.tar.gz -C p001` in the output directory. Open `p001/project/` in Lean. The proofs are in `p001/project/Proofs/Accepted/` and the audit is in `p001/audit.json`.

<details>
<summary>File reference and token counts</summary>

| File | Contents |
|---|---|
| `<id>.tex` | A complete anonymous document. Until a solution clears all checks it says “No solution claimed.” Each update uses an atomic rename. |
| `<id>.pdf` | The typeset copy of the submitted solution, with at most 20 pages. |
| `full/<id>.pdf` | Optional supplementary copy of the first reviewed paper over 20 pages. It stays available even if no shorter version passes review. The only scoring entry for that question is the top-level TeX file. |
| `progress.json` | UTC timestamp, run status, call counts and a map from internal task IDs to the organizers' IDs. Each entry records the source digest, Lean status, article status and published route. The paper includes page count and file digests. Only the Lean route includes proof and audit digests. Updated every minute and on each result. |
| `tokens.jsonl` | One row per model request, including retries. Each records the step, agent, requested model, provider, returned model when available, time, HTTP status, input, cached input, output, hidden reasoning and total token counts. |
| `p001-lean.tar.gz`, … | The latest audited Lean project for each internal task ID, saved immediately after the audit. Use `progress.json` to match IDs. The archive survives a later rejection during correspondence review or typesetting. |
| `evidence.tar.gz` | At normal or controlled shutdown, the controller saves inputs, available Lean sources, plans, reviews, article drafts, logs and JSONL traces. It skips symlinks, build caches and large intermediate declaration exports. |

Cached tokens count toward input. Reasoning tokens (`usage.completion_tokens_details.reasoning_tokens`) count toward output. Unreported counts are `null`. The token log omits prompts and responses.

</details>

## Review guide

The [launcher](entrypoint.sh) removes credentials from the environment before starting workers. The [competition profile](src/harness/src/swarm/latex/competition.rs) sets the models and decides which paper to submit. Rust handles [worker isolation](src/harness/src/bin/confine.rs) and [token accounting](src/harness/src/responses/tokens.rs).

The build takes `/project/.lake/packages` from a pinned [Infinilean snapshot](https://hub.docker.com/r/debganguly/infinilean/tags) for [TauCeti v4.35.0+patch1](https://github.com/TauCetiProject/TauCeti/tree/040e460d13a512f97280ca701265d75f71114490). Eureka checks package origins and revisions against the [Lake manifest](src/examples/tauceti/lake-manifest.json). [src/REVISION](src/REVISION) records the source commit.

The [container tests](src/harness/tests/first_proof_container.py) exercise Lean, Comparator and worker isolation offline. They require no provider credentials.

```sh
sudo docker run --rm --network none -e API_KEY=canary-key \
  -v "$PWD/src/harness/tests:/tests:ro" --entrypoint python3 submitter-run \
  -I /tests/first_proof_container.py
```

This export of Eureka is licensed under [Apache-2.0](LICENSE). The bundled [workflow material](src/harness/workflows/LICENSE), [audit probes](src/detector/probes/vendor/LICENSE) and [Codex code](src/third_party/codex/NOTICE) retain their own licenses and notices.
