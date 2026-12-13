import Init.Data.Int.Lemmas

/-!  A small integer model of the step-acceptance rule in
`SNESLineSearchApply_BT` (`src/snes/linesearch/impls/bt/linesearchbt.c`).

Nothing here is meant to be a faithful floating-point emulation: quantities are
integer-scaled (`f, g, lam, alpha, slope` stand for the real quantities of the C
code multiplied by a common positive scale).  Only the *sign* and *ordering*
structure of the C predicates is modelled.

Omitted arithmetic / solver operations: `PetscSqr`, `VecNorm`, `MatMult`,
`VecDotRealPart`, `VecWAXPY` (`W = X - lambda*Y`), `viproject`, the `vinorm`
callback, `PetscIsInfOrNanReal`, `PetscClipInterval`, the quadratic/cubic
interpolation formulas, the `nfuncs`/`max_funcs` checks and all `PetscCall`
error plumbing.  Their results are represented by the abstract merit values
`f` (lines 111/114) and `g` (lines 140-150). -/

namespace Swarm

/-- Armijo sufficient-reduction test of `linesearchbt.c:164`, `:231`, `:295`:

`if (g <= f + lambda * alpha * initslope)`.

`f` is the current merit value (`0.5 * fnorm^2` at `:114`, or the SNES objective
at `:111`), `g` is the trial value at `W = X - lambda*Y` (`:131`, `:272`),
`alpha = bt->alpha` (`:83`) and `initslope` the initial slope, computed at
`:120` (objective branch, *not* normalized) or at `:124` and then normalized at
`:125-126`.  The comparison is non-strict, so equality is *accepted*. -/
def Accepts (f g lam alpha slope : Int) : Prop := g ≤ f + lam * alpha * slope

/-- Sign normalization and zero fallback of the initial slope,
`linesearchbt.c:125-126`:

`if (initslope > 0.0) initslope = -initslope;`
`if (initslope == 0.0) initslope = -1.0;`

A positive dot product is negated, a zero dot product is replaced by the fixed
sentinel `-1`, a negative one is kept. -/
def initSlope (s : Int) : Int := if s = 0 then -1 else if 0 < s then -s else s

/-- `Swarm.proposal`: the acceptance rule used by the backtracking line search.

* equality sits inside the acceptance region (the test uses `<=`);
* the zero-slope fallback at `:126` is strictly negative, so the Armijo
  threshold `f + lambda*alpha*initslope` is always strictly below `f`;
* consequently every accepted step is a *strict* decrease of the merit value,
  even when `g` equals the threshold exactly;
* the halving / clipped step (`:160`, `:271`) shrinks the step: if the new step
  is at most half the old one and the old one is positive, it is strictly
  smaller (termination measure of the backtracking loop). -/
theorem proposal :
    (∀ f lam alpha s, Accepts f (f + lam * alpha * s) lam alpha s) ∧
      (∀ s, initSlope s < 0) ∧
      (∀ f g lam alpha s,
        0 < lam → 0 < alpha → Accepts f g lam alpha (initSlope s) → g < f) ∧
    (∀ (lam lam' : Int), 0 < lam → 2 * lam' ≤ lam → lam' < lam) := by
  refine ⟨?_, ?_, ?_, ?_⟩
  · intro f lam alpha s
    unfold Accepts
    omega
  · intro s
    unfold initSlope
    split
    · omega
    · split
      · omega
      · omega
  · intro f g lam alpha s hlam halpha hac
    unfold Accepts at hac
    have hpos : 0 < lam * alpha := Int.mul_pos hlam halpha
    have hneg : lam * alpha * initSlope s < 0 :=
      Int.mul_neg_of_pos_of_neg hpos (by
        unfold initSlope
        split
        · omega
        · split
          · omega
          · omega)
    omega
  · intro lam lam' hlam hle
    omega

end Swarm
