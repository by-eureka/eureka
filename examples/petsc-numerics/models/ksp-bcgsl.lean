/-
Lean model of the residual-norm-maxima bookkeeping in `KSPSolve_BCGSL`
(`src/ksp/ksp/impls/bcgsl/bcgsl.c`, commit 6a416413e7b2a40f0a13d928bcbb657bfe50a5b0).

Source mapping (line numbers of the pinned file in `.txt` form, C lines 11-298):
  * l.48-49   `rnmax_computed = zeta0; rnmax_true = zeta0;`  -- initial state, equal
  * l.138-139 `if (rnmax_computed < nrm0) rnmax_computed = nrm0;`
              `if (rnmax_true < nrm0) rnmax_true = nrm0;`     -- max-accumulation (BiCG loop)
  * l.269-270 same pair of max updates after the polynomial part
  * l.272     `bUpdateX = (zeta < delta*zeta0 && zeta0 <= rnmax_computed)`
  * l.273     `if ((zeta < delta*rnmax_true && zeta0 <= rnmax_true) || bUpdateX)`
  * l.277     `rnmax_true = zeta;`                            -- reset of the "true" maximum
  * l.283     `rnmax_computed = zeta;`                        -- reset of the "computed" maximum

Only the *order* of the two resets and the max-accumulation matter, so the model is
integer-valued (`ℕ` stands for the real residual norms, which C keeps as `PetscReal`).
-/

namespace Swarm

/-- The max-accumulation step applied to the pair (rnmax_computed, rnmax_true)
at bcgsl.c:138-139 and again at bcgsl.c:269-270. -/
def accumMax (c t nrm : Nat) : Nat × Nat := (max c nrm, max t nrm)

/-- The accurate-update block of one outer iteration (bcgsl.c:269-286).

`restartX` is the truth value of `bUpdateX` (l.272) and `restartT` the truth value of
the disjunction at l.273 (`... || bUpdateX`); both are read on the accumulators
*after* the max step of l.269-270, as in C.  The resets are
`rnmax_true := zeta` (l.277) and, when `bUpdateX` also holds, `rnmax_computed := zeta`
(l.283), i.e. the "true" reset always happens first and the "computed" reset only
refines it to the same value. -/
def normStep (c t nrm : Nat) (restartX restartT : Bool) : Nat × Nat :=
  if restartT = true then (if restartX = true then (nrm, nrm) else (max c nrm, nrm))
  else (max c nrm, max t nrm)

/-! ### The invariant

`rnmax_computed` dominates `rnmax_true` throughout the solver: the two start equal
(l.48-49), the max step is applied identically to both (l.138-139, l.269-270), and a
reset of `rnmax_true` alone (l.277) happens only after the max step, so the new value
`zeta <= rnmax_true <= rnmax_computed`; when `rnmax_computed` is reset as well
(l.283) both become `zeta`.  Consequently the guard `zeta0 <= rnmax_computed`
at l.272 is never harder to satisfy than `zeta0 <= rnmax_true` at l.273. -/

theorem normStep_true_le_computed (c t nrm : Nat) (bX bT : Bool) (h : t ≤ c) :
    (normStep c t nrm bX bT).2 ≤ (normStep c t nrm bX bT).1 := by
  unfold normStep
  split
  · split <;> omega
  · omega

/-- Witness distinguishing the two reset branches on finite inputs (l.277 vs l.283):
with `c = 5`, `t = 3`, `zeta = 1` the branch `restartT` without `bUpdateX` leaves the
computed maximum at 5 while the true maximum drops to 1, whereas with `bUpdateX` both
become 1.  Both outputs satisfy the invariant. -/
theorem normStep_branch_witness :
    normStep 5 3 1 false true = (5, 1) ∧ normStep 5 3 1 true true = (1, 1) ∧
      (normStep 5 3 1 false true).2 ≤ (normStep 5 3 1 false true).1 := by
  refine ⟨?_, ?_, ?_⟩ <;> decide

end Swarm

/-- Main claim: `rnmax_true ≤ rnmax_computed` is an invariant of the accurate-update
step of BCGSL (bcgsl.c:48-49, 138-139, 269-286). -/
theorem Swarm.proposal (c t nrm : Nat) (bX bT : Bool) (h : t ≤ c) :
    (Swarm.normStep c t nrm bX bT).2 ≤ (Swarm.normStep c t nrm bX bT).1 :=
  Swarm.normStep_true_le_computed c t nrm bX bT h
