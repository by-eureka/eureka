# Eureka for First Proof Batch 4

One container answers all problems in `/data/input/input.json`. It looks for Lean proofs and, next to them, for whole articles in plain language that eight quick referees, three thorough ones and two critics have to accept. A problem without an accepted answer gets "No solution claimed."

~~~bash
docker build -t submitter-run .
docker run --rm -v "$PWD/input.json:/data/input/input.json:ro" -v "$PWD/output:/data/output" \
  --env-file secrets.env submitter-run
~~~

`secrets.env` needs one line, `API_KEY=...`, with an OpenRouter key.

## Models

Two open-weight models are called, and no other, not even as a fallback. The first one does every step but the last: definition notes, choosing papers, translation to Lean, planning, proving, articles, notes on failed articles, refereeing, critics and repairs. The second one reads an article without a Lean proof last and can only turn it down.

| Role | Model | Weights | Provider | Model identifier in the API call |
| --- | --- | --- | --- | --- |
| every step but the last | DeepSeek-V4.1-Flash-1214 | https://huggingface.co/deepseek-ai/DeepSeek-V4.1-Flash-1214 | OpenRouter, host `PROVIDER`, fallbacks off | `deepseek/deepseek-v4.1-flash-1214` |
| last reader | GLM-5.3-Flash | https://huggingface.co/zai-org/GLM-5.3-Flash | OpenRouter, host `SECOND_PROVIDER` | `z-ai/glm-5.3-flash` |

The weights of both are under the MIT license and are not fine-tuned.

Lean 4 with Mathlib checks the formal proofs. That needs no model.

The container talks to two hosts: the model provider and `export.arxiv.org`, from where it reads papers with theorems that an article may cite, at most one request every three seconds. It finds them in a local index of arXiv titles and abstracts, which the build makes from a public dump. If the build cannot download the dump, it goes on without the index. The first lines of `run.log` then say so, and the search asks arXiv itself, which finds less. The proof search and the authors do not wait for arXiv. No article is accepted before the search for papers is over, because a paper can show that a definition note is wrong. If arXiv is slow or down, that wait ends two hours after the start.

## Output

| File in `/data/output` | Content |
| --- | --- |
| `<id>.tex` | the answer, at most 20 pages |
| `tokens.jsonl` | one line per model call: step, model, provider, input, cached, output and reasoning tokens |
| `progress.json` | rewritten every minute |
| `run.log` | what happened when |

The run stops by itself after 23.5 hours. [docs/first-proof.md](docs/first-proof.md) explains the design and how model-written code is isolated.
