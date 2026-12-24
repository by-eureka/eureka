import Mathlib

namespace TensorProof

theorem single (I : Type) [Fintype I] [Nontrivial I] :
    ∃ f : MvPolynomial (Coord I) ℝ, f.totalDegree = 10 ∧
      ∃ q : MvPolynomial (Var I) ℝ, q ≠ 0 ∧ (∃ v : Var I → ℝ, MvPolynomial.eval v q ≠ 0) ∧
        ∀ v : Var I → ℝ, MvPolynomial.eval v q ≠ 0 →
        ∀ L : I → I → I → I → ℝ, (∀ a b c d, L a b c d ≠ 0 ↔ ¬ (a = b ∧ b = c ∧ c = d)) →
          (MvPolynomial.eval (samples (matrices v) L) f = 0 ↔
            ∃ u₁ u₂ u₃ u₄ : I → ℝ, (∀ i, u₁ i ≠ 0) ∧ (∀ i, u₂ i ≠ 0) ∧
              (∀ i, u₃ i ≠ 0) ∧ (∀ i, u₄ i ≠ 0) ∧ ∀ a b c d, ¬ (a = b ∧ b = c ∧ c = d) →
                L a b c d = u₁ a * u₂ b * u₃ c * u₄ d) := by
  sorry

end TensorProof
