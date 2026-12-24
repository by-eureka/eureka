/-!
# A core-Lean model of the stage-abscissa selection in `TSSSPStep_RK_3`

Source: `src/ts/impls/explicit/ssp/ssp.c`, lines 85-133 (commit 6a416413).

Relevant lines:

* `93  s = ssp->nstages;`
* `94  n = (PetscInt)(PetscSqrtReal((PetscReal)s) + 0.001);`
* `95  r = s - n;`
* `96  PetscCheck(n * n == s, ...)`  -- so `s = n*n` and `r = n*n - n`.
* `101 c = (i < n * (n + 1) / 2) ? 1. * i / (s - n) : (1. * i - n) / (s - n);`
  (the identical formula on lines 109, 116, 124)
* `120 VecAXPBYPCZ(work[0], 1. * n / (2 * n - 1.), (n - 1.) * dt / (r * (2 * n - 1)),
       (n - 1.) / (2 * n - 1.), work[1], F);`

The model below keeps only the *index arithmetic*: the stage count `s = n*n`, the loop
denominator `r = s - n`, the branch test `i < n*(n+1)/2` and the resulting numerator of the
stage abscissa `c`.  A stage time is `t0 + c*dt` with `c = num / r`; we prove `0 ≤ num ≤ r`
together with `r > 0`, i.e. `0 ≤ c ≤ 1`, so every stage time stays inside `[t0, t0+dt]`.
We also check that the two weights used at line 120 have numerators summing to their common
denominator `2n-1`.
-/

namespace Swarm

/-- `s = ssp->nstages` (ssp.c:93).  The `PetscCheck` on ssp.c:96 forces `s = n*n` with
`n` as computed on ssp.c:94. -/
def nstages (n : Nat) : Nat := n * n

/-- `r = s - n` (ssp.c:95), written as `n*(n-1)` so that it is usable without Nat truncation;
`R_eq` below shows this is `n*n - n` for `1 ≤ n`. -/
def R (n : Nat) : Nat := n * (n - 1)

/-- The branch test that all four abscissa formulas use (ssp.c:101,109,116,124):
`i < n * (n + 1) / 2`. -/
def earlyBranch (n i : Nat) : Bool := i < n * (n + 1) / 2

/-- Numerator of the stage abscissa `c`: line 101/109/116/124 selects
`c = i / (s-n)` in the early branch and `c = (i - n) / (s-n)` afterwards. -/
def stageNum (n i : Nat) : Nat := if earlyBranch n i then i else i - n

/-- `r = n*n - n`, matching the C expression `s - n` (ssp.c:95) literally. -/
theorem R_eq (n : Nat) (hn : 1 ≤ n) : R n = n * n - n := by
  unfold R
  rw [Nat.mul_sub_left_distrib, Nat.mul_one]

/-- `r > 0` for every admissible stage count `s = n*n ≥ 4`, i.e. `n ≥ 2`. -/
theorem R_pos (n : Nat) (hn : 2 ≤ n) : 0 < R n := by
  unfold R
  exact Nat.mul_pos (by omega) (by omega)

/-- The early branch of the abscissa formula never overshoots `r`:
`n*(n+1)/2 ≤ r + 1`.  (For `n ≥ 3` this even gives `n*(n+1)/2 ≤ r`.) -/
theorem half_le_R_succ (n : Nat) (hn : 2 ≤ n) : n * (n + 1) / 2 ≤ R n + 1 := by
  rw [Nat.div_le_iff_le_mul (by decide)]
  have h1 : n * (n + 1) = n * n + n := by rw [Nat.mul_add, Nat.mul_one]
  -- `n + n*(n-1) = n*n`, written without truncating subtraction.
  have hd : n + n * (n - 1) = n * n := by
    calc n + n * (n - 1) = n * (n - 1) + n := Nat.add_comm n _
      _ = n * (n - 1) + n * 1 := by rw [Nat.mul_one]
      _ = n * ((n - 1) + 1) := by rw [Nat.mul_add]
      _ = n * n := by rw [Nat.sub_add_cancel (by omega)]
  -- `3n ≤ n² + 2` for `n ≥ 2`, i.e. `(n-1)(n-2) ≥ 0`.
  have key : 3 * n ≤ n * n + 2 := by
    have h : n * n = n * (n - 2) + n * 2 := by rw [← Nat.mul_add, Nat.sub_add_cancel hn]
    have h2 : n ≤ n * (n - 2) + 2 := by
      rcases Nat.lt_or_ge 2 n with hlt | hge
      · have h1 : 1 ≤ n - 2 := by omega
        have h3 : n * 1 ≤ n * (n - 2) := Nat.mul_le_mul_left n h1
        rw [Nat.mul_one] at h3
        omega
      · have hn2 : n = 2 := by omega
        subst hn2
        omega
    omega
  have hd' : R n = n * (n - 1) := rfl
  rw [hd']
  omega

/-- The late branch index `i ≥ n*(n+1)/2` exceeds `n`, so `i - n` is a genuine numerator. -/
theorem le_half (n : Nat) (hn : 2 ≤ n) : n ≤ n * (n + 1) / 2 := by
  rw [Nat.le_div_iff_mul_le (by decide)]
  have h1 : n * (n + 1) = n * n + n := by rw [Nat.mul_add, Nat.mul_one]
  have h2 : n * 2 ≤ n * n := Nat.mul_le_mul_left n hn
  omega

/-- Every stage numerator is at most `r`: this is `0 ≤ c ≤ 1` for `c = num/r`, `r > 0`. -/
theorem stageNum_le_R (n i : Nat) (hn : 2 ≤ n) (hi : i < n * n) : stageNum n i ≤ R n := by
  unfold stageNum
  by_cases h : earlyBranch n i
  · rw [if_pos h]
    simp only [earlyBranch, decide_eq_true_eq] at h
    have hb : i < n * (n + 1) / 2 := h
    have := half_le_R_succ n hn
    omega
  · rw [if_neg h]
    have hi' : i ≤ n * n := by omega
    have h2 := Nat.sub_le_sub_right hi' n
    rw [R_eq n (by omega)]
    exact h2

/-- The interpolation weights of ssp.c:120 have numerators summing to the denominator
`2n-1`: `n + (n-1) = 2n-1`, so they form a convex combination (`work[0]` and `work[1]`). -/
theorem weights_sum (n : Nat) (hn : 1 ≤ n) : n + (n - 1) = 2 * n - 1 := by
  omega

/-- Numerical witness for the smallest admissible input, `s = 4` stages (`n = 2`, `r = 2`):
the selected abscissa numerators are `0, 1/2, 1, 1/2`, all in `[0,1]`. -/
theorem witness_s4 : R 2 = 2 ∧ stageNum 2 0 = 0 ∧ stageNum 2 1 = 1 ∧
    stageNum 2 2 = 2 ∧ stageNum 2 3 = 1 := by decide

/-- **Main claim.**  For every admissible stage count `s = n*n` (`n ≥ 2`, so `s ≥ 4`):

* the loop denominator `r = s - n` of ssp.c:95 is positive,
* the branch test of ssp.c:101 (etc.) keeps the stage numerator in `[0, r]`, i.e. the abscissa
  `c = num/r` satisfies `0 ≤ c ≤ 1` and the stage time stays inside `[t0, t0+dt]`,
* the two weights of the final combination at ssp.c:120 have numerators summing to `2n-1`. -/
theorem proposal :
    (∀ n, 2 ≤ n → 0 < R n) ∧
    (∀ n, 1 ≤ n → n + (n - 1) = 2 * n - 1) ∧
    (∀ n i, 2 ≤ n → i < n * n → stageNum n i ≤ R n) :=
  ⟨R_pos, weights_sum, stageNum_le_R⟩

end Swarm
