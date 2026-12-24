/-
  Scalar model of the completion/order-selection branch of `TSEvaluateStep_RK`
  (`src/ts/impls/explicit/rk/rk.c`, lines 551-597).

  The model keeps the arithmetic that the routine performs on one vector
  component: the step size `h` selected by the `rk->status` switch
  (lines 560-570), the `VecMAXPY` stage combination `Σ_j w_j * YdotRHS_j`
  (lines 574-575, 582-583, 586-587), and the order dispatch
  (lines 571, 578, 592).  Scalars are `Int` so that the identities below are
  exact integer arithmetic (no rounding); see the report for the modelling
  choices.
-/
namespace Swarm

/-- Step status values that reach the switch at lines 560-570. -/
inductive StepStatus where
  | incomplete
  | pending
  | complete
  deriving DecidableEq, Repr

/-- One RK stage, carrying the two tableau weights and the stage derivative
`rk->YdotRHS[j]` at that stage (single-component stand-in for the vectors). -/
structure Stage where
  b : Int
  bembed : Int
  ydot : Int

/-- Scalar stand-in for the fields of `TS`/`TS_RK` read by `TSEvaluateStep_RK`. -/
structure Model where
  order : Nat
  hasEmbedded : Bool
  status : StepStatus
  timeStep : Int
  ptime : Int
  ptimePrev : Int
  vecSol : Int
  dtratio : Int
  stages : List Stage

/-- `h` as assigned by the `switch (rk->status)` at lines 560-570. -/
def Model.h (m : Model) : Int :=
  match m.status with
  | .complete => m.ptime - m.ptimePrev
  | _ => m.timeStep

/-- `VecMAXPY(X, s, w, rk->YdotRHS)` for the weights `w_j = h * c_j`: the
accumulated increment `Σ_j (h * c_j) * YdotRHS_j`, computed with the same
left-to-right accumulation order as the loop over `j` (lines 574-575). -/
def combine (h : Int) (w : Stage → Int) : List Stage → Int
  | [] => 0
  | g :: gs => h * w g * g.ydot + combine h w gs

/-- Value written to `X` by `TSEvaluateStep_RK` (`none` is the `unavailable`
fall-through at line 592, where `X` is untouched).  `done` is not modelled. -/
def evaluateStep (m : Model) (order : Nat) : Option Int :=
  if order = m.order then
    some (match m.status with
      | .incomplete => m.vecSol + combine m.h (fun g => (m.h * g.b) / m.dtratio) m.stages
      | _ => m.vecSol)
  else if order = m.order - 1 then
    if m.hasEmbedded then
      some (match m.status with
        | .incomplete => m.vecSol + combine m.h (fun g => g.bembed) m.stages
        | _ => m.vecSol + combine m.h (fun g => g.bembed - g.b) m.stages)
    else none
  else none

/-- The `(be - b)` weights of line 586 combine to the difference of the two
stage combinations: the rollback increment equals the embedded increment minus
the main increment. -/
theorem combine_corr (h : Int) (gs : List Stage) :
    combine h (fun g => g.bembed - g.b) gs =
      combine h (fun g => g.bembed) gs - combine h (fun g => g.b) gs := by
  induction gs with
  | nil => simp [combine]
  | cons g gs ih =>
    simp only [combine]
    rw [ih, Int.mul_sub, Int.sub_mul]
    omega

/-- **Order-1 completion from a completed step.**  If the step is complete
(`h = ptime - ptime_prev`, line 566), the tableau has an embedded method
(line 579) and the requested order is `tab->order - 1` with `tab->order ≥ 1`
(line 578), then `TSEvaluateStep_RK` rewrites `X` as the current solution plus
the embedded increment minus the main increment, i.e. exactly the
"rollback and re-complete using `(be - b)`" update of lines 585-587. -/
theorem proposal (m : Model) (he : m.hasEmbedded = true) (hs : m.status = .complete)
    (ho : 1 ≤ m.order) :
    evaluateStep m (m.order - 1) =
      some (m.vecSol + combine m.h (fun g => g.bembed) m.stages -
        combine m.h (fun g => g.b) m.stages) := by
  have hne : ¬ (m.order - 1 = m.order) := by omega
  unfold evaluateStep
  rw [if_neg hne, if_pos rfl, if_pos he]
  simp only [hs]
  rw [combine_corr]
  exact congrArg some (Int.add_sub_assoc _ _ _).symm

/-- Concrete admissible input for the rollback branch: a completed step with
`h = ptime - ptime_prev = 10 - 4 = 6`, one stage with `bembed - b = 1` and
`YdotRHS = 5`, so `X = vecSol + 6 * 1 * 5 = 31`. -/
theorem witness_complete :
    evaluateStep
        { order := 2, hasEmbedded := true, status := .complete, timeStep := 7,
          ptime := 10, ptimePrev := 4, vecSol := 1, dtratio := 1,
          stages := [{ b := 2, bembed := 3, ydot := 5 }] } 1 = some 31 := by
  decide

/-- Without `tab->bembed` (line 579) the order-`1` request falls through to the
`unavailable` path (line 592): `X` is left untouched, modelled as `none`. -/
theorem witness_unavailable :
    evaluateStep
        { order := 2, hasEmbedded := false, status := .complete, timeStep := 7,
          ptime := 10, ptimePrev := 4, vecSol := 1, dtratio := 1,
          stages := [{ b := 2, bembed := 3, ydot := 5 }] } 1 = none := by
  decide

end Swarm
