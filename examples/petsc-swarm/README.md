# PETSc time-step adaptation trial

The main plan assigned 2,230 distinct C source lines across eight files in PETSc v3.26.1. That includes all six time-step controllers, their common interface and the time-history implementation. The line count measures the input provided to workers. The checked contracts cover the specific properties below. [Pinned PETSc source](https://github.com/petsc/petsc/tree/6a416413e7b2a40f0a13d928bcbb657bfe50a5b0/src/ts/adapt)

| Run | Tasks | Outcome | Model attempts | Peer messages |
| --- | ---: | --- | ---: | ---: |
| [Controller and dispatcher plan](plan.json) | 11 | 9 Lean proposals and 2 verified proof tasks | 20 | 15 |
| [Step-limit follow-up](limits-plan.json) | 2 | 2 verified proof tasks | 3 | 3 |

The live trial used DeepSeek Flash, the dev Docker runtime and Lean 4.35.0. Five workers ran concurrently in the main run. Ten attempts reached a turn limit. Resuming reused completed evidence and seeded unfinished tasks from their saved source. Across both runs the harness recorded 14,160,889 input tokens, including 13,653,504 cached tokens, and 442,726 output tokens. The nine proposal tasks modeled selected acceptance rules, CFL clipping, DSP rollback, history differences, the no-adapt controller, configuration, dispatch and stage rejection. Their source correspondence remains a review task.

## Findings checked against the public API

| Observation | Lean evidence | Observation on PETSc v3.26.1 |
| --- | --- | --- |
| A rejected step-limit update can change what the getter returns. The setter checks each argument, stores the proposed fields, then checks the ordering. The settings worker flagged this during the initial run. | The follow-up proved `StepLimits.rejectedMin`. A second worker imported it to prove `StepLimits.getterWitness`. [Parent proof](verified/Proofs/Accepted/limits.lean) · [Dependent proof](verified/ObserveLimits.lean) | Starting from `[1, 4]`, setting the minimum to `5` while retaining the maximum returned `PETSC_ERR_ARG_OUTOFRANGE`. A caller handling that error then read back `[5, 4]`. [Setter and getter](https://github.com/petsc/petsc/blob/6a416413e7b2a40f0a13d928bcbb657bfe50a5b0/src/ts/adapt/interface/tsadapt.c#L693-L734) |
| Final-time matching can raise a CFL controller proposal. The last matching guard can overwrite an earlier half-step assignment. | `MatchStep.aboveCfl` and `MatchStep.bothGuards` cover an accepted step, default match factors, no cache replacement, and an unclipped CFL proposal with unit safety and method coefficient. The model counts exact ticks and half-ticks. [Proof](verified/MatchStep.lean) | With CFL time `200` and a remaining gap of `201`, STEPOVER returned `200` and MATCHSTEP returned `201`. The CFL controller requires always-accept mode. [Controller](https://github.com/petsc/petsc/blob/6a416413e7b2a40f0a13d928bcbb657bfe50a5b0/src/ts/adapt/impls/cfl/adaptcfl.c#L10-L37) · [Dispatcher](https://github.com/petsc/petsc/blob/6a416413e7b2a40f0a13d928bcbb657bfe50a5b0/src/ts/adapt/interface/tsadapt.c#L1004-L1023) |
| At the end of a nonempty time history, both traversal directions can produce an accepted zero proposal. | `History.terminal` checks the two index formulas at the boundary using integer-valued times. [Proof](verified/History.lean) | With history `[0, 1]`, the public dispatcher returned an accepted next step of zero in both directions. This probe stops after the proposal and makes no claim about a complete solver run. [History differences](https://github.com/petsc/petsc/blob/6a416413e7b2a40f0a13d928bcbb657bfe50a5b0/src/ts/interface/tshistory.c#L61-L74) |

The five named theorems were checked against the original Lean contracts using the bundled comparator. The C probe tests those concrete cases in a single-process, double-precision build. The models abstract PETSc's floating-point arithmetic, callbacks, MPI and time integration outside the cited paths. None of the three observations establishes an upstream defect classification.

## Reproduce the trial

Run the [repository swarm example](../../README.md#run-a-repository-swarm). To run the follow-up, change `--plan` to `examples/petsc-swarm/limits-plan.json` and choose a fresh `--run` directory. The follow-up plan pins the same commit and records the two obligations derived from the settings worker's observation.

To reproduce the C observations, point pkg-config at a build of the pinned PETSc revision. The commands below use an in-place shared-library build on Linux. Use the MPI C compiler matching your build if MPI is enabled.

~~~bash
export PKG_CONFIG_PATH="$PETSC_DIR/$PETSC_ARCH/lib/pkgconfig"
build_dir=$(mktemp -d)
cc examples/petsc-swarm/check.c $(pkg-config --cflags --libs PETSc) \
  -Wl,-rpath,"$PETSC_DIR/$PETSC_ARCH/lib" -o "$build_dir/check"
"$build_dir/check"
~~~

The probe exits successfully after checking the values and error code. Each independently accepted proof is also saved under `verified/`. Use the corresponding attempt template with [the model-free verifier](../../docs/swarm.md#follow-and-resume-a-run).
