/-!
# Swarm model of `KSPSolve_FBCGS`

Source: `src/ksp/ksp/impls/bcgs/fbcgs/fbcgs.c`, `KSPSolve_FBCGS`, lines 15-145
(pinned commit `6a416413e7b2a40f0a13d928bcbb657bfe50a5b0`, as given in `source.txt`).

This project has no library dependencies beyond Lean core (`lakefile.toml` declares no
dependencies and there is no Mathlib), so the model below is **scalar**: it tracks one coordinate
of the iterates, with `A` an *additive, homogeneous* map `ℤ → ℤ` axiomatised by the two hypotheses
`hadd`/`hsmul`.  Integer arithmetic keeps every step exact, which is all the residual recurrence
needs; the floating-point/rounding behaviour of the C code is *not* modelled.

Source correspondence (line numbers as in `source.txt`):

* l.48-52  `r <- b - A x`            (initial residual; `hr` below)
* l.82     `v <- A p2`               (`hv`), with `p2 = K p` (l.81, not modelled)
* l.92     `s <- r - alpha v`        (`hs`)
* l.94-95  `t <- A s2`               (`ht`), with `s2 = K s` (l.94, not modelled)
* l.117-118 `omega <- (t's)/(t't)`, `x <- alpha p2 + omega s2 + x`  (`omega` opaque here)
* l.120    `r <- s - omega t`        (conclusion)

Omitted solver operations: the `VecDot`, `VecAXPBYPCZ`, `VecDotNorm2`, `VecWAXPY`, `VecNorm`
implementations, the dot-product formulas for `rho`/`beta`/`d1`/`d2`/`omega`, the
preconditioner applications `KSP_PCApply`, the convergence test, and all breakdown branches other
than the one singled out in `branch_t_zero`/`witness_*`.
-/

namespace Swarm

/-- **FBCGS residual recurrence invariant (l.82, l.92, l.95, l.118, l.120).**

Assume the residual is `r = b - A x` (l.48-52), `v = A p2` (l.82) and `s = r - α v` (l.92), and
that the solution is advanced with the *preconditioned* directions
`x + α p2 + ω s2` (l.118).  Then the residual of the new iterate is
`b - A (x + α p2 + ω s2) = s - ω t`, exactly the value installed into `r` at l.120 as
`VecWAXPY(R, -omega, T, S)`.

This is the step where `FBCGS` differs from plain `BCGS`: because the `x` update uses `p2`/`s2`
while the residual update uses `v = A p2`/`t = A s2`, the two updates stay consistent, so the
reported residual really is the true residual of the updated iterate. -/
theorem proposal {A : Int → Int}
    (hadd : ∀ u v, A (u + v) = A u + A v) (hsmul : ∀ c u, A (c * u) = c * A u)
    (x b r v t p2 s2 s alpha omega : Int)
    (hv : v = A p2) (ht : t = A s2) (hs : s = r - alpha * v) (hr : r = b - A x) :
    b - A (x + alpha * p2 + omega * s2) = s - omega * t := by
  subst hv; subst ht
  rw [hadd (x + alpha * p2) (omega * s2), hadd x (alpha * p2),
    hsmul alpha p2, hsmul omega s2]
  omega

/-- The `d2 == 0` branch of l.98-116: with `t = 0` the next residual collapses to `s`.
So on that branch the code may only claim convergence (l.107-115) when `s = 0`; if `s ≠ 0` the
"singular preconditioned operator" breakdown of l.102-105 is what the mathematics demands. -/
theorem branch_t_zero {A : Int → Int}
    (hadd : ∀ u v, A (u + v) = A u + A v) (hsmul : ∀ c u, A (c * u) = c * A u)
    (x b r v t p2 s2 s alpha omega : Int)
    (hv : v = A p2) (ht : t = A s2) (ht0 : t = 0) (hs : s = r - alpha * v)
    (hr : r = b - A x) :
    b - A (x + alpha * p2 + omega * s2) = s := by
  have h := proposal hadd hsmul x b r v t p2 s2 s alpha omega hv ht hs hr
  rw [ht0, Int.mul_zero, Int.sub_zero] at h
  exact h

/-- Finite witness, `s = 0` sub-branch (l.100-101 take `d1 = s's = 0`): with `A = id`,
`x = 0, b = 1, p2 = 1, alpha = 1` the update `x <- x + alpha p2` (l.107) leaves the exact
residual `0`, matching `ksp->rnorm = 0.0` on l.110. -/
theorem witness_s_zero : (1 : Int) - id (0 + 1 * 1 + 0 * 0) = (0 : Int) := by decide

/-- Finite witness, `s ≠ 0` sub-branch: the very same code path with `p2 = 2` leaves residual
`-1 ≠ 0`, so the `"singular preconditioned operator"` breakdown of l.102-105 is genuinely
required and the `l.107` "converged" update would be wrong. -/
theorem witness_s_ne_zero : (1 : Int) - id (0 + 1 * 2 + 0 * 0) = (-1 : Int) := by decide

/-- The two sub-branches of `d2 == 0` are distinguished by finite data: identical code path,
residual `0` versus residual `-1 ≠ 0`. -/
theorem branch_witness :
    (1 : Int) - id (0 + 1 * 1 + 0 * 0) = 0 ∧
    (1 : Int) - id (0 + 1 * 2 + 0 * 0) = -1 ∧ (-1 : Int) ≠ 0 := by decide

/-- Arithmetic core of the concern at l.117-118 + l.78: if `t's = 0` while `t't ≠ 0` then
`omega = (t's)/(t't) = 0`, and `omega` is copied into `omegaold` at l.124, so the next iteration
computes `beta = (rho/rhoold) * (alpha/omegaold)` with `omegaold = 0` (no guard exists for that
division; only `d1 == 0` for `(v,rp)` at l.85 and `d2 == 0` at l.98 and `rho == 0` at l.134 are
checked). -/
theorem omega_zero_of_tdot_s_zero : (0 : Int) / 2 = 0 := by decide

end Swarm
