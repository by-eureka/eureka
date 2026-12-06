/-
Source: examples/math-swarm/notes.md line 16:
"For any endomap, applying the identity function before it has no effect."

Interpretation: for an arbitrary type `α` and an endomap `f : α → α`,
precomposing `f` with the identity map of `α` yields `f` again
(`f ∘ id = f`). No order, topology, or arithmetic structure is assumed.
-/

namespace Swarm

/-- Precomposition with the identity function preserves an endomap. -/
theorem proposal {α : Type u} (f : α → α) : f ∘ id = f := by
  funext x
  rfl

end Swarm
