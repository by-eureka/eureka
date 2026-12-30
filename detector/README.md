# Eureka detector

Use the detector to check a saved swarm run against its pinned plan, Lean toolchain and libraries. It builds the selected modules, replays their compiled objects in a fresh offline sandbox and records which advertised claims have a current source review.

From the repository root, run `scripts/build.sh --detector` and source `scripts/env.sh`. Replace the uppercase values with those of your run.

~~~bash
"$DETECTOR" audit --repo REPO --plan PLAN --run RUN \
  --packages "$PACKAGES" --task TASK --decision DECISION.json --output runs/release
~~~

Read `audit.json` for the kernel result and the verdict for each claim. Add `--require-reviews` to require a faithful verdict for every selected claim. The [operator guide](../docs/swarm.md#check-a-statement-against-its-source) covers blind read-back, conditional drafts and comparing releases.

The harness builds and runs independently. Its existing audit, review export and source-assessment commands invoke the sibling `eureka-detector` executable. Set `EUREKA_DETECTOR` to use a detector installed elsewhere.

[Probe provenance and license](probes/vendor/README.md)
