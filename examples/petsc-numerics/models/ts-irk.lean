/-!
# A model of the `TSEvaluateStep_IRK` update formula

Source: `src/ts/impls/implicit/irk/irk.c`, `TSEvaluateStep_IRK`, lines 269-295.

The code has exactly two operative parts:

* lines 279-289: a `switch (irk->status)` that selects the step size
  `h = ts->time_step` (`TS_STEP_INCOMPLETE` / `TS_STEP_PENDING`, line 282) or
  `h = ts->ptime - ts->ptime_prev` (`TS_STEP_COMPLETE`, line 285);
* lines 291-293: `VecCopy(ts->vec_sol, U)` followed by
  `w[j] = h * tab->b[j]` and `VecMAXPY(U, nstages, w, YdotI)`, i.e.

      U = vec_sol + h * Σ_{j < nstages} b_j * YdotI_j .

That is a plain stage-weighted quadrature combination; no interpolation of the
stage values, no order adaptation and no solver is involved.  In particular the
`order` argument (line 269) is *never read* in this body, so the vector returned
is always the method's own `b`-weighted combination.

Numbers are modelled in `Int` (core Lean only: this project has no Mathlib, so
there is no `ring`/`norm_num` and `Rat` ground arithmetic does not reduce under
`decide`).  To still speak about the trapezoid weights `b_j = 1/2` we use the
`2 *`-scaled form of the very same formula: multiplying the `VecMAXPY`
combination by 2 gives `h * Σ_j (2 b_j) * YdotI_j`, so with integer
`B_j = 2 * b_j` and doubled state `u2 = 2 * u` the update is *identical* to the
C computation.  `evalStep2D` is that doubled formula; `evalStep2` is the direct
(unscaled) two-stage formula.
-/

namespace Swarm

/-- The tag of the `switch (irk->status)` at lines 279-289.  The `default` arm
(line 287-288) raises `PETSC_ERR_PLIB` and is modelled by having no
constructor (rejected by the type checker). -/
inductive StepStatus where
  /-- `TS_STEP_INCOMPLETE` -/
  | incomplete
  /-- `TS_STEP_PENDING` -/
  | pending
  /-- `TS_STEP_COMPLETE` -/
  | complete

/-- Step size selected by the `switch` at lines 279-289:
`ts->time_step` for lines 280-283, `ts->ptime - ts->ptime_prev` for lines 284-286. -/
def selectH (st : StepStatus) (timeStep ptime ptimePrev : Int) : Int :=
  match st with
  | .incomplete => timeStep
  | .pending    => timeStep
  | .complete   => ptime - ptimePrev

/-- The exact (`VecMAXPY`) two-stage update of lines 292-293:
`U = u + h * (b₀ * YdotI₀ + b₁ * YdotI₁)`. -/
def evalStep2 (u h b0 b1 Y0 Y1 : Int) : Int :=
  u + h * (b0 * Y0 + b1 * Y1)

/-- The same update in doubled coordinates: `u2 = 2 * u`, `B_j = 2 * b_j`.
`2 * evalStep2 u h b0 b1 Y0 Y1 = evalStep2D (2*u) h (2*b0) (2*b1) Y0 Y1`. -/
def evalStep2D (u2 h B0 B1 Y0 Y1 : Int) : Int :=
  u2 + h * (B0 * Y0 + B1 * Y1)

/-- Line 285: in `TS_STEP_COMPLETE` the step size is the length of the last step. -/
theorem selectH_complete (timeStep ptime ptimePrev : Int) :
    selectH .complete timeStep ptime ptimePrev = ptime - ptimePrev := rfl

/-- Lines 280-283: in the two non-complete states the step size is `ts->time_step`. -/
theorem selectH_incomplete (timeStep ptime ptimePrev : Int) :
    selectH .incomplete timeStep ptime ptimePrev = timeStep := rfl

/-- A zero step size makes the `VecMAXPY` correction vanish: `U = ts->vec_sol`. -/
theorem evalStep2D_zero_h (u2 B0 B1 Y0 Y1 : Int) :
    evalStep2D u2 0 B0 B1 Y0 Y1 = u2 := by
  rw [evalStep2D, Int.zero_mul, Int.add_zero]

/-- Consequently a `TS_STEP_COMPLETE` evaluation over a zero-length interval
(`ts->ptime = ts->ptime_prev`) returns the current solution vector unchanged. -/
theorem evalStep2D_complete_zero_interval (timeStep ptime ptimePrev u2 B0 B1 Y0 Y1 : Int)
    (hpt : ptime = ptimePrev) :
    evalStep2D u2 (selectH .complete timeStep ptime ptimePrev) B0 B1 Y0 Y1 = u2 := by
  rw [selectH_complete, hpt, Int.sub_self]
  exact evalStep2D_zero_h u2 B0 B1 Y0 Y1

/-- Order-1 consistency (family of admissible tableaux): if the stage weights sum
to one (`Σ_j b_j = 1`) and all stage derivatives agree (`YdotI_j = f`, e.g. a
constant right-hand side), the update is the exact solution increment `h * f`. -/
theorem evalStep2_consistent (u h b0 b1 f : Int) (hb : b0 + b1 = 1) :
    evalStep2 u h b0 b1 f f = u + h * f := by
  rw [evalStep2, ← Int.add_mul, hb, Int.one_mul]

/-- Algebraic core of the order-2 (trapezoid) computation:
`h * (t₀ + (t₀ + h)) = 2 * h * t₀ + h * h`. -/
theorem mul_two_t0 (h t0 : Int) : h * (t0 + (t0 + h)) = 2 * h * t0 + h * h := by
  rw [Int.mul_add, Int.mul_add, Int.mul_assoc, Int.two_mul, Int.add_assoc]

/-- **Order selection actually realised by lines 292-293.**

For the two-stage trapezoid tableau (`b₀ = b₁ = 1/2`, in doubled weights
`B₀ = B₁ = 1`, `c₀ = 0`, `c₁ = 1`) applied to `y' = t`, i.e. stage derivatives
`YdotI₀ = t₀`, `YdotI₁ = t₀ + h`, the `VecMAXPY` combination reproduces the exact
solution of that ODE: in doubled coordinates

    doubled U = 2 u + 2 h t₀ + h² = 2 * (u + h t₀ + h²/2).

So the returned vector carries the method's second-order quadrature exactly; a
caller asking for any `order` still gets this same value (line 269's `order` is
not consulted). -/
theorem proposal (u h t0 : Int) :
    evalStep2D (2 * u) h 1 1 t0 (t0 + h) = 2 * u + 2 * h * t0 + h * h := by
  rw [evalStep2D, Int.one_mul, Int.one_mul, mul_two_t0, Int.add_assoc]

end Swarm
