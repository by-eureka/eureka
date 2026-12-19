/-
  Scalar model of the PIPECG step-length recurrence
  (src/ksp/ksp/impls/cg/pipecg/pipecg.c, KSPSolve_PIPECG, lines 106-138).
  Core Lean only: the project has no Mathlib dependency, so the model is
  integer-valued (Lean `Int` division truncates toward zero) and instantiated on
  concrete finite inputs.

  Operand / update-order correspondence:
    * `gamma`     <- VecDotEnd(R, U, &gamma)     (line 106, begin line 94)
                     gamma_i = r_i' u_i
    * `delta`     <- VecDotEnd(W, U, &delta)     (line 107, begin line 95)
                     delta_i = w_i' u_i
    * `gammaold`  <- `gammaold = gamma;`         (line 138), executed *after* the
                     alpha/beta update and after the x/u/w/r AXPYs, hence at
                     iteration i > 0 it holds gamma_{i-1}
    * `alpha0`    <- `alpha = gamma / delta;`    (line 121, i == 0 branch)
    * `betaOf`    <- `beta = gamma / gammaold;`  (line 127, i > 0 branch)
    * `alphaNext` <- `alpha = gamma / (delta - beta / alpha * gamma);`
                     (line 128, i > 0 branch; the `alpha` on the right of the
                     assignment is the *previous* step length because C evaluates
                     the whole right-hand side before storing, so line 127 has
                     already stored `beta` but line 128 still reads the old
                     `alpha`)
    * `alphaCleared` is the same quantity with the compound fraction cleared,
                     i.e. the algebraically equivalent
                     gamma*gammaold*alpha / (delta*gammaold*alpha - gamma*gamma).
-/

namespace Swarm

/-- `beta_i = gamma_i / gamma_{i-1}` (line 127). -/
def betaOf (gamma gammaold : Int) : Int := gamma / gammaold

/-- `i == 0` step length (line 121): `alpha = gamma / delta`. -/
def alpha0 (gamma delta : Int) : Int := gamma / delta

/-- The line-128 denominator `delta - beta / alpha * gamma`, with `beta` from
line 127 inlined. -/
def alphaDenom (a gamma gammaold delta : Int) : Int :=
  delta - betaOf gamma gammaold / a * gamma

/-- `i > 0` step length (line 128) with `beta` inlined. -/
def alphaNext (a gamma gammaold delta : Int) : Int :=
  gamma / alphaDenom a gamma gammaold delta

/-- The same step length with the compound fraction cleared. -/
def alphaCleared (a gamma gammaold delta : Int) : Int :=
  gamma * gammaold * a / (delta * gammaold * a - gamma * gamma)

/-! ### Invariant of the line-128 recurrence

Both branches satisfy the same *defining relation*: the step length times the
denominator it was divided by reproduces `gamma`.  At `i == 0` the denominator is
`delta` (line 121); at `i > 0` it is the corrected denominator of line 128. -/

/-- Invariant of lines 127-128: whenever the corrected denominator divides
`gamma`, `alpha * (delta - beta / alpha_old * gamma) = gamma`.  This is the
exact analogue of `alpha * delta = gamma` for the `i == 0` branch, and it is
where the *old* `alpha` enters (line 128 reads `alpha` before overwriting it). -/
theorem alphaNext_invariant (a gamma gammaold delta : Int)
    (h : alphaDenom a gamma gammaold delta ∣ gamma) :
    alphaNext a gamma gammaold delta * alphaDenom a gamma gammaold delta = gamma :=
  Int.ediv_mul_cancel h

/-- The `i == 0` form of the same invariant (line 121). -/
theorem alpha0_invariant (gamma delta : Int) (h : delta ∣ gamma) :
    alpha0 gamma delta * delta = gamma :=
  Int.ediv_mul_cancel h

/-- On the finite input `gamma = 12`, `gammaold = 6` (so `beta = 2`),
`alpha_old = 2`, `delta = 10`: the corrected denominator is `-2`, so line 128
yields `alpha = -6`, whereas line 121 applied to the same `gamma`, `delta`
yields `1`.  Hence the two branches are not interchangeable: the `i > 0`
correction `beta / alpha_old * gamma` flips the sign of the step length. -/
theorem branches_differ_on_witness : alpha0 12 10 ≠ alphaNext 2 12 6 10 := by
  decide

/-- Non-singular check for the earlier document shape: with
`gamma = gammaold = 6`, `delta = 12`, `alpha_old = 1` the line-128 denominator
is `6`, `alpha * denominator = gamma`, and the cleared form agrees. -/
theorem alphaNext_defining_and_cleared :
    alphaNext 1 6 6 12 * alphaDenom 1 6 6 12 = 6 ∧
      alphaNext 1 6 6 12 = 1 ∧ alphaCleared 1 6 6 12 = 1 := by
  refine ⟨?_, ?_, ?_⟩ <;> decide

/-- Main checked claim: on the finite witness
(`alpha_old, gamma, gammaold, delta) = (2, 12, 6, 10)`
the line-128 step length is `-6`, it satisfies the invariant
`alpha * (delta - beta / alpha_old * gamma) = gamma`, the cleared form agrees,
and the `i == 0` branch (line 121) gives the different value `1`, so the
`i > 0` correction term is load-bearing. -/
theorem proposal :
    alphaNext 2 12 6 10 = -6 ∧
      alphaNext 2 12 6 10 * alphaDenom 2 12 6 10 = 12 ∧
      alphaCleared 2 12 6 10 = -6 ∧
      alpha0 12 10 = 1 ∧
      alpha0 12 10 ≠ alphaNext 2 12 6 10 := by
  refine ⟨?_, ?_, ?_, ?_, ?_⟩ <;> decide

end Swarm
