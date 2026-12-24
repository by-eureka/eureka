import Mathlib

namespace TreeProof

open Matrix

variable {V : Type*} [Fintype V] [DecidableEq V]
variable (G : SimpleGraph V) [DecidableRel G.Adj] (w : V → ℤ)

theorem coarea (v : V) (mark : V → V)
    (hm : ∀ i j, i ≠ v → j ≠ v → G.Adj i j → mark i = mark j)
    (Y Z : V → ℤ) (hZ : Z v = 0) (N : ℕ) (hn : ∀ i, Z i ≤ (N : ℤ)) :
    (∑ n ∈ Finset.range N, ∑ r : V, mass G w Y (cut mark Z n r)) ≤ mass G w Y Z := by
  sorry

end TreeProof
