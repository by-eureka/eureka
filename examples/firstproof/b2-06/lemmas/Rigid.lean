import Mathlib

namespace TreeProof

open Matrix

variable {V : Type*} [Fintype V] [DecidableEq V]
variable (G : SimpleGraph V) [DecidableRel G.Adj] (w : V → ℤ)

theorem rigid (v : V) (hw : ∀ i, i ≠ v → (G.degree i : ℤ) ≤ w i)
    (a b : V → ℤ) (he : a + b = Pi.single v 1) (ha : a v = 0)
    (hab : 0 ≤ (gram G w).toBilin' a b) :
    (∀ i, a i ≠ 0 → w i = (G.degree i : ℤ)) ∧
      ∀ i, a i ≠ 0 → ∀ j, G.Adj i j → j ≠ v → a j ≠ 0 := by
  sorry

end TreeProof
