import Mathlib

namespace TensorProof

theorem vanishes {I : Type} (k : Fin 3) (t : Trial I) (ht : t.valid) (p : Pick)
    (A : I → Matrix (Fin 3) (Fin 4) ℝ) (hc : coeff t p A ≠ 0) (L : I → I → I → I → ℝ)
    (hL : ∀ a b c d, L a b c d ≠ 0 ↔ ¬ (a = b ∧ b = c ∧ c = d)) :
    MvPolynomial.eval (samples A L) (minor k t p) = 0 ↔
      orient k L t.a t.x t.y t.z * orient k L t.b t.a t.b t.b =
      orient k L t.b t.x t.y t.z * orient k L t.a t.a t.b t.b := by
  sorry

end TensorProof
