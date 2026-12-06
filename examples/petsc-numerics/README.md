# PETSc solver models and Runge–Kutta tableaux

The solver plan assigns 42 routines across KSP, SNES and TS. The source ranges cover 5,364 distinct lines in 40 C files. Each worker formalizes a selected recurrence, branch or witness and records its assumptions. The separate tableau campaign gives workers a shared algebraic lemma and contracts for 12 registered methods. Both plans pin PETSc v3.26.1 at `6a416413e7b2a40f0a13d928bcbb657bfe50a5b0`. [Solver plan](solvers.json) · [Tableau plan](tableaux.json) · [Pinned PETSc source](https://github.com/petsc/petsc/tree/6a416413e7b2a40f0a13d928bcbb657bfe50a5b0)

| Evidence | Scope |
| --- | --- |
| Solver drafts | Each saved module contains a proposition selected by a worker. Independent kernel replay checks the proposition in that model. Correspondence to the C routine needs source review. [Models](models) · [Replay results and usage](solvers-results.json) |
| 13 comparator-verified tasks | The shared lemma and the 12 methods cover 45 named theorems. The original 13 candidate files each passed a fresh comparator replay against the operator's contracts. [Accepted proofs](verified/Proofs/Accepted) · [Run totals](tableaux-results.json) |
| Coefficient capture | `TSRKGetTableau` supplies the binary64 entries of each tableau. The capture program converts them to exact integer numerators over a common power of two. Recapturing all 12 reproduced the contract files byte for byte. [Capture program](capture.c) · [Contracts](tableaux) |
| Execution | 32 fixed-step integrations of polynomial right-hand sides used the public PETSc API. The maximum absolute difference from the rounded reference was 3.33 × 10⁻¹⁶. [Program](steps.c) · [Measurements](steps.csv) |

The 42 solver modules passed kernel replay after 85 attempts. Two resumed directly from their saved draft in the final repair rounds. QMRCGS had imported Mathlib in a Core project. Giving its next worker the old draft as text let it start from a working template and prove a scalar recurrence using integers. The index also preserved 41 source-linked observations for review. [Worker findings](findings.json)

Fourteen of the twenty primary and embedded weight vectors sum to a value different from one when interpreted as exact dyadics. For `3bs`, the primary sum is exactly `1 − 2⁻⁵⁴`. In the measured constant-derivative step, PETSc returned `1`. The contracts check 68 moment conditions through order three, using an absolute tolerance of `2⁻⁴⁰`. Higher-order methods also stop at degree three in these formal checks. [Shared definitions](Tableau.lean) · [3bs coefficients](tableaux/3bs.lean)

The source reviewer used exact-equality language about the primary moments. A follow-up worker reused the original algebra and 3bs modules and proved the exact shortfall against a new contract. Its candidate passed a fresh comparator replay. The source review and that checked arithmetic are both available for inspection. [Follow-up plan](weights.json) · [Proof](verified/Proofs/Accepted/rk-3bs-weights.lean)

For the revision experiment we changed the shared tolerance from `2⁻⁴⁰` to `2⁻³⁹` in a private copy. All 13 tasks reopened and passed the comparator under the revised plan. The four theorem names for `3bs` stayed the same. Its previous blind read-back became stale because the elaborated statement uses the modified predicate. The saved source judgment describes the original contract. Its reader and reviewer ran in separate sessions of the same model. [Review evidence](review-3bs) · [Revision results](revision-results.json)

## Reproduce

Use a dev checkout with the runtime prepared and the pinned PETSc commit available. Repeat the worker command with the same run directory to resume.

~~~bash
scripts/build.sh --detector
source scripts/env.sh
mkdir -p runs/empty-packages
git clone --depth 1 --branch v3.26.1 https://github.com/petsc/petsc.git runs/petsc
"$HARNESS" swarm --repo runs/petsc --plan examples/petsc-numerics/solvers.json \
  --run runs/solvers --packages runs/empty-packages --image "$BEAM_IMAGE" --jobs 4 --logprobs=false
"$DETECTOR" review --repo runs/petsc --plan examples/petsc-numerics/solvers.json \
  --run runs/solvers --output runs/solver-review --check-models --jobs 4
~~~

For the contracts, substitute `tableaux.json` and a fresh run directory. To repeat the measurements with a real, double-precision build, point `PKG_CONFIG_PATH` and the runtime library path at that build. These commands were exercised on the single-process build.

~~~bash
cd examples/petsc-numerics
cc steps.c $(pkg-config --cflags --libs PETSc) -lm -o /tmp/eureka-steps
cc capture.c $(pkg-config --cflags --libs PETSc) -lm -o /tmp/eureka-capture
/tmp/eureka-steps 1fe 2a 2b 3 3bs 4 5f 5dp 5bs 6vr 7vr 8vr | diff - steps.csv
for f in tableaux/*.lean; do
  method=$(basename "$f" .lean)
  /tmp/eureka-capture "$method" | diff - "$f"
done
~~~
