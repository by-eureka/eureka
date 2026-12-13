import Mathlib

namespace TensorProof

theorem rank (r u v w : Fin 5 → Fin 4 → ℝ) :
    (Matrix.of fun i j ↦ (Matrix.of ![r i, u j, v j, w j]).det).det = 0 := by
  sorry

end TensorProof
