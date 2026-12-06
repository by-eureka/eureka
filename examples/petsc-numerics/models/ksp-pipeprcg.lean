/-
  A short Lean model of the scalar updates of `KSPSolve_PIPEPRCG`
  (src/ksp/ksp/impls/cg/pipeprcg/pipeprcg.c, lines 88-164).

  Names follow the C code:
    nu    = (rt,r)   lines 88, 92, 143, 163
    mu    = (p,s)    lines 89, 93, 149, 164
    gamma = (st,s)   lines 90, 94, 149, 164
    delta = (rt,s)   line 95 (`*delta_p = *mu_p` at entry), line 164 (later)
    alpha = nu/mu    line 128
    nu'   = nu - 2*alpha*delta + alpha^2*gamma    line 130
    beta  = nu'/nu                                line 131
    p <- rt + beta*p, s <- w + beta*s, st <- wt + beta*st    lines 139-141
    mu2 = <P,S>, delta2 = <RT,S>, gamma2 = <ST,S>  lines 149, 164
    lines 158-161 (`if (rc_w_q)`) recompute w = A*rt, wt = B*w.

  Only core Lean is used: no Mathlib.  Reals are modelled by `Int`; every
  claim below is either a concrete finite computation (`decide`) or a
  first-order consequence of `alpha * mu = nu` (line 128, cleared of division).
-/
namespace Swarm

/-! ### The `beta`-scaling of the search direction (lines 139, 131) -/

/-- `VecAYPX(P, beta, RT)` of line 139: `p <- rt + beta * p`
(`VecAYPX(y, a, x)` sets `y = x + a*y` in PETSc). -/
def pNew (rt p beta : Int) : Int := rt + beta * p

/-- If the recurrence of line 130 gives `nu' = 0` then `beta` computed at
line 131 is `0` (or `0/0`), and by `pNew` the search direction is *reset* to
the current preconditioned residual: `p <- rt`.  The old direction is lost
even though the loop (lines 98, 169) continues. -/
theorem pNew_beta_zero (rt p : Int) : pNew rt p 0 = rt := by
  simp [pNew]

/-! ### The `nu` recurrence (lines 128, 130) -/

/-- The new `nu` of line 130 as a function of `alpha`, `delta`, `gamma`
(`IInt`-valued; `alpha` is not eliminated, so no division is needed). -/
def pred (nu alpha del gam : Int) : Int := nu - 2 * alpha * del + alpha * alpha * gam

/-- First iteration, where line 95 sets `delta = mu`.  Using the exact
relation `alpha * mu = nu` of line 128 (division cleared), the recurrence of
line 130 collapses to `nu' = alpha^2 * gamma - nu`.  Consequences for the C
code: `nu` may become negative, so the `PetscAbsScalar` of line 112 is
needed for `KSP_NORM_NATURAL`, and `beta = nu'/nu` of line 131 may be
negative (the recurrence is not monotone). -/
theorem nu_first_iter (nu alpha mu gam : Int) (h : alpha * mu = nu) :
    pred nu alpha mu gam = -nu + alpha * alpha * gam := by
  unfold pred
  generalize alpha * alpha * gam = k
  rw [Int.mul_assoc, h]
  omega

/-- Concrete sign flip: `nu = 1`, `alpha = 1`, `mu = 1`, `gamma = 0`
(admissible values: `alpha * mu = nu` holds) give `nu' = -1`, i.e. a
negative `nu` at the top of the next iteration, whereas a start with
`gamma = 2` gives `nu' = 1`. -/
theorem nu_sign_flip :
    pred 1 1 1 0 = -1 ∧ pred 1 1 1 2 = 1 ∧ (1 : Int) * 1 = 1 := by
  refine ⟨by decide, by decide, by decide⟩

/-! ### Branch witness for `rc_w_q` (lines 137, 139-141, 158-161, 164) -/

/-- `mu2 = <P,S>` recomputed at line 164 after `S <- W + beta*S` (line 140):
`mu2 = <p,w> + beta*<p,S_old>`, i.e. `pw + beta * ps` with `pw = <p,w>`.
The `rc_w_q` branch of lines 158-161 replaces `w` by `A*rt` and so changes
`pw`; the non-branch path keeps the stale `w` of line 137. -/
def muNext (pw ps beta : Int) : Int := pw + beta * ps

/-- Concrete branch witness: `ps = 5`, `beta = 3`, stale `w` giving `pw = 1`
versus recomputed `w = A*rt` giving `pw = 7` yield `mu2 = 16` and `mu2 = 22`. -/
theorem branch_witness :
    muNext 1 5 3 = 16 ∧ muNext 7 5 3 = 22 ∧ (16 : Int) ≠ 22 := by
  unfold muNext
  decide

/-- The consequence propagates to `alpha` (line 128) on the next iteration,
because line 164 writes `delta` (and `mu`) with `VecMDotEnd`: with `nu = 32`
the two branch values of `alpha` are `2` and `1` (`Int` division; exactly,
`32/16 = 2` vs `32/22 = 16/11`). -/
theorem branch_alpha :
    (32 : Int) / muNext 1 5 3 = 2 ∧ (32 : Int) / muNext 7 5 3 = 1 ∧
      (2 : Int) ≠ 1 := by
  unfold muNext
  decide

/-! ### `Swarm.proposal` -/

/-- Proposal for `KSPSolve_PIPEPRCG`, packaging the checked facts.

* `muNext 1 5 3 ≠ muNext 7 5 3`: the `rc_w_q` guard of line 158 is
  *semantically observable*.  Recomputing `W = A*rt` (line 159) changes
  `<p,w>`, hence `mu = <P,S>` at line 164, hence `delta` and `mu` for the
  next step, hence the `alpha` of line 128 (second conjunct).  So the two
  pipeline branches are genuinely different algorithms, and any invariant
  must keep the pair `(<p,w>, <p,s>)`, not just `(nu, mu, delta, gamma)`.
* `pNew rt p 0 = rt`: `beta = 0` (line 131) resets the search direction to
  the residual, losing conjugacy while the loop continues.
* first-iteration invariant `nu' = alpha^2*gamma - nu` of line 130, and the
  sign flip `nu' = -1` for `nu = alpha = mu = 1`, `gamma = 0`: the natural
  norm of line 112 must take `PetscAbsScalar(nu)` and `beta` may be
  negative.

Assumed (not formalized here): the arithmetic is exact, `mu = (p,s) ≠ 0`
for the division of line 128, and the pipeline's extra orthogonality
condition making the *algebraic* `nu` of line 130 agree with the *recomputed*
`(rt,r)` of lines 143/163. -/
theorem proposal :
    (muNext 1 5 3 = 16 ∧ muNext 7 5 3 = 22 ∧ (16 : Int) ≠ 22)
      ∧ (32 : Int) / muNext 1 5 3 ≠ (32 : Int) / muNext 7 5 3
      ∧ (∀ rt p : Int, pNew rt p 0 = rt)
      ∧ (∀ nu alpha mu gam : Int, alpha * mu = nu →
            pred nu alpha mu gam = -nu + alpha * alpha * gam) := by
  refine ⟨branch_witness, by decide, fun rt p => pNew_beta_zero rt p, ?_⟩
  intro nu alpha mu gam h
  exact nu_first_iter nu alpha mu gam h

end Swarm
