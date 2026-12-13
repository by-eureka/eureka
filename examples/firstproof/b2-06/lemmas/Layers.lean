import Mathlib

namespace TreeProof

open Matrix

variable {V : Type*} [Fintype V] [DecidableEq V]

def gate (mark : V → V) (n : ℕ) (r i : V) (x : ℤ) : ℤ :=
  if mark i = r ∧ (n : ℤ) < x then 1 else 0

theorem layers (mark : V → V) (i j : V) (x y : ℤ) (N : ℕ)
    (hx : x ≤ (N : ℤ)) (hy : y ≤ (N : ℤ))
    (h : mark i = mark j ∨ x = 0 ∨ y = 0) :
    (∑ n ∈ Finset.range N, ∑ r : V,
        |gate mark n r i x - gate mark n r j y|) ≤ |x - y| := by
  sorry

end TreeProof
