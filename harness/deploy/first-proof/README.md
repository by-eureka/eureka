# Eureka for First Proof Batch 4

Eureka makes one autonomous attempt per problem. Our [Lean swarm](src/harness/src/swarm/latex/mod.rs) and [independent article workflow](src/articles/scripts/firstproof-ask.py) start from the same LaTeX and run in parallel.

**Please run each of the ten problems on its own `r7i.2xlarge` or, if possible, a larger instance.**

We rehearsed with one machine per problem. Inference runs remotely, but Lean loads Mathlib and TauCeti locally. The extra memory lets us check more proofs in parallel without raising the limit on concurrent model calls.

| Layout for ten problems | Lean worker slots | Concurrent model requests |
|---|---|---|
| One instance per problem (requested) | 3 per host, 30 total | 3 per host, 30 total |
| One instance for the batch (default) | 12 total | 30 total |

## Running Eureka with First Proof’s `run.sh`

The examples use `eureka` as our submitter ID. From the organizers’ `first-proof-batch4/` directory, configure `run-config.env` from `run-config.env.example`. These commands assume the supplied `secrets.env` is one directory above it.

```sh
git clone --depth 1 --branch release/firstproof-batch4 \
  https://github.com/by-eureka/eureka.git submissions/eureka
mkdir -p secrets
install -m 600 ../secrets.env secrets/eureka.env
```

For the **30-minute smoke test**, put the preflight questions in `input/input.json`. The clock starts after the Docker build. The test uses the live APIs.

```sh
bash run.sh eureka 30
```

For the **scored run**, move the smoke results out of `results/eureka/`, replace `input/input.json` with the competition questions and use the same checkout.

```sh
bash run.sh eureka
```

The script builds the image on one fresh instance per input file. Our [configuration](hardware.json) uses the largest instance currently allowed, with 8 vCPUs, 64 GiB of RAM and a 200 GB gp3 volume. The 1,440-minute timeout covers the whole container.

<details>
<summary>If First Proof approves one instance per problem</summary>

Give each runner a one-element `problems` array in `input/input.json`, preserving the original `id` and `latex`. Run `bash run.sh eureka` once per problem at the same commit. Concurrent launches need separate runner directories and isolated `/tmp` filesystems because the script always writes `/tmp/firstproof-code.tar.gz`.

Store each `results/eureka/` directory under its problem ID. Every container starts numbering questions at `p001` and uses the same log filenames.

</details>

<details>
<summary>Check the heartbeat during a run</summary>

In a second terminal at the runner root, set `PUBLIC_IP` to the address printed by `run.sh`. Repeat this read-only check a minute apart.

```sh
. ./run-config.env
ssh -i "$KEY_FILE" "ubuntu@$PUBLIC_IP" 'cat /home/ubuntu/output/progress.json' |
  jq '{timestamp_utc, status, submitted, lean_backed, informal_only,
       calls, in_flight: (.calls.started - .calls.finished)}'
```

The timestamp advances every minute and on each result. During preflight, check that `calls.completed` rises and `calls.rejected` stays null. Only articles that reach final review exercise the Kimi key.

Exit code 124 in `run-metadata.json` is expected if the smoke test hits its time limit. Check the heartbeat and `stderr.log` even when the runner reports success. A blank answer counts as output.

</details>

<details>
<summary>Run Docker directly on Ubuntu 24.04, x86-64</summary>

Use Docker and a kernel with Landlock ABI 4 or later.

- Put `input.json` beside the [Dockerfile](Dockerfile). Each entry in the `problems` array has two string fields, `id` and `latex`. IDs must be unique and usable as visible filenames.
- Keep `secrets.env` one directory above the checkout with one `KEY=value` per line.

Run from the submission root with a fresh output directory. The local command uses the full time budget.

```sh
sudo docker build -t submitter-run .
mkdir output
sudo docker run --rm \
  -v "$PWD/input.json:/data/input/input.json:ro" \
  -v "$PWD/output:/data/output" \
  --env-file ../secrets.env submitter-run
```

</details>

## Models and access

| Roles | Model | Weights | Provider | Identifier sent to Chat Completions |
|---|---|---|---|---|
| Translation, statement review, planning, critique, proving, compaction, writing and article review | DeepSeek V4.1 Flash Eureka v1 Mixed | [Mixed checkpoint](https://huggingface.co/By-Eureka/DeepSeek-V4.1-Flash-Eureka-v1-Mixed) | TACC via By-Eureka | `By-Eureka/DeepSeek-V4.1-Flash-Eureka-v1-Mixed` |
| Final review of independently written articles | Kimi K3.1 Pro Highspeed | [Kimi K3.1 Pro](https://huggingface.co/moonshotai/Kimi-K3.1-Pro) | [Amazon Bedrock US](https://docs.aws.amazon.com/bedrock/latest/userguide/model-card-moonshot-ai-kimi-k3-1-highspeed.html) | `us.moonshotai.kimi-k3.1` |

The [Eureka fine-tune](https://huggingface.co/By-Eureka/DeepSeek-V4.1-Flash-Eureka-v1) derives from [DeepSeek-V4.1-Flash-1214](https://huggingface.co/deepseek-ai/DeepSeek-V4.1-Flash-1214). Both models use Chat Completions with high reasoning effort. There is no fallback provider.

- Flash uses `API_KEY` at `https://firstproof.by-eureka.org/v1`.
- Kimi uses `AWS_BEARER_TOKEN_BEDROCK` at `https://bedrock-runtime.us-east-1.amazonaws.com/openai/v1`.

## How Eureka chooses a solution

First Proof grades one anonymous `<id>.tex` per problem. Until a paper passes review and fits the 20-page limit, the file reads “No solution claimed.”

Flash formalizes the question in Lean. After statement review, the [mathematical planner](src/harness/src/swarm/latex/decompose/strategy.rs) chooses a representation and looks for lemmas that workers can prove independently. A critic probes the weakest step of a proposed outline. Lean checks that the lemmas imply the goal before the scheduler assigns them.

We use [`lake comparator`](src/harness/src/verify.rs) to check the proof against a reference built with the original definitions. The assembled proof also undergoes an audit and a [final comparison with the question](src/articles/examples/firstproof/lean.md).

In parallel, Flash writes an informal solution and checks citations against [arXiv sources](src/articles/scripts/firstproof_papers.py) through December 31, 2026 inclusive. The author can revise the draft up to seven times. [Kimi K3.1](src/harness/src/swarm/latex/competition/articles.rs) reviews qualifying drafts five times. Two negative votes reject a draft. Eureka can submit an accepted paper while the Lean search continues.

If both papers pass, Eureka prefers the Lean write-up unless at least two of three [readers](src/articles/examples/firstproof/written.md) flag a missing step in the exposition (`thin_writeup`).

<details>
<summary>Search budget, attempts and continuation rounds</summary>

Both workflows share a [work budget](src/harness/src/swarm/latex/competition.rs) of 23 hours 30 minutes, leaving half an hour for shutdown and archiving within 24 hours. There is no fixed word count. A Flash turn can produce up to 131,072 tokens including reasoning.

Each Lean search has one seed and at most 1,000 rounds, including the first. Continuation rounds reuse drafts, reviews and verified lemmas. The search stops on verification, at the deadline or after three consecutive rounds under ten minutes each.

Each phase allows up to eight attempts per round. An attempt is one pass at translation, decomposition, proof search or writing. It can take many model calls. A proof worker has up to 400 turns.

The planner has up to eight sessions per reviewed statement, each with 42 turns and 18 Lean experiments shared with its peers and critic. An outline review gets up to 32 turns. A split can introduce up to 48 lemmas. Workers search Mathlib and TauCeti locally. The only permitted axioms are `propext`, `Classical.choice` and `Quot.sound`.

Tectonic typesets papers offline in 10-point Latin Modern on A4. Poppler checks the 20-page limit.

</details>

<details>
<summary>Why ten problems share 12 Lean slots and 30 model requests</summary>

Each problem adds three slots to the [Lean scheduler](src/harness/src/swarm/latex/mod.rs), up to 12 per container to limit memory use. A slot holds one active job, including time spent waiting for Flash. Ten questions can start together with two slots free for readers or independent lemmas. Finished questions release their slots.

The controller lets proof search, writing and review overlap by allowing `min(3 × questions, 32)` simultaneous requests per container. Both workflows and both providers share this limit.

</details>

## Files in `/data/output`

After the container exits, `run.sh` copies the output to `results/eureka/`, retrieves `stdout.log` and `stderr.log`, writes `run-metadata.json` and terminates the instance. Submitted papers have a top-level `<id>.tex` and `<id>.pdf`. The first reviewed paper over 20 pages goes in `full/<id>.pdf` as a supplement.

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

The [launcher](entrypoint.sh) removes credentials from the environment before starting workers. Rust handles [worker isolation](src/harness/src/bin/confine.rs) and [token accounting](src/harness/src/responses/tokens.rs).

The [Dockerfile](Dockerfile) builds the Rust binaries, installs Lean 4.35.0 and Beam, and caches the TeX bundle. It takes `/project/.lake/packages` from a pinned [Infinilean snapshot](https://hub.docker.com/r/debganguly/infinilean/tags) for [TauCeti v4.35.0+patch1](https://github.com/TauCetiProject/TauCeti/tree/040e460d13a512f97280ca701265d75f71114490). Eureka checks package origins and revisions against the [Lake manifest](src/examples/tauceti/lake-manifest.json). [src/REVISION](src/REVISION) records the source commit.

<details>
<summary>Check the image offline</summary>

Run the [container tests](src/harness/tests/first_proof_container.py) from the submission root after building the image locally. They exercise Lean, Comparator and worker isolation without provider credentials.

```sh
sudo docker run --rm --network none -e API_KEY=canary-key \
  -v "$PWD/src/harness/tests:/tests:ro" --entrypoint python3 submitter-run \
  -I /tests/first_proof_container.py
```

</details>

This export of Eureka is licensed under [Apache-2.0](LICENSE). The bundled [workflow material](src/harness/workflows/LICENSE), [audit probes](src/detector/probes/vendor/LICENSE) and [Codex code](src/third_party/codex/NOTICE) retain their own licenses and notices.
