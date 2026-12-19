import Mathlib

namespace TreeProof

open Matrix

variable {V : Type*} [Fintype V] [DecidableEq V]
variable (G : SimpleGraph V) [DecidableRel G.Adj]

def hit (v : V) (t : V → ℤ) : ℤ := ∑ i ∈ G.neighborFinset v, t i

def cut (mark : V → V) (Z : V → ℤ) (n : ℕ) (r i : V) : ℤ := gate mark n r i (Z i)

theorem incidence (v : V) (mark : V → V) (hm : ∀ i, G.Adj v i → mark i = i)
    (Z : V → ℤ) (N : ℕ) (hn : ∀ i, Z i ≤ (N : ℤ)) :
    (∀ n r, hit G v (cut mark Z n r) = 0 ∨ hit G v (cut mark Z n r) = 1) ∧
    hit G v Z ≤ ∑ n ∈ Finset.range N, ∑ r : V, hit G v (cut mark Z n r) := by
  sorry

end TreeProof
