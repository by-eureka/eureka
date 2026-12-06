# Harness consumer contracts

[Workflow contract v1](v1/workflows.json) describes the CLI workflow names and the successful outcomes each permits. A proof workflow operates on a trusted statement. A draft proposes source for review. An inspection reads the supplied source. A run may also end without a successful outcome.

The provider test compares every entry with the CLI enum and the policies the controller uses. Consumers can qualify a specific harness revision by reading the contract from that checkout. Renaming or removing a supported workflow or changing what counts as verified requires coordinated consumer tests before release.

## Read an agent attempt

Each agent saves a `result.json` under `attempts/<id>/` and emits an `attempt_end` trace event with the same fields. Match the event's `attempt` to the result's `id`. Consumers can ignore additional fields. The [v1 attempt result schema](v1/attempt-result.schema.json) describes both records.

Only `verified` means the independent verifier accepted the candidate. A `reported` lead or a `finished` helper can return source for review. A `rejected` candidate failed verification. A `failed` attempt encountered an operational error. A `not_submitted` attempt ended without a verdict on the proof. `candidate` can be null. When present, it points to a saved file for one proof source or a directory for a multi-file project.

A `cleanup_failed` receipt means Docker could still write to the attempt. The controller retains the worktree at `root`, records the Docker `error` and usage, and leaves `candidate` null. Older controllers recorded only `status`, `root` and `error` for this failure.

## Reverify a saved candidate

`--verify-only` reads the saved file or the directory containing every declared proof file. Once independent verification runs, `attempts/reverification/result.json` contains the status, diagnostic and path to the saved candidate. A verified candidate has a null diagnostic and can be published. A rejected proof and an operational failure both keep their sources and diagnostic. If a required file is missing, the command stops before verification and produces no result. [Reverification result schema](v1/reverification-result.schema.json)
