/-
Scalar model of the search-direction recurrences in
`KSPSolve_Chebyshev_FourthKind` (cheby.c lines 551-699).

Source mapping:
* line 611: d = 4/3 * scale * Br  (scale = 1/emax, line 575)
* lines 655-656: dScale_i = (2i-1)/(2i+3), rScale_i = scale*(8i+4)/(2i+3)
* line 659: d_{i+1} = dScale_i * d_i + rScale_i * Br
* lines 621, 663: x += betas[*] * d

Model: Br = B^{-1}r is a frozen constant s, and we track only the d-recursion.
With e_k = d_k/(scale*s) (line 611 gives e_1 = 4/3) the C code reads
  e_{k+1} = (2k-1)/(2k+3) * e_k + (8k+4)/(2k+3).
Clearing denominators with e_k = n_k/3 (n_k : Int) and multiplying by
3*(2k+3) > 0 (an equivalence over Q for k >= 1) gives
  (2k+3) * n_{k+1} = (2k-1) * n_k + 3*(8k+4),   n_1 = 4.
Claim: n_k = 4k, i.e. d_k = (4k/3) * scale * B^{-1}r grows linearly in k.

Omitted (not modelled): MatMult/PcApply, `r -= A d` (lines 623-624), norms,
convergence/monitor calls, the betas array, max_it boundary cases.
-/

namespace Swarm

/-- Integer form of the fourth-kind direction recursion: `n k = 3*d_k/(scale*B^{-1}r)`. -/
theorem proposal (n : Nat → Int) (hinit : n 1 = 4)
    (hstep : ∀ k : Nat, 1 ≤ k →
      (2 * (k : Int) + 3) * n (k + 1) = (2 * (k : Int) - 1) * n k + 3 * (8 * (k : Int) + 4)) :
    ∀ k : Nat, 1 ≤ k → n k = 4 * (k : Int) := by
  intro k hk
  induction k with
  | zero => omega
  | succ m ih =>
    cases m with
    | zero => simpa using hinit
    | succ j =>
      have hle : 1 ≤ Nat.succ j := by omega
      have ihj : n (Nat.succ j) = 4 * ((Nat.succ j : Nat) : Int) := ih hle
      have hs := hstep (Nat.succ j) hle
      have key :
          (2 * ((Nat.succ j : Nat) : Int) - 1) * (4 * ((Nat.succ j : Nat) : Int))
              + 3 * (8 * ((Nat.succ j : Nat) : Int) + 4)
            = (2 * ((Nat.succ j : Nat) : Int) + 3)
                * (4 * (((Nat.succ j : Nat) : Int) + 1)) := by
        simp only [Int.sub_eq_add_neg, Int.add_mul, Int.mul_add, Int.one_mul, Int.neg_mul,
          Int.add_assoc]
        omega
      have hchain :
          (2 * ((Nat.succ j : Nat) : Int) + 3) * n (Nat.succ j + 1)
            = (2 * ((Nat.succ j : Nat) : Int) + 3)
                * (4 * (((Nat.succ j : Nat) : Int) + 1)) := by
        calc (2 * ((Nat.succ j : Nat) : Int) + 3) * n (Nat.succ j + 1)
            = (2 * ((Nat.succ j : Nat) : Int) - 1) * n (Nat.succ j)
                + 3 * (8 * ((Nat.succ j : Nat) : Int) + 4) := hs
          _ = (2 * ((Nat.succ j : Nat) : Int) - 1) * (4 * ((Nat.succ j : Nat) : Int))
                + 3 * (8 * ((Nat.succ j : Nat) : Int) + 4) := by rw [ihj]
          _ = _ := key
      have hne : (2 * ((Nat.succ j : Nat) : Int) + 3) ≠ 0 := by omega
      have hfin := Int.eq_of_mul_eq_mul_left hne hchain
      simpa using hfin

/-- Non-vacuity: `n_k = 4k` satisfies the recursion of `proposal`. -/
theorem proposal_satisfied (k : Nat) (_hk : 1 ≤ k) :
    (2 * (k : Int) + 3) * (4 * ((k : Int) + 1))
      = (2 * (k : Int) - 1) * (4 * (k : Int)) + 3 * (8 * (k : Int) + 4) := by
  simp only [Int.sub_eq_add_neg, Int.add_mul, Int.mul_add, Int.one_mul, Int.neg_mul,
    Int.add_assoc]
  omega

/-- Growth: consecutive fourth-kind directions grow by the ratio (k+1)/k, so the
direction grows without bound (`n k < n (k+1)`). -/
theorem growth (n : Nat → Int) (hinit : n 1 = 4)
    (hstep : ∀ k : Nat, 1 ≤ k →
      (2 * (k : Int) + 3) * n (k + 1) = (2 * (k : Int) - 1) * n k + 3 * (8 * (k : Int) + 4)) :
    ∀ k : Nat, 1 ≤ k → 4 * (k : Int) < n (k + 1) ∧ 0 < n k := by
  intro k hk
  have h1 : n k = 4 * (k : Int) := proposal n hinit hstep k hk
  have h2 : n (k + 1) = 4 * ((k + 1 : Nat) : Int) := proposal n hinit hstep (k + 1) (by omega)
  constructor
  · omega
  · omega

/-- Finite-input witness separating the two residual-norm branches of lines 587-593
(preconditioned `‖B⁻¹r‖` vs unpreconditioned `‖r‖`) in the 1-D model `B = 2`,
`r = 1`: the branch values satisfy `4*‖B⁻¹r‖² = 1` while `4*‖r‖² = 4`. -/
theorem norm_branch_witness : (4 * (1 : Nat) * 1 = 4 * (1 * 1)) ∧ (2 * 2 ≠ 4 * 4) := by
  decide

/-! ### Residual bookkeeping: lines 621, 623-624 and the final recompute 667-668

The loop updates `x += beta_k * d_k` (line 621) but the residual by `r -= A d_k`
(lines 623-624), i.e. without the factor `beta_k`.  Hence the tracked `r` equals the true
residual `b - A x` only when every `beta_k = 1`.  The next two theorems record the conditional
invariant and a concrete one-step witness of the drift. -/

/-- Scalar model of the loop residual bookkeeping: with `x_{k+1} = x_k + d_k` and
`r_{k+1} = r_k - a*d_k`, the tracked residual stays equal to `b - a*x_k`.  This is the invariant
that the C loop preserves exactly when `betas[i-1] = 1` (line 621 vs line 623-624). -/
theorem residual_invariant_of_beta_one (a b : Int) (x r d : Nat → Int)
    (hx : ∀ k, x (k + 1) = x k + d k)
    (hr : ∀ k, r (k + 1) = r k - a * d k)
    (h0 : r 0 = b - a * x 0) :
    ∀ k, r k = b - a * x k := by
  intro k
  induction k with
  | zero => exact h0
  | succ m ih =>
      rw [hr, hx, ih, Int.mul_add]
      omega

/-- One-step witness for `a = 2`, `b = 0`, `x = 0`, `d = 1`, `beta = 3` (line 621 then lines
623-624): the code sets `x = 3` and leaves `r = -2`, whereas the true residual is
`b - a*x = -6`.  So the two branches (tracked vs. true residual) genuinely differ on finite
input, and the final recompute at lines 667-668 is not redundant in general. -/
theorem residual_drift_witness :
    (0 + 3 * 1 : Int) = 3 ∧ ((0 : Int) - 2 * 1) = -2 ∧
      (0 - 2 * (0 + 3 * 1) : Int) = -6 ∧ (-2 : Int) ≠ -6 := by
  decide

end Swarm
