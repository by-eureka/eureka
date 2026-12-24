import Mathlib

namespace TensorProof

theorem squares {σ : Type} (P : Finset (MvPolynomial σ ℝ))
    (hP : ∀ p ∈ P, p.IsHomogeneous 5) :
    ∃ f : MvPolynomial σ ℝ, f.IsHomogeneous 10 ∧
      ∀ v : σ → ℝ, MvPolynomial.eval v f = 0 ↔ ∀ p ∈ P, MvPolynomial.eval v p = 0 := by
  sorry

end TensorProof
