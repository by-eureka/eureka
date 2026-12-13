import Mathlib

namespace TensorProof

def turn {I : Type} (k : Fin 3) (a b c d : I) : I × I × I × I :=
  if k = 0 then (a, b, c, d) else if k = 1 then (b, a, c, d) else (b, c, a, d)

def orient {I R : Type} (k : Fin 3) (L : I → I → I → I → R) (a b c d : I) : R :=
  if k = 0 then L a b c d else if k = 1 then L b a c d else L b c a d

def signed {R : Type} [Neg R] (k : Fin 3) (x : R) : R := if k = 1 then -x else x

abbrev Coord (I : Type) := (I × I × I × I) × (Fin 3 × Fin 3 × Fin 3 × Fin 3)

noncomputable def samples {I : Type} (A : I → Matrix (Fin 3) (Fin 4) ℝ)
    (L : I → I → I → I → ℝ) (p : Coord I) : ℝ :=
  L p.1.1 p.1.2.1 p.1.2.2.1 p.1.2.2.2 *
    (Matrix.of ![A p.1.1 p.2.1, A p.1.2.1 p.2.2.1,
      A p.1.2.2.1 p.2.2.2.1, A p.1.2.2.2 p.2.2.2.2]).det

theorem axis {I : Type} (k : Fin 3) (A : I → Matrix (Fin 3) (Fin 4) ℝ)
    (L : I → I → I → I → ℝ) (a b c d : I) (i j l m : Fin 3) :
    signed k (samples A L (turn k a b c d, turn k i j l m)) =
      orient k L a b c d * (Matrix.of ![A a i, A b j, A c l, A d m]).det := by
  sorry

end TensorProof
