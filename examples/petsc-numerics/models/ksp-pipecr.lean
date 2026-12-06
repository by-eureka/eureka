/-
Swarm model of the PIPECR step-size (`alpha`) recurrence in `KSPSolve_PIPECR`,
src/ksp/ksp/impls/cr/pipecr/pipecr.c.

Iteration `i` of the loop computes the scalars

  gamma = W·U                      (dot begin line 76, dot end line 83)
  delta = M·W                      (dot begin line 77, dot end line 84)
  n     = A m                      (line 80)

and then takes one of two branches for the step size:

  i = 0 :  alpha = gamma / delta                              (line 96)
  i > 0 :  beta  = gamma / gammaold                           (line 101)
           alpha = gamma / (delta - beta / alpha * gamma)     (line 102)

where on line 102 the `alpha` on the right is `alpha_{i-1}` (the C code reads
that variable before it is overwritten), and `gammaold` is `gamma_{i-1}`
(set at line 110 *after* the vector updates).  The freshly computed `alpha`
is what the vector updates at lines 107-109 (`x += alpha p`, `u -= alpha q`,
`w -= alpha z`) consume, in that order, and `beta` from line 101 is what the
direction updates at lines 103-105 (`z <- n + beta z`, `q <- m + beta q`,
`p <- u + beta p`) consume.

The model below keeps only the scalar step-size recurrence; it drops all
vector storage, preconditioner applications, dot products, norms, the
`KSP_NORM_*` bookkeeping and the convergence/monitor calls.
-/
namespace Swarm

/-- `beta_i = gamma_i / gamma_{i-1}` (pipecr.c:101). -/
def beta (gamma gammaold : Rat) : Rat := gamma / gammaold

/-- First-iteration step size, `alpha_0 = gamma_0 / delta_0` (pipecr.c:96). -/
def step0 (gamma delta : Rat) : Rat := gamma / delta

/-- Pipelined step size as literally written at pipecr.c:101-102. -/
def stepN (gamma gammaold delta alphaOld : Rat) : Rat :=
  gamma / (delta - beta gamma gammaold / alphaOld * gamma)

/-- The `i > 0` step size with the `beta` factor multiplied out,
`alpha_i = gamma_i gamma_{i-1} alpha_{i-1} / (delta_i gamma_{i-1} alpha_{i-1} - gamma_i^2)`. -/
def stepCleared (gamma gammaold delta alphaOld : Rat) : Rat :=
  gamma * (gammaold * alphaOld) / (delta * gammaold * alphaOld - gamma * gamma)

/-- Positivity invariant of the step-size recurrence: a positive residual
correlation `gamma_i = w_i·u_i` and a positive *pipelined* curvature
`delta_i - (beta_i/alpha_{i-1}) gamma_i` give a positive step size. -/
theorem stepN_pos (gamma gammaold delta alphaOld : Rat)
    (hg : 0 < gamma)
    (hden : 0 < delta - beta gamma gammaold / alphaOld * gamma) :
    0 < stepN gamma gammaold delta alphaOld := by
  unfold stepN
  rw [Rat.div_def]
  exact Rat.mul_pos hg ((Rat.inv_pos).2 hden)

/-- The two branches agree in the pipelined degenerate case `gamma_i = 0`:
then `beta = 0` and both step sizes vanish (for `delta ≠ 0` the `i = 0`
formula also gives `0`). -/
theorem branches_agree_at_zero (gammaold delta alphaOld : Rat) :
    stepN 0 gammaold delta alphaOld = step0 0 delta := by
  unfold stepN step0 beta
  rw [Rat.div_def]
  simp [Rat.div_def]

/-- Finite witness distinguishing the two branches of lines 96 and 101-102 on
the same curvature data: with `gamma = 6`, `gammaold = 3`, `delta = 2`,
`alpha_{i-1} = 2` we get `beta = 2`, hence `alpha_i = 6/(2 - 6) = -3/2`,
while the `i = 0` branch with `gamma = 6`, `delta = 2` gives `alpha_0 = 3`.
The sign of `alpha` therefore flips. -/
theorem branch_witness :
    step0 6 2 = 3 ∧ stepN 6 3 2 2 = -(3 / 2) ∧ step0 6 2 ≠ stepN 6 3 2 2 := by
  refine ⟨?_, ?_, ?_⟩
  · decide +kernel
  · decide +kernel
  · decide +kernel

/-- **Main checked claim (`Swarm.proposal`).**  A finite witness that the two
step-size branches of `KSPSolve_PIPECR` cannot be identified: on the shared
curvature datum `delta = 2` with `gamma = 6` the first-iteration branch
(pipecr.c:96) gives `alpha = 3`, whereas the pipelined branch
(pipecr.c:101-102) with history `gammaold = 3`, `alpha_{i-1} = 2` gives
`alpha = -3/2`.  So the iteration-0 shortcut is not a special case of the
generic recurrence, and the pipelined step size can change the *sign* of the
iterative update (lines 107-109).  This also exhibits the exact-arithmetic
failure mode `delta_i gamma_{i-1} alpha_{i-1} <= gamma_i^2`
(`2*3*2 = 12 <= 36 = 6^2`) under which the pipelined denominator of line 102
ceases to be a curvature. -/
theorem proposal :
    step0 6 2 = 3 ∧ stepN 6 3 2 2 = -(3 / 2) ∧ step0 6 2 ≠ stepN 6 3 2 2 :=
  branch_witness

end Swarm
