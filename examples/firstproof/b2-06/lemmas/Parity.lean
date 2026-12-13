import Mathlib

namespace TreeProof

open Matrix

variable {V : Type*} [Fintype V] [DecidableEq V]

theorem parity (B : LinearMap.BilinForm ℤ (V → ℤ)) (v : V)
    (a b z t : V → ℤ) (hz : 0 < z v) (he : a + b = Pi.single v 1)
    (ht : B t z = 0) (hc : B t (Pi.single v 1) = 0 ∨ B t (Pi.single v 1) = -1) :
    B t (z - z v • (Pi.single v (1 : ℤ))) ≤
        |B t (z v • (a - b) - (a v - b v) • z)| := by
  sorry

end TreeProof
