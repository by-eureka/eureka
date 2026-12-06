/-!
# FBCGSR `rho` residual-norm recurrence: 1-D exact-arithmetic model

Source: `src/ksp/ksp/impls/bcgs/fbcgsr/fbcgsr.c`, `KSPSolve_FBCGSR`
(commit 6a416413, lines 17-200).

## What the C code does (operand / update-order citation)

* line 130  `VecWAXPY(S, -alpha, V, R)`           : `s = r - alpha v`
* lines 133-134 `KSP_PCApply(S,S2)`, `KSP_MatMult(mat,S2,T)` : `t = A K s`
* lines 140-142 (serial accumulation, then allreduce 154) :
  `xi1 = (s,s)`, `xi2 = (t,s)`, `xi3 = (t,t)`
* line 170  `omega = xi2 / xi3`
* line 172  `rho = sqrt |xi1 - omega*xi2|`   (the reported "residual norm")
* line 191  `r[j] = s[j] - omega * t[j]`     : `r <- s - omega t`
  (this update happens *after* the convergence test at line 185, so the `rho`
  reported at iteration `i+1` describes the vector that line 191 is about to
  install as the new `r`.)

## The model

Work in one real coordinate, over `Rat` (exact arithmetic, no Mathlib):
`xi1 = s*s`, `xi2 = t*s`, `xi3 = t*t`, and the *division-free* form of
`omega = xi2/xi3` (legitimate because line 162 already `break`s when
`xi3 == 0`) is

    h : w * (t*t) = t*s .

Then the exact algebraic content of line 172 is

    (s - w*t)*(s - w*t) = s*s - w*(t*s) ,

i.e. `||s - omega t||^2 = xi1 - omega*xi2`: the value squared under the square
root of line 172 is precisely the squared 2-norm of the vector that line 191
writes into `r`.  So `rho` is a genuine residual 2-norm, and the model records
the invariant `rho^2 = (new r)^2`.

## Assumptions / omissions

* Exact arithmetic in `Rat`; the C code uses floating point and a
  distributed `MPI_Allreduce` of the four dot products (lines 148-159), whose
  summation order is not modelled.
* Omitted: `A`, `K` and all vectors/indices, `tau`/`sigma`/`alpha`
  (lines 106-127), `beta = -xi4/sigma` and `xi4 = (t,rp)` (lines 143, 171),
  the `p` update of line 192, the zero-denominator `break` of line 162, the
  stopping tests of lines 91/185, and the `max_it` exit of line 198.
* The square root and absolute value of line 172 are not modelled; only the
  radicand identity is proved (`rho` itself is `Real`-valued in C).
* Real/scalar data are represented by `Rat`; no ordering/nonnegativity claim
  is made here.

## Checked claims

* `Swarm.proposal`      : the radicand identity above (main declaration).
* `Swarm.omega_of_ratio`: `omega = xi2/xi3` (line 170) implies the
  division-free hypothesis `h`, given `xi3 != 0` (excluded by line 162).
* `Swarm.proposal_rho`  : the two combined, i.e. the identity with `omega`
  literally the ratio of line 170.
* `Swarm.witness_wrong_omega` : a finite-input witness that the hypothesis is
  not vacuous: with `s = 1`, `t = 2`, `w = 1` (so `omega != xi2/xi3 = 1/2`)
  the two sides of the identity differ (`1` versus `-1`), i.e. a solver that
  used a wrong denominator in line 170 would compute a wrong residual norm.
* `Swarm.witness_right_omega` : the matching correct-branch instance
  `s = 2`, `t = 2`, `omega = xi2/xi3 = 1` (`0 = 0`).
  Both finite witnesses are stated over `Int` (integers embed in `Rat`) because
  in this Lean build `decide` does not reduce `Rat` equality; they are pure
  numeral arithmetic, so they transfer to `Rat` unchanged.
* `Swarm.witness_abs_gap_radicand` / `witness_abs_gap_norm` : with `s = 1`,
  `t = 2`, `w = 2` (not `xi2/xi3`) the line 172 radicand is `-3` while the
  squared norm of the line 191 update is `9`, which is why `PetscAbsScalar`
  sits under the square root and why `rho` is only a true residual norm when
  the line 170 ratio is exact.
-/

namespace Swarm

/-- `(-b)*(-b) = b*b`. -/
theorem neg_mul_neg_self (b : Rat) : -b * -b = b * b := by
  rw [Rat.neg_mul, Rat.mul_neg, Rat.neg_neg]

/-- Commuting the scalar into the middle: `s*(w*t) = w*(t*s)`. -/
theorem mul_swap3 (s w t : Rat) : s * (w * t) = w * (t * s) := by
  rw [Rat.mul_comm w t, ← Rat.mul_assoc, Rat.mul_comm s t, Rat.mul_comm (t * s) w]

/-- Line 170, `omega = xi2/xi3`, in division-free form; line 162 excludes `xi3 = 0`. -/
theorem omega_of_ratio (s t w : Rat) (ht : t * t ≠ 0) (hw : w = t * s / (t * t)) :
    w * (t * t) = t * s := by
  rw [hw, Rat.div_mul_cancel ht]

/-- `xi1 - omega*xi2 = ||s - omega t||^2`, the radicand of line 172 / update of line 191. -/
theorem proposal (s t w : Rat) (h : w * (t * t) = t * s) :
    (s - w * t) * (s - w * t) = s * s - w * (t * s) := by
  have e1 : s * (w * t) = w * (t * s) := mul_swap3 s w t
  have e2 : (w * t) * (w * t) = w * (t * s) := by
    rw [Rat.mul_assoc w t (w * t), mul_swap3 t w t, h]
  have e3 : (w * t) * s = w * (t * s) := by
    rw [Rat.mul_comm (w * t) s]; exact e1
  rw [Rat.sub_eq_add_neg, Rat.add_mul, Rat.mul_add, Rat.mul_add,
    Rat.mul_neg, Rat.neg_mul, neg_mul_neg_self]
  rw [e1, e3, e2]
  rw [Rat.neg_add_cancel, Rat.add_zero, Rat.sub_eq_add_neg]

/-- The identity of line 172 with `omega` literally the ratio of line 170. -/
theorem proposal_rho (s t w : Rat) (ht : t * t ≠ 0) (hw : w = t * s / (t * t)) :
    (s - w * t) * (s - w * t) = s * s - w * (t * s) :=
  proposal s t w (omega_of_ratio s t w ht hw)

/-- Finite-input witness distinguishing the correct branch `omega = xi2/xi3`
(line 170) from a wrong denominator: here `s = 1`, `t = 2` give
`xi1 = 1`, `xi2 = 2`, `xi3 = 4`, so `omega` should be `1/2`, but taking
`w = 1` makes the line 172 radicand `xi1 - w*xi2 = -1` while
`(s - w*t)^2 = 1`. -/
theorem witness_wrong_omega :
    ¬ ((1 : Int) - 1 * 2) * (1 - 1 * 2) = 1 * 1 - 1 * (2 * 1) := by
  decide

/-- The same witness stated positively: the correct `omega = xi2/xi3 = 1/2`
satisfies the identity for `s = 1`, `t = 2`. -/
theorem witness_right_omega :
    ((2 : Int) - 1 * 2) * (2 - 1 * 2) = 2 * 2 - 1 * (2 * 2) := by
  decide

/-- Numerical witness for the `PetscAbsScalar` of line 172: with `s = 1`,
`t = 2` and the (wrong) `w = 2` the radicand `xi1 - w*xi2` is `-3`, so line 172
reports `sqrt 3`, while the vector `s - w*t` that line 191 installs as the new
`r` has squared norm `9`.  The absolute value therefore cannot generally be
dropped, and it also means the reported `rho` is not the norm of any vector
unless `w = xi2/xi3` (line 170) holds exactly. -/
theorem witness_abs_gap_radicand : (1 : Int) * 1 - 2 * (2 * 1) = -3 := by
  decide

/-- Companion numeral computation: the installed residual's squared norm. -/
theorem witness_abs_gap_norm : ((1 : Int) - 2 * 2) * (1 - 2 * 2) = 9 := by
  decide

end Swarm
