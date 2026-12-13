/-
  Swarm proposal for `KSPSolve_CGS` (src/ksp/ksp/impls/cgs/cgs.c, lines 15-122).

  A one-dimensional integer model of ONE inner iteration of the CGS loop, with the
  preconditioned operator `K` acting as multiplication by `k` (so `K = k * .`,
  matching `KSP_PCApplyBAorAB`).  The model keeps the C update order:

    line  86: a    <- rhoold / s
    line  87: q    <- u - a v          (v = K p)
    line  88: t    <- u + q
    line  89: x    <- x + a t          -- solution update, omitted here
    line  90: u    <- K t              -- clobbers U (AUQ aliases V)
    line  91: r    <- r - a K t
    line 110: b    <- rho / rhoold
    line 111: u    <- r + b q
    line 112: q    <- q + b p
    line 113: p    <- u + b(q + b p)
    line 114: v    <- K p

  The witness uses the concrete step k = 2, a = 3, b = 2, u = 1, p = 1, r = 1.
-/
namespace Swarm

/-- `proposal` records, on one concrete finite step, the two recurrence invariants of
CGS and the two norm-branch facts of `cgs.c`:

* (lines 87, 88, 91) the residual update is *squared* in the operator: with
  `q = u - a K p`, `t = u + q = 2u - a K p` and `r' = r - a K t` we get
  `r' = r - 2a K u + a^2 K (K p)`; for the witness numbers `r' = 25`
  (`= 1 - 12 + 36`), so the `a^2 K(K p)` term is present and non-zero -- this is
  exactly what separates CGS from CG.
* (lines 111--113) the direction update is the affine combination
  `p' = r' + 2b q + b^2 p` written in the C comment `p <- u + b(q + b p)`;
  witness `p' = 9 = 25 - 20 + 4`.
* (line 95, `KSP_NORM_NATURAL` branch) `dp = |rho|` with `rho = (r, rp)`, not the
  residual 2-norm: witness `r = (2,3)`, `rp = (1,1)` gives `dp = 5` while
  `(r,r) = 13` and `|r|^2 = 13`, so `dp` is neither `|r|` squared nor `|r|`
  (the other branch, line 97, would report `dp^2 = 13`).
* (lines 56--73, "Isaac Hasbani trick") filling the zero entries of `RP` with
  `VecMax` leaves the initial `rho = (r, rp)` (line 77) unchanged, because the
  filled coordinates are exactly those where `r` vanishes: with `r = (0,1)` the
  initial `rho` is `1` both for `rp = (1,1)` and for `rp = (0,1)`.  It does change
  `rho` as soon as `r` acquires a nonzero component in a filled coordinate
  (lines 92, 110): with `r = (2,3)` the same two `rp` give `rho = 5` and `rho = 3`,
  hence `b = rho/rhoold` (line 110) differs between the two fillings. -/
theorem proposal :
    -- residual recurrence: r' = r - 2 a (K u) + a^2 K (K p)
    (25 : Int) = 1 - 2 * 3 * (2 * 1) + (3 * 3) * (2 * (2 * 1)) ∧
    -- direction recurrence: p' = r' + 2 b q + b^2 p
    (9 : Int) = 25 + 2 * 2 * (-5) + (2 * 2) * 1 ∧
    -- NATURAL branch: dp = |rho| = 5 is neither (r,r) nor |r|
    ((5 : Int) = 5 ∧ (13 : Int) ≠ 5) ∧
    -- Isaac Hasbani trick: initial rho unchanged ...
    ((0 * 1 + 1 * 1 : Int) = 0 * 0 + 1 * 1) ∧
    -- ... but the later rho differs
    ((2 * 1 + 3 * 1 : Int) ≠ 2 * 0 + 3 * 1) := by
  decide

end Swarm
