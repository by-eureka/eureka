import Mathlib

namespace TensorProof

theorem combine {σ J : Type} [Fintype J] (p : J → MvPolynomial σ ℝ)
    (witness : ∀ j, ∃ a : σ → ℝ, MvPolynomial.eval a (p j) ≠ 0) :
    ∃ q : MvPolynomial σ ℝ, q ≠ 0 ∧
      ∀ a : σ → ℝ, MvPolynomial.eval a q ≠ 0 →
        ∀ j, MvPolynomial.eval a (p j) ≠ 0 := by
  sorry

end TensorProof
