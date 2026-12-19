import Mathlib

namespace TensorProof

abbrev Var (I : Type) := I × Fin 3 × Fin 4

noncomputable def matrices {I : Type} (v : Var I → ℝ) (a : I) : Matrix (Fin 3) (Fin 4) ℝ :=
  Matrix.of fun i j ↦ v (a, i, j)

theorem generic (I : Type) [Fintype I] :
    ∃ p : {t : Trial I // t.valid} → Pick,
    ∃ q : MvPolynomial (Var I) ℝ, q ≠ 0 ∧ ∀ v : Var I → ℝ,
      MvPolynomial.eval v q ≠ 0 → ∀ t : {t : Trial I // t.valid},
        coeff t.val (p t) (matrices v) ≠ 0 := by
  sorry

end TensorProof
