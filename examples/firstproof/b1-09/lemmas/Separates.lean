import Mathlib

namespace TensorProof

theorem separates (I : Type) [Nontrivial I] :
    ∃ L : I → I → I → I → ℝ, (∀ a b c d, L a b c d ≠ 0 ↔ ¬ (a = b ∧ b = c ∧ c = d)) ∧
      ¬ (∀ k : Fin 3, Cross (orient k L)) := by
  sorry

end TensorProof
