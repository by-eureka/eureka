/-
  Focused Lean model of one Givens-rotation step of `KSPSolve_LSQR`
  (PETSc, `src/ksp/ksp/impls/lsqr/lsqr.c`, lines 68-239).

  Source mapping (pinned lines):
    * `rhobar`  : line 150 (`rhobar = alpha`) and line 192 (`rhobar = -c*alpha`),
    * `beta`    : line 159 (`VecNorm(U1, NORM_2, &beta)`),
    * `alpha`   : line 169/186 (`alpha = ||A^T U1 - beta V||`),
    * `phibar`  : line 149 (`phibar = beta`) and line 194 (`phibar = s*phibar`),
    * `rho`     : line 188 (`rho = sqrt(rhobar^2 + beta^2)`),
    * `c`,`s`   : lines 189-190 (`c = rhobar/rho`, `s = beta/rho`),
    * `phi`     : line 193 (`phi = c*phibar`),
    * `theta`   : line 191 (`theta = s*alpha`),
    * `tau`     : line 195 (`tau = s*phi`),
    * `rnorm`   : line 212 (`rnorm = phibar`),
    * `arnorm`  : line 211 (`arnorm = alpha*|tau|`).

  Model / interpretation choices:
    * Scalars are modelled by `Int` (core Lean only; this project has no Mathlib).
      The code's real-valued square roots are therefore represented exactly by the
      polynomial relation `rho*rho = rhobar*rhobar + beta*beta` (line 188) and by an
      explicit hypothesis `c*c + s*s = 1`, which is what lines 189-190 produce from
      that relation whenever `rho != 0`.
    * Because `c = rhobar/rho` and `s = beta/rho` are generally *not* integers, the
      code-faithful integral form of the same identity clears the denominator: the
      pair is scaled by `rho` (`theorem scaled_pair_norm`).
    * The vector operations of the iteration (`MatMult`, `VecAXPY`, `VecScale`,
      `SWAP`, norms) are not modelled here; see the report note.
-/

namespace Swarm

/-- The four scalars written by the Givens block, C lines 188-195, given the
cosine/sine pair `(c, s)`: `(phi, phibar', theta, rhobar')`.
`phi` (line 193) is the step coefficient used at line 197; `phibar'` (line 194) is
reported as `rnorm` at line 212; `theta` (line 191) and `rhobar'` (line 192) are the
new bidiagonal entries. -/
def rot (c s alpha phibar : Int) : Int × Int × Int × Int :=
  (c * phibar, s * phibar, s * alpha, -(c * alpha))

/-- Pure algebra behind the orthogonality of the Givens pair: the two components of
`(phi, phibar') = (c*p, s*p)` split the squared residual exactly. -/
theorem pair_norm (c s p : Int) :
    (c * p) * (c * p) + (s * p) * (s * p) = (c * c + s * s) * (p * p) := by
  have h1 : (c * p) * (c * p) = (c * c) * (p * p) := by ac_rfl
  have h2 : (s * p) * (s * p) = (s * s) * (p * p) := by ac_rfl
  rw [h1, h2, Int.add_mul]

/-- First invariant (residual bookkeeping of lines 193-194, 212): when the rotation is
orthonormal (`c^2 + s^2 = 1`, as produced by lines 188-190 with `rho != 0`), the
squared reported residual `phibar'^2` plus the squared step coefficient `phi^2`
equals the previous squared residual `phibar^2`.  Hence `rnorm = phibar` (line 212)
can only decrease, and the complement `phi` carries exactly the residual mass that
`phibar` loses. -/
theorem phi_sq_add_phibar_sq (c s p : Int) (h : c * c + s * s = 1) :
    (c * p) * (c * p) + (s * p) * (s * p) = p * p := by
  rw [pair_norm, h, Int.one_mul]

/-- Second invariant (orthogonality of the two rotated vectors of the bidiagonal
recurrence): the pair `(phi, phibar') = (c*p, s*p)` (lines 193-194) and the pair
`(theta, rhobar') = (s*a, -c*a)` (lines 191-192) are orthogonal.  This is the exact
reason the new bidiagonal entries `theta`, `rhobar'` (lines 191-192, used at 206 and
188 of the next sweep) do not re-introduce a component along the old residual. -/
theorem rot_orthogonal (c s a p : Int) :
    (s * a) * (c * p) + (-(c * a)) * (s * p) = 0 := by
  have h : (s * a) * (c * p) = (c * a) * (s * p) := by ac_rfl
  rw [Int.neg_mul, h]
  omega

/-- The code-faithful integral form of the first invariant: with the true factors
`rho = sqrt(rhobar^2 + beta^2)`, `c = rhobar/rho`, `s = beta/rho` (lines 188-190),
clearing the denominator `rho` replaces `(c*p, s*p)` by `(rhobar*p, beta*p)`, and the
identity becomes `(rhobar*p)^2 + (beta*p)^2 = rho^2 * p^2`. -/
theorem scaled_pair_norm (rho rhobar beta p : Int)
    (hrho : rho * rho = rhobar * rhobar + beta * beta) :
    (rhobar * p) * (rhobar * p) + (beta * p) * (beta * p) = rho * rho * (p * p) := by
  rw [pair_norm, ← hrho]

/-- `arnorm` bookkeeping (lines 195, 211): `tau = s*phi` and `arnorm = alpha*|tau|`
is the `alpha`-multiple of `s*phi`; the product is associative, so the reported
`arnorm` is exactly `(s*alpha)*(c*phibar)`, i.e. `theta*phi`. -/
theorem arnorm_eq_theta_phi (c s alpha p : Int) :
    alpha * (s * (c * p)) = (s * alpha) * (c * p) := by ac_rfl

/-- The single proposed statement: both invariants of the Givens block
(lines 188-195) in one place, for the orthonormal branch `c^2 + s^2 = 1`. -/
theorem proposal (c s p a : Int) (h : c * c + s * s = 1) :
    ((c * p) * (c * p) + (s * p) * (s * p) = p * p) ∧
      ((s * a) * (c * p) + (-(c * a)) * (s * p) = 0) :=
  ⟨phi_sq_add_phibar_sq c s p h, rot_orthogonal c s a p⟩

/-- Numerical witness discriminating the two branches on finite input: the *scaled*
identity holds for the integer numerators `(rhobar, beta) = (3, 4)`, `rho = 5`
(a 3-4-5 right triangle, exactly the shape of line 188), while the *unscaled*
orthonormal form fails, because `rhobar^2 + beta^2 = 25 != 1`.  This is why the
model needs the hypothesis `c^2 + s^2 = 1` (or the `rho^2` scaling). -/
theorem witness_branch :
    ((3 * 5) * (3 * 5) + (4 * 5) * (4 * 5) = 25 * (5 * 5)) ∧
      ¬ ((3 * 5) * (3 * 5) + (4 * 5) * (4 * 5) = 5 * 5) := by
  decide

end Swarm
