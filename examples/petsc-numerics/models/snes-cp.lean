/-
  SNESLineSearchApply_CP (src/snes/linesearch/impls/cp/linesearchcp.c, lines 4-198)

  A short model of the *step-selection rule* of the secant line search, restricted to
  the scalar algebra of lines 139-157 (the "secant update" block):

    line 149:  lambda_update = lambda - Re(fty / s)
    line 152:  if (lambda_update < minlambda) lambda_update = lambda + Re(fty / s)
    line 154:  if (lambda_update > maxlambda) { lambda = maxlambda; break; }

  The model is exact for real scalars; `Rat` is used because the project has no Mathlib.
  Everything below is core Lean.
-/

namespace Swarm

/-- Line 149: the secant step `lambda - Re(fty / s)`.
    (`fty` and `s` are the real parts of `PetscScalar`s; division is total in Lean,
    and `Rat.div` sends a nonzero divisor to a genuine quotient / a zero divisor to `0`,
    matching the `s == 0` early exit at lines 141-147, see `proposal`.) -/
def cpSecant (lam fty s : Rat) : Rat := lam - fty / s

/-- Line 152: the opposite-direction fallback `lambda + Re(fty / s)`. -/
def cpFlip (lam fty s : Rat) : Rat := lam + fty / s

/-- Lines 149-152: secant step, replaced by the opposite direction when it falls
    below `minlam`.  Note the *strict* comparison at line 152. -/
def cpRawUpdate (lam fty s minlam : Rat) : Rat :=
  if cpSecant lam fty s < minlam then cpFlip lam fty s else cpSecant lam fty s

/-- Lines 154-157: if the (possibly flipped) update would exceed `maxlam`, the
    line search exits with `lambda = maxlam`; otherwise the update is accepted.
    Note the *strict* comparison at line 154. -/
def cpSelect (lam fty s minlam maxlam : Rat) : Rat :=
  let u := cpRawUpdate lam fty s minlam
  if maxlam < u then maxlam else u

/-- **Model of the CP step-selection / acceptance rule.**

  (1) *Equality boundary at the lower bound* (line 152, strict `<`): an update exactly
      equal to `minlam` is *not* replaced by the opposite direction.
  (2) The selected step never exceeds `maxlam` (line 154 clamps it).
  (3) *Equality boundary at the upper bound* (line 154, strict `>`): an update exactly
      equal to `maxlam` is accepted as-is, and one strictly above it also yields
      `maxlam`; the two branches agree at the boundary, i.e. the rule is continuous
      there and the accepted `lambda` is `maxlam` in both cases. -/
theorem proposal (lam fty s minlam maxlam : Rat) :
    (cpSecant lam fty s = minlam → cpRawUpdate lam fty s minlam = minlam) ∧
    cpSelect lam fty s minlam maxlam ≤ maxlam ∧
    (cpRawUpdate lam fty s minlam = maxlam →
        cpSelect lam fty s minlam maxlam = maxlam) ∧
    (maxlam < cpRawUpdate lam fty s minlam →
        cpSelect lam fty s minlam maxlam = maxlam) := by
  refine ⟨?_, ?_, ?_, ?_⟩
  · intro h
    unfold cpRawUpdate
    rw [h]
    exact if_neg (Rat.lt_irrefl)
  · unfold cpSelect
    by_cases h : maxlam < cpRawUpdate lam fty s minlam
    · rw [if_pos h]
      exact Rat.le_refl
    · rw [if_neg h]
      exact (Rat.not_lt).mp h
  · intro h
    unfold cpSelect
    rw [h]
    exact if_neg (Rat.lt_irrefl)
  · intro h
    unfold cpSelect
    exact if_pos h

/-- Line 34: the initial-point test `|fty_old| < atol * ynorm` is strict, so at the
    boundary `|fty_old| = atol * ynorm` the early exit (converged reason
    `SNES_CONVERGED_FNORM_ABS`) does *not* fire and control falls through to the
    secant loop, which is the intended fallback. -/
theorem initial_point_boundary (d atol ynorm : Rat) (h : d.abs = atol * ynorm) :
    ¬ (d.abs < atol * ynorm) := by
  rw [h]
  exact Rat.lt_irrefl

end Swarm
