import Mathlib

namespace TreeProof

open Matrix

variable {V : Type*} [Fintype V] [DecidableEq V]

theorem potential (M : Matrix V V ℤ) (v : V)
    (hp : ∀ x : V → ℤ, x ≠ 0 → 0 < M.toBilin' x x) :
    ∃ (z : V → ℤ) (D : ℤ), 0 < D ∧ 0 < z v ∧ ∀ t, M.toBilin' t z = D * t v := by
  sorry

end TreeProof
