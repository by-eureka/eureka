import Std

/-!
# QMRCGS quasi-minimization scale recurrence: a cleared-denominator model

Source: `src/ksp/ksp/impls/bcgs/qmrcgs/qmrcgs.c`, `KSPSolve_QMRCGS`
(lines 110-119 first quasi-minimization step; 161-181 second one).

The code carries a scalar quasi-residual scale `tau` together with the norm
`F = ‖s‖` of the intermediate residual (`VecNorm(S,NORM_2,&F)`, line 110) and
forms (`theta2 = F / tau`, line 111; `c = 1 / PetscSqrtReal(1 + theta2*theta2)`,
line 113; `tau2 = tau * theta2 * c`, line 115).  Substituting
`theta2 = F/tau` and `c = 1/√(1+θ2²)` into `tau2 = tau*theta2*c` gives
`tau2 = F/√(1+(F/tau)²) = tau*F/√(tau²+F²)`, hence, for `U = tau2²`,
`T = tau²`, `f = F²`:

  `1/U = 1/T + 1/f`   equivalently   `U * (T + f) = T * f`,

the *reciprocal-square accumulation law* of QMR: the quadratic forms add up,
so the scale decreases monotonically.

We model the three squared scales as integers and use exactly the
cleared-denominator identity above as the step relation.  This is the exact
cross-multiplied form of the recurrence; the analytic operations that are
*not* modelled are `VecNorm`/`VecDotNorm2` (so `F`, `dp`, `uu`, `vv` are
inputs, not computed), the square root `PetscSqrtReal`, and the exact
rational division used inside `c`.
-/

namespace Swarm

/-- One quasi-minimization scale update in cleared-denominator form:
`1/U = 1/T + 1/f`, i.e. `U * (T + f) = T * f`, where `T = tau²` is the
previous squared quasi-residual scale, `f = ‖s‖²` (`F` at qmrcgs.c:110) and
`U = tau2²` is the new squared scale (qmrcgs.c:115). -/
def IsQMRStep (T f U : Int) : Prop := U * (T + f) = T * f

/-- **Main model result.**  If the squared quasi-residual scale `T > 0` and the
squared residual norm `f > 0` are updated by the QMR reciprocal-square law
(qmrcgs.c:111-115 and again 169-176), then the new squared scale `U` is
positive, and it is *strictly smaller than both* `T` and `f`.

Consequently the quasi-residual scale `tau` is strictly decreasing, and one
step never overshoots the information contained in `‖s‖`: `tau2 < min tau F`
(in the squares, hence in the norms by monotonicity of `√`). -/
theorem proposal {T f U : Int} (hT : 0 < T) (hf : 0 < f) (h : IsQMRStep T f U) :
    0 < U ∧ U < T ∧ U < f := by
  have hTf : 0 < T + f := Int.add_pos hT hf
  have hTf' : 0 ≤ T + f := Int.le_of_lt hTf
  have hprod : 0 < T * f := Int.mul_pos hT hf
  -- positivity of the new scale
  have hU : 0 < U := by
    have : 0 < U * (T + f) := by rw [h]; exact hprod
    exact Int.pos_of_mul_pos_left this hTf
  refine ⟨hU, ?_, ?_⟩
  · -- `U < T`, from `U * (T+f) = T*f < T*T + T*f = T*(T+f)`
    have hsq : 0 < T * T := Int.mul_pos hT hT
    have e1 : T * (T + f) = T * f + T * T := by
      rw [Int.mul_add, Int.add_comm]
    have hlt : U * (T + f) < T * (T + f) := by
      rw [h, e1]
      exact Int.lt_add_of_pos_right _ hsq
    exact Int.lt_of_mul_lt_mul_right hlt hTf'
  · -- `U < f`, from `U * (T+f) = T*f = f*T < f*T + f*f = f*(T+f)`
    have hsq : 0 < f * f := Int.mul_pos hf hf
    have e1 : f * (T + f) = f * T + f * f := Int.mul_add f T f
    have hlt : U * (T + f) < f * (T + f) := by
      rw [h, e1, Int.mul_comm T f]
      exact Int.lt_add_of_pos_right _ hsq
    exact Int.lt_of_mul_lt_mul_right hlt hTf'

/-- The invariant iterates: two consecutive quasi-minimization steps give a
strictly decreasing chain of squared scales `W < U < T` (qmrcgs.c:115-119
followed by 176-181, the second step reusing the same scalar recurrence). -/
theorem proposal_iterate {T f g U W : Int} (hT : 0 < T) (hf : 0 < f) (hg : 0 < g)
    (h1 : IsQMRStep T f U) (h2 : IsQMRStep U g W) : W < U ∧ U < T := by
  have hU : 0 < U := (proposal hT hf h1).1
  exact ⟨(proposal hU hg h2).2.1, (proposal hT hf h1).2.1⟩

/-- Finite concrete witness of a step: `T = 3` (`tau = √3`), `f = 6`
(`F = √6`) admits the exact integer squared scale `U = 2`, i.e.
`tau2 = √2`, and indeed `2 < 3` and `2 < 6`.  This discharges the positivity
side conditions of `proposal` on a finite input. -/
theorem witness : IsQMRStep 3 6 2 ∧ 0 < (3 : Int) ∧ 0 < (6 : Int) ∧
    0 < (2 : Int) ∧ (2 : Int) < 3 ∧ (2 : Int) < 6 := by
  refine ⟨?_, by decide, by decide, by decide, by decide, by decide⟩
  unfold IsQMRStep
  decide

end Swarm
