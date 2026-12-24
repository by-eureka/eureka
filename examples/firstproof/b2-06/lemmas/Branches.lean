import Mathlib

namespace TreeProof

open Matrix

variable {V : Type*}

theorem branches (G : SimpleGraph V) (ht : G.IsTree) (v : V) :
    ∃ mark : V → V, (∀ i, G.Adj v i → mark i = i) ∧
      ∀ i j, i ≠ v → j ≠ v → G.Adj i j → mark i = mark j := by
  sorry

end TreeProof
