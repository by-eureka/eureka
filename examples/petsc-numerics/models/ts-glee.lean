/-
  A short Lean model of the *order-selection* and *stage/interpolation* arithmetic of
  `TSEvaluateStep_GLEE` in PETSc's GLEE time integrator
  (`src/ts/impls/glee/glee.c`, lines 433-493, commit 6a416413e7).

  Mapping to the C source (all line numbers are the pinned ones):

  * `h` selection (lines 443-453, `switch (glee->status)`): fixed here by taking
    `h` as an explicit argument; the model covers the `TS_STEP_INCOMPLETE` /
    `TS_STEP_PENDING` case `h = ts->time_step` (line 446).  The
    `TS_STEP_COMPLETE` case is discussed in the report.
  * stage value (lines 461-467, `VecMAXPY(Y[i], r, wr, glee->X)` and
    `VecMAXPY(Y[i], s, ws, YdotStage)` with `ws[j] = h * B[i*s+j]`):
    specialised to a single stage and a single output row, `r = s = 1`:
    `Y = V*X + h*(B*YdotStage)` — `stageValue`.
  * primary interpolation (lines 468-470, `wr[j] = F[j]`, `VecMAXPY(X, r, wr, Y)`):
    `X = F * Y` — first branch.
  * embedded interpolation (lines 483-485, `wr[j] = Fembed[j]`): `X = Fembed * Y`.
  * order selection (line 455 `if (order == tab->order)`, line 474
    `else if (order == tab->order - 1)`, lines 490-491 `PetscCheck` /
    `*done = PETSC_FALSE`) — `TSEvaluateStep_GLEE` below, with `order : Int` so
    that `tab.order - 1` behaves like the `PetscInt` subtraction and not like
    truncated `Nat` subtraction.
  * `done` flag: line 472 returns without touching `*done` (`doneVal = none`),
    line 487 sets `*done = PETSC_TRUE` (`doneVal = some true`), line 491 sets
    `*done = PETSC_FALSE` (`doneVal = some false`).

  Interpretations chosen (repeated in the report):
  * only the `TS_STEP_INCOMPLETE` path of the first branch is modelled; the
    `else VecCopy(ts->vec_sol, X)` path (line 471) is a plain copy and is not
    an interpolation formula;
  * `*done = PETSC_FALSE` (line 491) is modelled as leaving `X` untouched
    (`out = none`): the C code does not write `X` on that path;
  * the unsupported-order path can still error out at line 490 when `done` is
    `NULL`; the model assumes a non-`NULL` `done`.
-/
namespace Swarm

/-- Tableau data used by `TSEvaluateStep_GLEE`, restricted to one stage and one
output row (`r = s = 1`).  `order` is `tab->order`; `V` is `V[0]`; `B` is `B[0]`;
`F` is `F[0]` (primary weights, line 469) and `Fembed` is `Fembed[0]`
(embedded weights, line 484). -/
structure Tableau where
  order : Int
  V : Rat
  B : Rat
  F : Rat
  Fembed : Rat

/-- Value of the single stage rebuilt at lines 461-467 (also 476-482) in the
`r = s = 1` case: `Y = V*X + h*(B*YdotStage)`. -/
def stageValue (tab : Tableau) (x h yd : Rat) : Rat := tab.V * x + h * (tab.B * yd)

/-- Outcome of `TSEvaluateStep_GLEE`: the value written into `X` (`none` when `X`
is not written) and the value written into `*done` (`none` when `*done` is left
untouched, as on the early return at line 472). -/
structure EvalResult where
  out : Option Rat
  doneVal : Option Bool

/-- `TSEvaluateStep_GLEE` (lines 455-492) for a single-stage tableau on an
incomplete step. -/
def TSEvaluateStep_GLEE (tab : Tableau) (order : Int) (x h yd : Rat) : EvalResult :=
  if order = tab.order then
    { out := some (tab.F * stageValue tab x h yd), doneVal := none }
  else if order = tab.order - 1 then
    { out := some (tab.Fembed * stageValue tab x h yd), doneVal := some true }
  else
    { out := none, doneVal := some false }

/-! ### The three branches of the order-selection `if` chain -/

/-- Lines 455-472: at the tableau order the primary weights `F` are used and
`*done` is never written. -/
theorem step_primary (tab : Tableau) (x h yd : Rat) :
    TSEvaluateStep_GLEE tab tab.order x h yd
      = { out := some (tab.F * stageValue tab x h yd), doneVal := none } := by
  simp [TSEvaluateStep_GLEE]

/-- Lines 474-488: at order `tab.order - 1` the embedded weights `Fembed` are
used and `*done` is set to `PETSC_TRUE`. -/
theorem step_embedded (tab : Tableau) {order : Int} (hord : order = tab.order - 1)
    (x h yd : Rat) :
    TSEvaluateStep_GLEE tab order x h yd
      = { out := some (tab.Fembed * stageValue tab x h yd), doneVal := some true } := by
  have hlt : ¬ (tab.order - 1 = tab.order) := by omega
  subst hord
  simp [TSEvaluateStep_GLEE, hlt]

/-- Lines 490-491: any other order writes no output and sets `*done` to
`PETSC_FALSE`. -/
theorem step_unsupported (tab : Tableau) {order : Int} (hne1 : ¬ (order = tab.order))
    (hne2 : ¬ (order = tab.order - 1)) (x h yd : Rat) :
    TSEvaluateStep_GLEE tab order x h yd = { out := none, doneVal := some false } := by
  simp [TSEvaluateStep_GLEE, hne1, hne2]

/-! ### An explicit admissible tableau and its numerical evaluation -/

/-- Explicit admissible input: order 2, one stage, `V = B = F = 1` and embedded
weight `Fembed = 1/2` (the classic weight-doubling pattern `1` vs `1/2`). -/
def demo : Tableau := { order := 2, V := 1, B := 1, F := 1, Fembed := 1 / 2 }

/-- Stage value of `demo`: `V = B = 1` gives `Y = X + h*YdotStage`. -/
theorem demo_stage (x h yd : Rat) : stageValue demo x h yd = x + h * yd := by
  simp [stageValue, demo, Rat.one_mul]

/-- Full-order evaluation of `demo` (lines 461-470): `X_new = X + h*YdotStage`,
and `*done` is untouched. -/
theorem demo_primary (x h yd : Rat) :
    TSEvaluateStep_GLEE demo 2 x h yd = { out := some (x + h * yd), doneVal := none } := by
  simp [TSEvaluateStep_GLEE, demo, stageValue]

/-- Reduced-order evaluation of `demo` (lines 476-487): the stage value is scaled
by the embedded weight `1/2` and `*done` becomes `PETSC_TRUE`. -/
theorem demo_embedded (x h yd : Rat) :
    TSEvaluateStep_GLEE demo 1 x h yd
      = { out := some ((1 / 2) * (x + h * yd)), doneVal := some true } := by
  have hord : (1 : Int) = demo.order - 1 := by decide
  rw [step_embedded demo hord x h yd, demo_stage]
  simp [demo]

/-- Evaluation of `demo` at any other order (lines 490-491). -/
theorem demo_unsupported {order : Int} (h2 : ¬ (order = 2)) (h1 : ¬ (order = 1))
    (x h yd : Rat) :
    TSEvaluateStep_GLEE demo order x h yd = { out := none, doneVal := some false } :=
  step_unsupported demo h2 h1 x h yd

/-! ### The interpolation / error-estimate algebra -/

/-- The difference of the two interpolants factorises through the weight
difference: this is the quantity a step-doubling error estimate of GLEE would
use for two evaluations at orders `tab.order` and `tab.order - 1`. -/
theorem out_difference (tab : Tableau) (x h yd : Rat) :
    tab.F * stageValue tab x h yd - tab.Fembed * stageValue tab x h yd
      = (tab.F - tab.Fembed) * stageValue tab x h yd := by
  rw [Rat.sub_eq_add_neg, Rat.sub_eq_add_neg, Rat.add_mul, Rat.neg_mul]

/-- Family of admissible inputs: whenever the primary and embedded weight rows
agree, the two interpolants agree, so the error estimate vanishes. -/
theorem error_estimate_vanishes (tab : Tableau) (hFF : tab.F = tab.Fembed) (x h yd : Rat) :
    tab.F * stageValue tab x h yd = tab.Fembed * stageValue tab x h yd := by
  rw [hFF]

/-! ### Packaged claim -/

/-- **Main checked claim** for `TSEvaluateStep_GLEE`: the order-selection formula
(which weight row and which `done` value each order gets) together with the
numerical evaluation of the explicit admissible input `demo` (`order = 2`,
`V = B = F = 1`, `Fembed = 1/2`, initial value `1`, step `h = 1`, stage
derivative `1`) and the vanishing of the embedded error estimate when the two
weight rows coincide. -/
theorem proposal :
    -- (1) full order: primary weights, `*done` untouched
    (∀ (tab : Tableau) (x h yd : Rat),
        TSEvaluateStep_GLEE tab tab.order x h yd
          = { out := some (tab.F * stageValue tab x h yd), doneVal := none }) ∧
    -- (2) reduced order: embedded weights, `*done = PETSC_TRUE`
    (∀ (tab : Tableau) (order : Int) (x h yd : Rat), order = tab.order - 1 →
        TSEvaluateStep_GLEE tab order x h yd
          = { out := some (tab.Fembed * stageValue tab x h yd), doneVal := some true }) ∧
    -- (3) any other order: no output, `*done = PETSC_FALSE`
    (∀ (tab : Tableau) (order : Int) (x h yd : Rat),
        ¬ (order = tab.order) → ¬ (order = tab.order - 1) →
        TSEvaluateStep_GLEE tab order x h yd = { out := none, doneVal := some false }) ∧
    -- (4) explicit numerical input, `x = 1`, `h = 1`, `yd = 1`
    (TSEvaluateStep_GLEE demo 2 1 1 1 = { out := some (1 + 1 * 1), doneVal := none } ∧
     TSEvaluateStep_GLEE demo 1 1 1 1
        = { out := some ((1 / 2) * (1 + 1 * 1)), doneVal := some true } ∧
     TSEvaluateStep_GLEE demo 0 1 1 1 = { out := none, doneVal := some false }) ∧
    -- (5) the error estimate `F*Y - Fembed*Y` factorises, and vanishes when `F = Fembed`
    (∀ (tab : Tableau) (x h yd : Rat),
        tab.F * stageValue tab x h yd - tab.Fembed * stageValue tab x h yd
          = (tab.F - tab.Fembed) * stageValue tab x h yd) ∧
    (∀ (tab : Tableau) (x h yd : Rat), tab.F = tab.Fembed →
        tab.F * stageValue tab x h yd = tab.Fembed * stageValue tab x h yd) := by
  refine ⟨step_primary, ?_, ?_, ?_, out_difference, ?_⟩
  · intro tab order x h yd hord
    exact step_embedded tab hord x h yd
  · intro tab order x h yd hne1 hne2
    exact step_unsupported tab hne1 hne2 x h yd
  · exact ⟨demo_primary 1 1 1, demo_embedded 1 1 1, demo_unsupported (by decide) (by decide) 1 1 1⟩
  · intro tab x h yd hFF
    exact error_estimate_vanishes tab hFF x h yd

end Swarm
