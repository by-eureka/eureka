import Mathlib

namespace TreeProof

open Matrix

variable {V : Type*} [Fintype V] [DecidableEq V]
variable (G : SimpleGraph V) [DecidableRel G.Adj] (w : V → ℤ)

theorem minimal (ht : G.IsTree) (v : V)
    (hw : ∀ i, i ≠ v → (G.degree i : ℤ) ≤ w i)
    (a b z : V → ℤ) (D : ℤ) (hz : 0 < z v) (he : a + b = Pi.single v 1)
    (hp : ∀ t, (gram G w).toBilin' t z = D * t v) :
    let s := z v
    let u : V → ℤ := Pi.single v 1
    let Y := s • (a - b) - (a v - b v) • z
    let Z := z - s • u
    (gram G w).toBilin' Z Z ≤ (gram G w).toBilin' Y Y := by
  sorry

end TreeProof
