import Mathlib

namespace TensorProof

abbrev Slot := Fin 3 × Fin 3 × Fin 3

noncomputable def frame (b : Bool) : Matrix (Fin 3) (Fin 4) ℝ :=
  Matrix.of ![![1, 0, 0, 0], ![0, 1, 0, 0], if b then ![0, 0, 1, 0] else ![0, 0, 0, 1]]

def slots : Bool → Bool → Bool → Fin 4 → Slot
  | false, false, true => ![(2, 1, 2), (0, 2, 2), (1, 2, 0), (1, 0, 2)]
  | false, true, false => ![(1, 2, 2), (2, 2, 0), (0, 1, 2), (0, 2, 1)]
  | false, true, true => ![(2, 1, 2), (2, 2, 0), (2, 0, 1), (0, 2, 1)]
  | true, false, false => ![(2, 2, 1), (2, 0, 2), (0, 1, 2), (2, 1, 0)]
  | true, false, true => ![(2, 2, 1), (0, 2, 2), (1, 2, 0), (1, 0, 2)]
  | true, true, false => ![(1, 2, 2), (2, 0, 2), (0, 1, 2), (0, 2, 1)]
  | _, _, _ => fun _ ↦ (0, 0, 0)

theorem dual (x y z : Bool) (h : ¬ (x = y ∧ y = z)) (j : Fin 4) (r : Fin 4 → ℝ) :
    let s := slots x y z j
    (Matrix.of ![r, frame x s.1, frame y s.2.1, frame z s.2.2]).det = r j := by
  sorry

end TensorProof
