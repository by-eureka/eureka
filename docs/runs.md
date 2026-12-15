# Run a proof and read the results

## Start a proof run

Start on a Linux host with the [dev runtime and prepared packages](../harness/deploy/README.md#setup). The [core project](../examples/core) already has two arithmetic goals with proof holes. A model run uses your provider account.

From the repository root, start a background run in a **new** output directory. This example uses the wrapper's default DeepSeek endpoint and explicitly allows replies without token log probabilities.

~~~bash
MODEL=deepseek-flash LOGPROBS=false scripts/run.sh examples/core runs/first-proof
~~~

Enter the key at the hidden prompt. The wrapper prints the process ID and log path. Watch the result with `tail -f runs/first-proof/run.log`. A `VERIFIED` line gives the accepted proof's path. The template stays available for further attempts.

### Use another provider

Set `BASE_URL` to the provider's final API base and `MODEL` to its served model identifier. The controller sends requests to `<BASE_URL>/responses` and needs streamed tool calls. For a provider that serves only Chat Completions, such as most open-weight models on Amazon Bedrock's OpenAI-compatible endpoint (`https://bedrock-mantle.<region>.api.aws/v1`), pass `--wire-api chat`: requests then go to `<BASE_URL>/chat/completions`, and the trace, captures and usage read the same as with the Responses API. Reasoning text is kept in the trace but not sent back to the model, because chat messages have no standard field for it. A numeric `--effort`, such as `60` for a server that takes an effort budget, is sent as a number, and `--effort ''` sends none. Models that Amazon Bedrock serves only through its Converse API, such as Claude, GPT and Grok, need `--wire-api converse --logprobs=false` with `BASE_URL=https://bedrock-runtime.<region>.amazonaws.com`: requests go to `<BASE_URL>/model/<MODEL>/converse`, and reasoning blocks go back to the model unchanged, as Claude requires during tool use. `API_KEY_FILE` reads a key from a private file. For gateways that require a custom header, see [gateway authentication](../harness/deploy/README.md#litellm-and-tapis-authentication).

| Setting | When to use it |
| --- | --- |
| `LOGPROBS=false` | Allow responses without scored output tokens. The wrapper normally requires them. |
| `MAX_TURNS` | Bound the number of turns. Context compaction preserves files, task instructions and a handoff, without resetting the turn limit. |
| `MAX_OUTPUT_TOKENS` | Set the per-response allowance, including reasoning. Input plus output must fit the server's context window. A response cut off at this limit before any tool call is redone with twice the allowance, up to 4 times this value, and the attempt keeps the raised allowance. If the server rejects a raised allowance, the attempt backs off. |
| `RETRIEVAL=1` | Use an already configured [retrieval service](../tools/retrieval/README.md) on its internal network. |

For wrapper defaults see [run.sh](../scripts/run.sh). For the complete controller options, run `harness/target/debug/harness --help` after building.

When inspecting a `lean_check` tool event, read the JSON array in command order. Each completed Lean check has its own success flag and messages. A reply over 64 KiB shortens the largest entries and marks them with `truncated: true`. A long diagnostic may appear as a text preview. Run the relevant command on its own for more detail.

## Watch a run

Install the optional dashboard dependency in a Python environment and run:

~~~bash
python3 -m pip install -r harness/requirements.txt
scripts/watch.sh runs/first-proof
~~~

Watch turns, tokens and tool errors per agent. `verified` means the verifier accepted a proof. `finished` can mean a helper handed work back to its lead. `not_submitted` means that agent stopped before submission. Ctrl+C closes the monitor. For a snapshot without the dashboard dependency, run `python3 harness/trace_report.py runs/first-proof/trace.jsonl --json`.

## Stop and continue

~~~bash
scripts/stop.sh runs/first-proof
MODEL=deepseek-flash LOGPROBS=false scripts/restart.sh runs/first-proof runs/continued
~~~

Let the controller finish saving before restarting. The new run starts a fresh conversation from the saved candidate, handoff and verifier feedback. Reuse the model, runtime and authentication settings from the first run. The default attempt is `attempt-000001`. Pass another attempt ID as the third argument to `restart.sh`. To start directly from a proof, pass `--seed` to `scripts/run.sh`.

Restart uses the primary proof path from the saved run. If an older run used a custom target, pass the original `--target` when restarting it.

The controller exits with status 0 for a verified proof or completed report. Invalid arguments and controller errors exit with status 1 and print a diagnostic to stderr. If a run starts and no lead completes the workflow, it exits with status 2. Each saved candidate stays in the run store. A disprove run also removes the temporary copy of the project it used to check the negated theorem.

If startup fails, check `run.log` for the rejected input. The controller names the selected Docker image, Tapis backend, seed, Beam skill or MCP configuration and includes the underlying error. Correct the input and start again with a fresh output directory.

## Verify a saved candidate

Find the attempt under `runs/first-proof/store/pool-*/attempts/`. Set `candidate` to the path to its `candidate.lean`, or its `candidate/` directory for a multi-file attempt. Use the original template and a fresh output directory:

~~~bash
scripts/reverify.sh examples/core "$candidate" runs/recheck
~~~

Read `verification.txt` beside the saved candidate to see each verification round. If the verifier fails to run, the harness makes one more attempt with the same saved files in a fresh workspace. A rejected proof stops immediately. The result is `verified` only when the comparator accepts the proof.

If a controller reports `invalid result store` after you restore a published result, check the proof modules and their project dependencies against the backup. Each proof module must fit the original per-file limit, and the modules plus the original dependencies must fit the source byte limit. Restore the original files before retrying.

Reverification runs independently of the model. Look for `VERIFIED` and the publication path. For a runnable example with a known-good candidate, see the [quick start](../README.md#quick-start).

If the controller cannot save `reverification/result.json`, it exits with the receipt path and the verifier's verdict. The saved candidate and `reverification/verification.txt` are available for diagnosis.

## Inspect saved requests and scores

`run.log` records controller output. `trace.jsonl` records events. The wrapper captures request and response bodies, streamed events and provider-returned reasoning under the attempt directory. These can contain private prompts, project source and model output. Review them before sharing.

When an attempt fails during multiple steps, check `detail` in the attempt's `result.json`. It keeps the lead's failure alongside errors from joining helpers or saving the candidate.

If multiple leads return controller errors, `run.log` includes each diagnostic and any failure from the final sandbox cleanup.

If writing the verification report fails, the attempt diagnostic includes the report path and the verifier output. The final usage event in the trace still records completed work when sandbox cleanup fails.

To rescore text with a compatible vLLM server, set `BASE_URL`, `MODEL` and the appropriate credentials, then run `python3 scripts/score-logprobs.py rendered.txt --output scores.json`. Supply the full rendered prompt and answer. `--continuation` appends a separate answer file and `--token-ids` accepts exact token IDs. The script adds no chat template. New scores depend on that input and model. See [the scoring script](../scripts/score-logprobs.py) for its options.
