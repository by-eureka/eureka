import Mathlib

namespace TensorProof

theorem basis (I : Type) [Fintype I] [Nontrivial I] :
    ∃ P : Finset (MvPolynomial (Coord I) ℝ), (∀ p ∈ P, p.IsHomogeneous 5) ∧
      ∃ q : MvPolynomial (Var I) ℝ, q ≠ 0 ∧ (∃ v : Var I → ℝ, MvPolynomial.eval v q ≠ 0) ∧
        ∀ v : Var I → ℝ, MvPolynomial.eval v q ≠ 0 →
        ∀ L : I → I → I → I → ℝ, (∀ a b c d, L a b c d ≠ 0 ↔ ¬ (a = b ∧ b = c ∧ c = d)) →
          ((∀ p ∈ P, MvPolynomial.eval (samples (matrices v) L) p = 0) ↔
            ∀ k : Fin 3, Cross (orient k L)) := by
  sorry

end TensorProof
