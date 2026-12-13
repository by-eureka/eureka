import Mathlib

namespace TensorProof

variable {I : Type}

def coordAt (k : Fin 3) (t : Trial I) (p : Pick) (i j : Fin 5) : Coord I :=
  (turn k (mover t i) (others t j).1 (others t j).2.1 (others t j).2.2,
    turn k (row i) (chooseRows p j).1 (chooseRows p j).2.1 (chooseRows p j).2.2)

noncomputable def minor (k : Fin 3) (t : Trial I) (p : Pick) : MvPolynomial (Coord I) ℝ :=
  (Matrix.of fun i j ↦ signed k (MvPolynomial.X (coordAt k t p i j) :
    MvPolynomial (Coord I) ℝ)).det

theorem minor_degree (k : Fin 3) (t : Trial I) (p : Pick) :
    (minor k t p).totalDegree ≤ 5 := by
  sorry

theorem minor_eval (k : Fin 3) (t : Trial I) (p : Pick) (A : I → Matrix (Fin 3) (Fin 4) ℝ)
    (L : I → I → I → I → ℝ) :
    MvPolynomial.eval (samples A L) (minor k t p) =
      (Matrix.of fun i j ↦
        orient k L (mover t i) (others t j).1 (others t j).2.1 (others t j).2.2 *
          block t p A i j).det := by
  sorry

end TensorProof
