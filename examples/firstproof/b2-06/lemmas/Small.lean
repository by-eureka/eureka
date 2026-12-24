import Mathlib

namespace TreeProof

open Matrix

variable {V : Type*} [Fintype V] [DecidableEq V]

theorem small (B : LinearMap.BilinForm ℤ (V → ℤ))
    (hs : ∀ x y, B x y = B y x) (hp : ∀ x, x ≠ 0 → 0 < B x x)
    (u : V) (hu : B (Pi.single u 1) (Pi.single u 1) ≤ 1)
    (a b : V → ℤ) (ha : a ≠ 0) (hb : b ≠ 0)
    (he : a + b = Pi.single u 1) : B a b < 0 := by
  sorry

end TreeProof
