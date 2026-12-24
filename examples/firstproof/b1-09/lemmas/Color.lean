import Mathlib

namespace TensorProof

theorem color {I : Type} (a b x y z : I) (hab : a ≠ b) (hs : ¬ (x = y ∧ y = z)) :
    ∃ f : I → Bool, f a = true ∧ f b = false ∧ ¬ (f x = f y ∧ f y = f z) := by
  sorry

end TensorProof
