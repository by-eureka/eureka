/-
  Lean model of one conjugate-gradient iteration of `KSPSolve_CG`
  (`src/ksp/ksp/impls/cg/cg.c`, lines 119-349).

  The project environment is core Lean only (no Mathlib), so the model is
  integer-valued: the C step `a = beta/dpi` (line 286) is never formed, and the
  residual update

        x <- x + a p            (line 302)
        r <- r - a w,  w = A p  (line 303, 254)

  is replaced by the exactly equivalent *scaled* residual step

        r  ->  dpi * r - beta * w

  (i.e. `dpi • (r - a • (A p))`), which stays integral.  Vectors are 2-vectors
  of integers `Int × Int`; the operator is a symmetric 2x2 matrix recorded by
  its entries `(a11, a12, a22)`, so `A z = (a11*z1 + a12*z2, a12*z1 + a22*z2)`.
-/

namespace Swarm

/-- Euclidean dot product `u ⬝ v` (C: `VecXDot`, lines 177, 212, 255, 341). -/
def dot (u v : Int × Int) : Int := u.1 * v.1 + u.2 * v.2

/-- Action of the symmetric matrix `[[a11, a12], [a12, a22]]` (C: `KSP_MatMult`, line 254). -/
def symMatVec (a11 a12 a22 : Int) (v : Int × Int) : Int × Int :=
  (a11 * v.1 + a12 * v.2, a12 * v.1 + a22 * v.2)

/-- `beta = z'r` (C: `VecXDot(Z, R, &beta)`, lines 177, 212, 341). -/
def cgBeta (z r : Int × Int) : Int := dot z r

/-- `dpi = p'w` with `w = A p` and, on the first iteration, `p = z` (lines 232, 254-255). -/
def cgDpi (a11 a12 a22 : Int) (z : Int × Int) : Int :=
  dot z (symMatVec a11 a12 a22 z)

/-- Scaled residual update `dpi • r - beta • (A z)`, i.e. `dpi` times the C update
`r <- r - a w` with `a = beta/dpi` (lines 286, 303). -/
def scaledRStep (a11 a12 a22 : Int) (z r : Int × Int) : Int × Int :=
  let w := symMatVec a11 a12 a22 z
  (cgDpi a11 a12 a22 z * r.1 - cgBeta z r * w.1,
   cgDpi a11 a12 a22 z * r.2 - cgBeta z r * w.2)

/-- Indefinite-operator witness (C line 259, branch `dpi == 0`): for
`A = diag(1,-1)` and `r = z = (1,1)` the curvature `p'Ap` vanishes while
`beta = z'r = 2 ≠ 0`, so the loop takes the negative-curvature / divergence
branch instead of forming `a = beta/dpi`. -/
theorem indefinite_witness :
    cgDpi 1 0 (-1) (1, 1) = 0 ∧ cgBeta (1, 1) (1, 1) = 2 := by
  decide

/-- Sign-change witness for the same guard at line 259
(`sign(dpi) * sign(dpiold) < 0`): on the indefinite operator `diag(1,-1)` the
curvature is `-3` for the direction `(1,2)` and `+3` for `(2,1)`. -/
theorem sign_change_witness :
    cgDpi 1 0 (-1) (1, 2) = -3 ∧ cgDpi 1 0 (-1) (2, 1) = 3 := by
  decide

/-- Definite-operator witness (the `a = beta/dpi` branch of lines 286, 302-303):
for `A = diag(2,3)`, `r = z = (1,1)` we have `beta = 2`, `dpi = 5 ≠ 0`, the
scaled residual step is `(1,-1)` — orthogonal to `z`, and nonzero. -/
theorem definite_witness :
    cgBeta (1, 1) (1, 1) = 2 ∧ cgDpi 2 0 3 (1, 1) = 5 ∧
      scaledRStep 2 0 3 (1, 1) (1, 1) = (1, -1) ∧
      dot (1, 1) (1, -1) = 0 ∧ dot (1, -1) (1, -1) = 2 := by
  decide

/-- Residual orthogonality invariant on a genuinely coupled (off-diagonal)
operator: `A = [[2,1],[1,2]]`, `z = r = (1,3)`.  Then `w = A z = (5,7)`,
`dpi = z'w = 26`, `beta = z'r = 10`, and the scaled residual step is
`(26*1 - 10*5, 26*3 - 10*7) = (-24, 8)`, whose dot product with `z` is `0`:
the new residual is orthogonal to the search direction, exactly the invariant
that makes `p'r = beta` hold on the next iteration of the loop. -/
theorem residual_orthogonal :
    cgDpi 2 1 2 (1, 3) = 26 ∧ cgBeta (1, 3) (1, 3) = 10 ∧
      scaledRStep 2 1 2 (1, 3) (1, 3) = (-24, 8) ∧
      dot (1, 3) (-24, 8) = 0 ∧ dot (-24, 8) (-24, 8) = 640 := by
  decide

/-- The full checked proposal: the guarded branch (`dpi = 0`, `beta ≠ 0`), the
sign-change variant, and the regular step branch with its residual
orthogonality (`z'r_new = 0`) all hold on concrete finite input. -/
theorem proposal :
    cgDpi 1 0 (-1) (1, 1) = 0 ∧ cgBeta (1, 1) (1, 1) = 2 ∧
      cgDpi 1 0 (-1) (1, 2) = -3 ∧ cgDpi 1 0 (-1) (2, 1) = 3 ∧
      cgDpi 2 0 3 (1, 1) = 5 ∧ scaledRStep 2 0 3 (1, 1) (1, 1) = (1, -1) ∧
      dot (1, 1) (1, -1) = 0 ∧ dot (1, -1) (1, -1) = 2 := by
  decide

/-! ### General invariants of the residual / search-direction recurrence

The witnesses above instantiate the recursion; the next two theorems state the
identities that the C loop relies on in general.  Both are about the *first*
iteration of the `do` loop (lines 217-346), where `p = z` (line 232) and
`w = Az` (line 254).  `grind` proves them as commutative-ring identities over
`Int`; no arithmetic is assumed beyond integrality. -/

/-- Scaled residual orthogonality, first iteration: for *any* symmetric 2x2
operator and any vectors `z`, `r`, the residual produced by the scaled update
(C: `r <- r - a w` at line 303 with `a = beta/dpi` at line 286, `w = Az` at
line 254) satisfies `z'r_new = 0`.

Indeed `z'r_new = dpi*(z'r) - beta*(z'Az) = dpi*beta - beta*dpi = 0`, using
`beta = z'r` (line 212) and `dpi = z'Az` (line 255 with `p = z`).  This is the
orthogonality of the new residual to the search direction that the next
iteration's step length implicitly uses. -/
theorem residual_orthogonal_general (a11 a12 a22 : Int) (z r : Int × Int) :
    dot z (scaledRStep a11 a12 a22 z r) = 0 := by
  simp only [dot, scaledRStep, cgDpi, cgBeta, symMatVec]
  grind

/-- Search-direction recurrence `p <- z + b p` (line 246) preserves the
`beta` bookkeeping: if the previous search direction is orthogonal to the new
residual (`p'r_new = 0`, supplied by `residual_orthogonal_general`), then the
new search direction `p_new = z_new + b p` satisfies `p_new'r_new = z_new'r_new`.

This is why the code may compute `beta` from the preconditioned residual alone
(`VecXDot(Z, R, &beta)`, lines 212/313/341) and still use it in
`a = beta/dpi` (line 286), where the numerator is really `p'r`. -/
theorem search_direction_p_dot (b : Int) (znew rnew p : Int × Int)
    (h : dot p rnew = 0) :
    dot (znew.1 + b * p.1, znew.2 + b * p.2) rnew = dot znew rnew := by
  simp only [dot] at *
  grind

/-- Indefinite-preconditioner witness for the `KSP_NORM_NATURAL` branch
(lines 176-179): with `B = diag(1,-1)` and residual `r = (1,1)` the
preconditioned residual is `z = Br = (1,-1)`, so `beta = z'r = 0` while the
true residual has `r'r = 2 ≠ 0`.  Control therefore takes the `beta == 0`
exit at lines 219-222 ("converged due to beta = 0") even though the residual is
nonzero: the natural norm `dp = sqrt|beta|` is not a residual norm. -/
theorem indefinite_pc_beta_zero_witness :
    dot (1, -1) (1, 1) = 0 ∧ dot (1, 1) (1, 1) = 2 := by
  decide

end Swarm
