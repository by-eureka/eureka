import Mathlib

namespace TreeProof

open Matrix

variable {V : Type*} [Fintype V] [DecidableEq V]
variable (G : SimpleGraph V) [DecidableRel G.Adj] (w : V → ℤ)

def mass (x y : V → ℤ) : ℤ :=
  (∑ i : V, ∑ j : V, if G.Adj i j then |x i - x j| * |y i - y j| else 0) +
    2 * ∑ i : V, max (w i - (G.degree i : ℤ)) 0 * (|x i| * |y i|)

theorem sandwich (v : V) (hw : ∀ i, i ≠ v → (G.degree i : ℤ) ≤ w i)
    (x y : V → ℤ) (hx : x v = 0) (hy : y v = 0) :
    2 * |(gram G w).toBilin' x y| ≤ mass G w x y ∧
      mass G w x y ≤ (gram G w).toBilin' x x + (gram G w).toBilin' y y := by
  sorry

end TreeProof
