import Mathlib

namespace TreeProof

open Matrix

variable {V : Type*} [Fintype V] [DecidableEq V]
variable (G : SimpleGraph V) [DecidableRel G.Adj] (w : V → ℤ)

theorem boundary (v : V) (t : V → ℤ) :
    (gram G w).toBilin' t (Pi.single v 1) = w v * t v - hit G v t := by
  sorry

theorem symmetric (x y : V → ℤ) :
    (gram G w).toBilin' x y = (gram G w).toBilin' y x := by
  sorry

end TreeProof
