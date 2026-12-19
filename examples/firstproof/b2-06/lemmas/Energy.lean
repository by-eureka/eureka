import Mathlib

namespace TreeProof

open Matrix

variable {V : Type*} [Fintype V] [DecidableEq V]
variable (G : SimpleGraph V) [DecidableRel G.Adj] (w : V → ℤ)

def gram : Matrix V V ℤ :=
  Matrix.of fun i j => if i = j then w i else if G.Adj i j then -1 else 0

theorem energy (x y : V → ℤ) :
    2 * (gram G w).toBilin' x y =
      (∑ i : V, ∑ j : V, if G.Adj i j then (x i - x j) * (y i - y j) else 0) +
        2 * ∑ i : V, (w i - (G.degree i : ℤ)) * (x i * y i) := by
  sorry

end TreeProof
