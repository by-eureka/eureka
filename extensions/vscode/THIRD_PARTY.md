# Reused frontend logic

The trace adapter in `src/trace.ts` ports the following code from
[by-eureka/eureka-web](https://github.com/by-eureka/eureka-web), commit
`f3aea3c707503cbe559dbdf24163017e065d7723`:

- `worker.py`: `normalize_event`, `tool_summary`, `turn_reasoning`,
  `note_event`, and `stream_activity`.
- `site/src/app/routes/Job.svelte`: grouping model turns and matching tool
  calls, including collapsed `wait_subagents` polls.

Complete-line tailing and file replacement detection follow
`harness/trace_report.py` in this repository. The extension keeps the web
frontend's distinction between an independently verified proof, a report,
and an unfinished candidate. It also handles reasoning summaries and uses
request/response paths recorded in events, rather than assuming turn numbers
remain equal to request numbers after compaction.

The user requested reuse of their frontend. No third-party license file was
present in that reference checkout. The extension package is marked
`UNLICENSED`; choose the project's distribution license before a public release.

The workflow guides remain in the separately installed harness and retain the
MIT attribution in `harness/workflows/LICENSE`. The VSIX contains no harness,
Lean SDK, model, runtime image, or frontend account/service code.

Bounded inline source comparisons use `diff` (jsdiff), under its BSD-3-Clause
license. The production dependency and its LICENSE file are included in the VSIX.
