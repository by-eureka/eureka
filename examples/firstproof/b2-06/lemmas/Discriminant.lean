import Mathlib

namespace TreeProof

open Matrix

variable {V : Type*} [Fintype V] [DecidableEq V]

theorem discriminant (B : LinearMap.BilinForm ℤ (V → ℤ)) (v : V)
    (a b z : V → ℤ) (D : ℤ) (hD : 0 < D) (hz : 0 < z v)
    (hs : ∀ x y, B x y = B y x) (he : a + b = Pi.single v 1)
    (hp : ∀ t, B t z = D * t v) (hab : 0 ≤ B a b)
    (hmin : let s := z v
            let u : V → ℤ := Pi.single v 1
            let Y := s • (a - b) - (a v - b v) • z
            let Z := z - s • u
            B Z Z ≤ B Y Y) :
    a v = 0 ∨ b v = 0 := by
  sorry

end TreeProof
