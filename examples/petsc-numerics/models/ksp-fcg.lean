/-
Lean model of one outer iteration of `KSPSolve_FCG`,
`src/ksp/ksp/impls/fcg/fcg.c` lines 71-267.

Modelled quantities, with the C lines that compute them:

* `dot p w`  is `dpi = pi'*w` with `w = A*pi` (fcg.c:203-205);
* `dot p r`  is `beta = pi'*r` (fcg.c:194-196);
* `dot p r / dot p w` is `alpha = beta/dpi` (fcg.c:212-213);
* `axpy (-alpha) w r` is `r <- r - alpha*w` (fcg.c:215);
* `cscale w dpi` is `w <- w/dpi` (fcg.c:262).

Omitted from the model: the preconditioner application `z <- Br` (fcg.c:220/229/259), the
truncated orthogonalisation building `Pcurr` from `Z` (fcg.c:168-191), the eigen-estimate block
(fcg.c:241-249), the norm-type switch (fcg.c:218-239) and all convergence/monitor/iteration-count
side effects.  `Vec2 = ℚ × ℚ` is a two-dimensional stand-in for `Vec`.
-/

namespace Swarm

/-- A two-dimensional work vector over `ℚ` (surrogate for `Vec`). -/
abbrev Vec2 := Rat × Rat

/-- Euclidean inner product: surrogate for `VecXDot` (fcg.c:195, 205). -/
def dot (x y : Vec2) : Rat := x.1 * y.1 + x.2 * y.2

/-- `y + a • x`, the surrogate for `VecAXPY` (fcg.c:214, 215). -/
def axpy (a : Rat) (x y : Vec2) : Vec2 := (a * x.1 + y.1, a * x.2 + y.2)

/-- `alpha = beta/dpi` with `beta = pi'*r` and `dpi = pi'*w` (fcg.c:213). -/
def alpha (p r w : Vec2) : Rat := dot p r / dot p w

/-- The residual update `r <- r - alpha*w` of fcg.c:215. -/
def rstep (p r w : Vec2) : Vec2 := axpy (-(alpha p r w)) w r

/-- The `C` rescaling `w <- w/dpi` of fcg.c:262. -/
def cscale (w : Vec2) (dpi : Rat) : Vec2 := ((1 / dpi) * w.1, (1 / dpi) * w.2)

theorem mul_swap (a b c : Rat) : a * (b * c) = b * (a * c) := by
  rw [← Rat.mul_assoc, ← Rat.mul_assoc, Rat.mul_comm a b]

/-- Bilinearity of `dot` in its second argument, used to expand the residual update. -/
theorem dot_axpy (p w r : Vec2) (a : Rat) :
    dot p (axpy a w r) = dot p r + a * dot p w := by
  simp [dot, axpy, Rat.mul_add, mul_swap, Rat.add_assoc, Rat.add_comm, Rat.add_left_comm]

theorem rat_div_mul_self (a b : Rat) (h : b ≠ 0) : a / b * b = a := by
  rw [Rat.div_def, Rat.mul_assoc, Rat.inv_mul_cancel b h, Rat.mul_one]

/-- **Main invariant.**  With `beta = p·r`, `dpi = p·(Ap)` and `alpha = beta/dpi`
(fcg.c:195, 205, 213), the residual update `r <- r - alpha*Ap` of fcg.c:215 makes the new
residual orthogonal to the search direction used for the step: `p·r_new = 0`.
No symmetry of `A` enters, only `dpi ≠ 0`, which is the guard at fcg.c:206. -/
theorem proposal (p r w : Vec2) (h : dot p w ≠ 0) : dot p (rstep p r w) = 0 := by
  have h1 : dot p (rstep p r w) = dot p r + (-(alpha p r w)) * dot p w := dot_axpy p w r _
  rw [h1, alpha, Rat.neg_mul, rat_div_mul_self (dot p r) (dot p w) h, Rat.add_neg_cancel]

/-! ## Extension 1: the `C` column normalisation of fcg.c:262 -/

/-- **Second invariant.**  The end-of-iteration rescaling `Ccurr <- Ccurr/dpi` (fcg.c:262) with
`dpi = p·w` normalises the stored `C` column so that `p·C = 1`.  This is what makes `C` the
`A`-orthogonality row used when the next direction is built (fcg.c:186-188). -/
theorem cscale_dot (p w : Vec2) (h : dot p w ≠ 0) : dot p (cscale w (dot p w)) = 1 := by
  have h1 : dot p (cscale w (dot p w)) = (1 / dot p w) * dot p w := by
    simp [dot, cscale, mul_swap, Rat.mul_add]
  rw [h1, Rat.div_def, Rat.one_mul, Rat.inv_mul_cancel (dot p w) h]

/-! ## Extension 2: finite witnesses distinguishing switch branches -/

/-- **Branch witness (norm type).**  The `KSP_NORM_NATURAL` branch measures `r'*z`
(fcg.c:230-232), the `KSP_NORM_PRECONDITIONED` branch measures `z'*z` (fcg.c:220-221).  On the
finite input `r = (4,0)`, `z = (1,0)` the two branch quantities differ (`4` versus `1`), so the
switch at fcg.c:218 really separates two different convergence tests. -/
theorem normBranch_witness :
    dot ((4 : Rat), 0) ((1 : Rat), 0) ≠ dot ((1 : Rat), 0) ((1 : Rat), 0) := by
  simp [dot, Rat.mul_one, Rat.mul_zero, Rat.add_zero]

/-- **Branch witness (`dpi == 0`).**  A direction of zero curvature `p·(Ap) = 0` exists while
`p·r ≠ 0`, so the guard `dpi == 0.0` at fcg.c:206 is reachable and `alpha = beta/dpi`
(fcg.c:213) is genuinely a partial operation.  Witness: `p = (1,1)`, `r = (3,4)`, `Ap = (1,-1)`. -/
theorem zeroCurvature_witness :
    ∃ p r w : Vec2, dot p w = 0 ∧ dot p r ≠ 0 := by
  refine ⟨((1 : Rat), 1), ((1 : Rat), 0), ((1 : Rat), -1), ?_, ?_⟩
  · simp [dot, Rat.add_neg_cancel, Rat.mul_one, Rat.one_mul]
  · simp only [dot, Rat.mul_one, Rat.mul_zero, Rat.add_zero]
    decide

/-- The same input in the totalised rational model of `alpha`: since `Rat` sets `0⁻¹ = 0`, the
formula of fcg.c:213 yields `alpha = 0` and the residual is left unchanged, whereas the C code
detects the zero pivot and aborts with `KSP_DIVERGED_INDEFINITE_MAT` (fcg.c:206-211).  The model
therefore must not be read as reproducing the divergence branch. -/
theorem zeroCurvature_silent_zero_step :
    rstep ((1 : Rat), 1) ((1 : Rat), 0) ((1 : Rat), -1) = ((1 : Rat), 0) := by
  simp [rstep, alpha, dot, axpy, Rat.div_def, Rat.inv_zero, Rat.mul_zero, Rat.zero_mul,
    Rat.add_neg_cancel, Rat.zero_add, Rat.mul_one, Rat.one_mul, Rat.neg_zero]

/-! ## Extension 3: the `|beta*betaold| < 0` guard of fcg.c:197 is unsatisfiable -/

/-- An absolute value is never negative, so the test `PetscAbsScalar(beta*betaold) < 0.0` of
fcg.c:197 can never fire: with `beta = 1`, `betaold = -1` the intended sign test
`beta*betaold < 0` holds but `|beta*betaold| = 1` is not `< 0`. -/
theorem absProduct_not_neg (a b : Rat) : ¬ (Rat.abs (a * b) < 0) :=
  Rat.not_lt.mpr (Rat.abs_nonneg (x := a * b))

theorem indefinitePC_guard_witness :
    (1 : Rat) * (-1) < 0 ∧ ¬ (Rat.abs ((1 : Rat) * (-1)) < 0) := by
  refine ⟨?_, absProduct_not_neg _ _⟩
  rw [Rat.one_mul]
  decide
