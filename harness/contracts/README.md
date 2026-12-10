# Harness consumer contracts

[Workflow contract v1](v1/workflows.json) describes the CLI workflow names and the successful outcomes each permits. A proof workflow operates on a trusted statement. A draft proposes source for review. A write-up proposes a natural-language proof in `Writeup.tex` of the problem in `Problem.tex`. An inspection reads the supplied source. A run may also end without a successful outcome.

The provider test compares every entry with the CLI enum and the policies the controller uses. Consumers can qualify a specific harness revision by reading the contract from that checkout. Renaming or removing a supported workflow or changing what counts as verified requires coordinated consumer tests before release.

## Restart from a saved run

The controller writes `workflow.json` in the pool with the selected workflow, the task sent to the lead and the resolved project-relative primary proof path. Restart reuses this path unless the operator supplies `--target`. For older receipts without a target, the controller uses the first proof-manifest entry or `Proofs/Solution.lean`. [Run workflow settings schema](v1/run-workflow.schema.json)

## Interpret a controller exit

Read the numeric status after the controller process closes. A completed run produced a verified proof or a finished report. An unfinished run may still have a saved candidate. A failed launch can return before creating any run files. Help and version print to stdout and exit successfully. [CLI exit codes](v1/cli-exit.json)

## Read an agent attempt

Each agent saves a `result.json` under `attempts/<id>/` and emits an `attempt_end` trace event with the same fields. Match the event's `attempt` to the result's `id`. Consumers can ignore additional fields. The [v1 attempt result schema](v1/attempt-result.schema.json) describes both records.

Only `verified` means the independent verifier accepted the candidate. A `reported` lead or a `finished` helper can return source for review. A `rejected` candidate failed verification. A `failed` attempt encountered an operational error. A `not_submitted` attempt ended without a verdict on the proof. `candidate` can be null. When present, it points to a saved file for one proof source or a directory for a multi-file project.

A `cleanup_failed` receipt means Docker could still write to the attempt. The controller retains the worktree at `root`, records the Docker `error` and usage, and leaves `candidate` null. Older controllers recorded only `status`, `root` and `error` for this failure.

## Reverify a saved candidate

`--verify-only` reads the saved file or the directory containing every declared proof file. Once independent verification runs, `attempts/reverification/result.json` contains the status, diagnostic and path to the saved candidate. A verified candidate has a null diagnostic and can be published. A rejected proof and an operational failure both keep their sources and diagnostic. If a required file is missing, the command stops before verification and produces no result. [Reverification result schema](v1/reverification-result.schema.json)

## Read a Lean command batch

The `lean_check` tool returns a JSON array in request order. Each item contains the command and either its Lean verdict and messages, raw tool text, or a shortened preview. A shortened item carries `truncated: true`. It keeps its Lean verdict when Beam supplied one. An invalid batch or an MCP transport error produces a tool error. The agent can submit up to 32 commands in one call. [Lean check result schema](v1/lean-check-result.schema.json)

The native Lean 4.35 CI job saves the tool event from its oversized batch as the downloadable `native-lean-check` artifact. It contains one JSONL record for replay in trace readers.

## Replay a proof edit

The multi-file patch example records a tool call, the proof sources before and after, and the summary shown by trace readers. Update headers carry the full relative path, including spaces. The line endings in the patch can differ from the ones in the proof files. Only a successful tool call changes the candidate. [Patch trace example](v1/patch-trace.json)

## Group tool calls in a partial trace

Each `tool_start` and `tool` record carries the model turn that issued the call. Match the records by `attempt` and `call_id`. Use the recorded `turn` even when the current page omits the model event. Older tool records can use the preceding model turn for that attempt when it is available. [Selected records from a two-turn run](v1/tool-turns.jsonl)

## Recover a model stream

The controller uses server-sent events from `POST /responses`. The [terminal event examples](v1/model-stream.json) give the expected action for each wire shape. A token limit lets the agent continue with the items it received. A context limit sends the conversation through compaction. A transient failure retries the same request and discards the failed attempt’s items. The raw stream capture keeps each attempt under its own `try` number.

A tool call with an explicit status must be `completed` before the agent can execute or replay it. Gateways that omit the item status can signal completion with `response.output_item.done`.

## Show a live provider retry

The controller appends every HTTP try for one model request to the same stream capture. The integer `try` starts at 1. When a new try starts, clear the previous preview, even if the new response has no text yet. The JSON string in each `sse` record’s `data` field carries the provider event. Older captures without try numbers can be read as one stream. [Example capture after a dropped connection](v1/retried-stream.jsonl)
