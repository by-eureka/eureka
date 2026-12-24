import Mathlib

namespace TreeProof

open Matrix

variable {V : Type*} [Fintype V] [DecidableEq V]

theorem leaf (G : SimpleGraph V) [DecidableRel G.Adj] (ht : G.IsTree)
    (v : V) (S : Set V) (hv : v ∉ S) (hne : S.Nonempty)
    (hclosed : ∀ i ∈ S, ∀ j, G.Adj i j → j ≠ v → j ∈ S) :
    ∃ i ∈ S, G.degree i = 1 := by
  sorry

end TreeProof
