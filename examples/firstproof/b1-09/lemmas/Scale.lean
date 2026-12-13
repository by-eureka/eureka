import Mathlib

namespace TensorProof

theorem scale (M : Matrix (Fin 5) (Fin 5) ℝ) (r s q t : ℝ) (hr : r ≠ 0) (hs : s ≠ 0)
    (hM : M.det = 0)
    (hc : (Matrix.of fun i j ↦
      if j = (4 : Fin 5) then (if i.val < 3 then M i j else 0) else M i j).det ≠ 0) :
    (Matrix.of fun i j ↦
      (if j = (4 : Fin 5) then (if i.val < 3 then q else t)
        else (if i.val < 3 then r else s)) * M i j).det = 0 ↔ r * t = s * q := by
  sorry

end TensorProof
