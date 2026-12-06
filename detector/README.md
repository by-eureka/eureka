# Eureka detector

Use the detector to check a saved swarm run against its pinned plan, Lean toolchain and libraries. It builds the selected modules, replays their compiled objects in a fresh offline sandbox and records which advertised claims have a current source review.

From the repository root, run `scripts/build.sh --detector` and source `scripts/env.sh`. For an existing run of the mathematics example:

~~~bash
"$DETECTOR" audit --repo . --plan examples/math-swarm/plan.json \
  --run runs/endomaps --packages runs/empty-packages --task common \
  --decision examples/math-swarm/review/decision.json --output runs/common-release
~~~

Read `audit.json` for the kernel result and the verdict for each claim. Add `--require-reviews` to require a faithful verdict for every selected claim. The [operator guide](../docs/swarm.md#check-a-statement-against-its-source) covers blind read-back, conditional drafts and comparing releases.

The harness builds and runs independently. Its existing audit, review export and source-assessment commands invoke the sibling `eureka-detector` executable. Set `EUREKA_DETECTOR` to use a detector installed elsewhere.

[Probe provenance and license](probes/vendor/README.md) · [PETSc validation results](validation/eureka-checks.json)
