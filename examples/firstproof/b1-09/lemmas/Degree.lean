import Mathlib

namespace TensorProof

theorem degree {ι : Type} (M : Matrix (Fin 5) (Fin 5) (MvPolynomial ι ℝ))
    (h : ∀ i j, (M i j).totalDegree ≤ 1) : M.det.totalDegree ≤ 5 := by
  sorry

end TensorProof
