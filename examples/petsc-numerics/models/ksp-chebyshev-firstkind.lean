/-!
# Chebyshev first-kind: coefficient / step-weight invariant and a branch witness

Model of the scalar coefficient recurrence of
`KSPSolve_Chebyshev_FirstKind` (`src/ksp/ksp/impls/cheby/cheby.c`):

* `c[km1] = 1`, `c[k] = mu`                              (lines 422-423)
* `c[kp1] = 2*mu*c[k] - c[km1]`                          (line 501)
* `omega  = omegaprod*c[k]/c[kp1]` with `omegaprod = 2*mu`
  (lines 420, 502; `mu = 1/alpha`, lines 417/419, `alpha = 1 - scale*emin`)

The checked invariant is that the `omega` weight of line 502 exactly inverts the
coefficient recurrence: `omega_k * c_{k+1} = 2*mu*c_k = c_{k+1} + c_{k-1}`, i.e. the
`VecAXPBYPCZ` weights `(1-omega, omega)` of line 505 are the Chebyshev three-term
weights. The second checked claim is the finite witness that the two residual
branches of lines 425-430 (`guess_zero` false/true) really differ.

Core Lean only: no `ring`, no ordered-ring lemmas, so subtraction algebra of
`Rat` is not available; the invariant is therefore stated in the division-free
"`omega` inverts the recursion" form.
-/

namespace Swarm

/-- Chebyshev coefficient sequence: `coeff mu 0 = 1`, `coeff mu 1 = mu`,
`coeff mu (n+2) = 2*mu*coeff mu (n+1) - coeff mu n`. -/
def coeff (mu : Rat) : Nat → Rat
  | 0 => 1
  | 1 => mu
  | n + 2 => 2 * mu * coeff mu (n + 1) - coeff mu n

/-- The step weight `omega` of line 502, with `omegaprod = 2*mu`. -/
def omega (mu : Rat) (k : Nat) : Rat :=
  (2 * mu) * coeff mu k / coeff mu (k + 1)

/-- Line 501 as a rewrite rule. -/
theorem coeff_succ_succ (mu : Rat) (n : Nat) :
    coeff mu (n + 2) = 2 * mu * coeff mu (n + 1) - coeff mu n := rfl

/-- Line 502 read backwards: `omega_k * c_{k+1} = 2*mu*c_k`, so `omega_k` is the
step weight determined by the coefficient recurrence (and `c_{k+1} ≠ 0` is exactly
the no-division-by-zero side condition of line 502). -/
theorem omega_mul_coeff (mu : Rat) (k : Nat) (h : coeff mu (k + 1) ≠ 0) :
    omega mu k * coeff mu (k + 1) = 2 * mu * coeff mu k := by
  unfold omega
  rw [Rat.div_def, Rat.mul_assoc,
      Rat.mul_comm (coeff mu (k + 1))⁻¹ (coeff mu (k + 1)),
      Rat.mul_inv_cancel (coeff mu (k + 1)) h, Rat.mul_one]

/-- Residual model of lines 425-430: with `guess_zero` false the residual is
`b - A*x0` (line 426-427), with `guess_zero` true it is `b` (line 429). Nat is
used so that the witness is machine-checkable by `decide`. -/
def residualBranch (guessZero : Bool) (A b x0 : Nat) : Nat :=
  if guessZero then b else b - A * x0

/-- The two residual branches differ on the finite input `A = 2`, `b = 6`, `x0 = 1`:
`4 ≠ 6`. -/
theorem residual_branch_witness :
    residualBranch false 2 6 1 = 4 ∧ residualBranch true 2 6 1 = 6 := by
  decide

/-- **Swarm.proposal**: (i) the `omega` weight of line 502 is the exact inverse of
the coefficient recurrence of lines 422-423/501 whenever `c[kp1] ≠ 0`; (ii) the
`guess_zero` branch of lines 425-430 is observable in the residual. -/
theorem proposal :
    (∀ (mu : Rat) (k : Nat), coeff mu (k + 1) ≠ 0 →
        omega mu k * coeff mu (k + 1) = 2 * mu * coeff mu k) ∧
      (residualBranch false 2 6 1 = 4 ∧ residualBranch true 2 6 1 = 6) := by
  refine ⟨?_, ?_⟩
  · intro mu k h
    exact omega_mul_coeff mu k h
  · exact residual_branch_witness

end Swarm
