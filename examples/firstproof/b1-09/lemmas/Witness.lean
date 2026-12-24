import Mathlib

namespace TensorProof

theorem witness {I : Type} (t : Trial I) (ht : t.valid) :
    ∃ p : Pick, ∃ A : I → Matrix (Fin 3) (Fin 4) ℝ, coeff t p A ≠ 0 := by
  sorry

end TensorProof
