import Mathlib

namespace TreeProof

open Matrix

variable {V : Type*} [Fintype V] [DecidableEq V]
variable (G : SimpleGraph V) [DecidableRel G.Adj] (w : V → ℤ)

theorem vertex (ht : G.IsTree) (hp : ∀ a, a ≠ 0 → 0 < (gram G w).toBilin' a a)
    (hsmall : ∃! v, w v < (G.degree v : ℤ)) :
    ∃ u : V, ∀ a b : V → ℤ, a ≠ 0 → b ≠ 0 →
      a + b = Pi.single u 1 → (gram G w).toBilin' a b < 0 := by
  sorry

end TreeProof
