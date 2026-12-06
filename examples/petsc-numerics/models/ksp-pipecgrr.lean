import Std

/-!
# A scalar model of the PIPECGRR step-size recurrence

`KSPSolve_PIPECGRR` (src/ksp/ksp/impls/cg/pipecgrr/pipecgrr.c, lines 99-232) computes

* `gamma = VecDot(R,U)`  (lines 120, 143),
* `delta = VecDot(W,U)`  (lines 121, 144),
* `gammaold` = previous `gamma` (assigned at line 186),

and the step size in two branches:

* `i = 0` (line 169): `alpha = gamma / delta`,
* `i > 0` (lines 175-176): `beta = gamma / gammaold`,
  `alpha = gamma / (delta - beta / alpha * gamma)`.

In line 176 the `alpha` inside `beta / alpha` is the *previous* step size; the `alpha` being
defined is the new one.  Update order after the step (lines 182-186):
`x <- x + alpha p`, `u <- u - alpha q`, `w <- w - alpha z`, `r <- r - alpha s`,
`gammaold <- gamma`.

Proved here over `Rat` (exact rational arithmetic):

1. `alphaStep_cleared` - the line-176 step is characterised by the linear relation
   `alpha * (delta - beta/alpha_old * gamma) = gamma`, i.e. the CG condition
   `alpha * (p'Ap) = gamma` with the pipelined correction of line 176;
2. `alphaStep_eq_alphaFirst_of_corr_zero` - vanishing correction makes the running branch
   coincide with the first-iteration branch;
3. `cleared_witness` - a concrete finite input on which the two branches are forced to
   different steps (division-free integer form).

Omitted arithmetic: `KSP_PCApply` (`u <- Br`), `KSP_MatMult` (`w <- Au`, `n <- Am`), the
pipelined `s <- Ap`, `q <- Bs`, `z <- Aq` reconstruction (lines 222-225), the error
estimators `errr/errs/errw/errz` (lines 197-216), the `dp` norm bookkeeping, and all
floating-point roundoff.  No numerical-accuracy claim is made.
-/

namespace Swarm

/-- Scalar data of one PIPECGRR iteration. -/
structure Scalars where
  /-- `gamma = VecDot(R,U)` (pipecgrr.c:120/143). -/
  gamma : Rat
  /-- previous `gamma` (pipecgrr.c:186). -/
  gammaold : Rat
  /-- `delta = VecDot(W,U)` (pipecgrr.c:121/144). -/
  delta : Rat
  /-- previous step size (pipecgrr.c:169/176). -/
  alpha : Rat

/-- Correction term `beta / alpha * gamma` of line 176, with `beta = gamma / gammaold`. -/
def corr (s : Scalars) : Rat := (s.gamma / s.gammaold) / s.alpha * s.gamma

/-- Pipelined denominator `delta - beta / alpha * gamma` of line 176. -/
def denom (s : Scalars) : Rat := s.delta - corr s

/-- The `i > 0` step size of line 176. -/
def alphaStep (s : Scalars) : Rat := s.gamma / denom s

/-- The `i = 0` step size of line 169. -/
def alphaFirst (s : Scalars) : Rat := s.gamma / s.delta

/-- Invariant of the running branch: the line-176 step solves
`alpha * (delta - corr) = gamma`. -/
theorem alphaStep_cleared (s : Scalars) (h : denom s ≠ 0) :
    alphaStep s * denom s = s.gamma := by
  unfold alphaStep
  exact Rat.div_mul_cancel h

/-- If the correction term of line 176 vanishes, the running branch reduces to the
first-iteration branch of line 169. -/
theorem alphaStep_eq_alphaFirst_of_corr_zero (s : Scalars) (h : corr s = 0) :
    alphaStep s = alphaFirst s := by
  have hd : denom s = s.delta := by
    unfold denom
    rw [h, Rat.sub_eq_add_neg, Rat.neg_zero, Rat.add_zero]
  unfold alphaStep alphaFirst
  rw [hd]

/-- Cleared (division-free) form of line 176: with `G = gamma`, `Gold = gammaold`,
`A = alpha_old`, `D = delta`, the new step `Alpha` satisfies
`Alpha * (D * Gold * A - G * G) = G * Gold * A`. -/
def clearedRel (G Gold A D Alpha : Int) : Prop :=
  Alpha * (D * Gold * A - G * G) = G * Gold * A

/-- Cleared form of line 169: `Alpha * D = G`. -/
def firstRel (G D Alpha : Int) : Prop := Alpha * D = G

/-- Concrete finite witness: for `(G, Gold, A, D) = (2, 1, 1, 2)` the line-176 branch
forces the step `Alpha = -1`, while the line-169 branch forces `Alpha = 1`. -/
theorem cleared_witness :
    clearedRel 2 1 1 2 (-1) ∧ (∀ x : Int, clearedRel 2 1 1 2 x → x = -1) ∧
      firstRel 2 2 1 ∧ ¬ clearedRel 2 1 1 2 1 := by
  refine ⟨?_, ?_, ?_, ?_⟩
  · unfold clearedRel; decide
  · intro x hx; unfold clearedRel at hx; omega
  · unfold firstRel; decide
  · unfold clearedRel; omega

/-- `Swarm.proposal`: the PIPECGRR step recurrence of line 176 is invariant under the
linear relation `alpha * (delta - corr) = gamma`, degenerates to the line-169 step when the
correction vanishes, and the two branches are genuinely different already on the finite
input `(gamma, gammaold, alpha_old, delta) = (2, 1, 1, 2)`. -/
theorem proposal :
    (∀ s : Scalars, denom s ≠ 0 → alphaStep s * denom s = s.gamma) ∧
      (∀ s : Scalars, corr s = 0 → alphaStep s = alphaFirst s) ∧
      clearedRel 2 1 1 2 (-1) ∧ (∀ x : Int, clearedRel 2 1 1 2 x → x = -1) ∧
      firstRel 2 2 1 ∧ ¬ clearedRel 2 1 1 2 1 := by
  refine ⟨alphaStep_cleared, alphaStep_eq_alphaFirst_of_corr_zero, ?_⟩
  exact cleared_witness

end Swarm
