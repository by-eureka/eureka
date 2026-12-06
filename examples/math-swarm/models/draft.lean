/-
Source: examples/math-swarm/notes.md, lines 9-10

  "If f(g(x)) = x and f is idempotent, then f(x) = x. This implication needs
   neither idempotence of g nor commutativity. Apply f to the equality."

The implication is formalized below for arbitrary endomaps of an arbitrary type.

Note on hypotheses: the hypotheses of the informal statement are exactly

  * `h : f (g x) = x`   (the point `x` is fixed by the composite `f ∘ g`), and
  * `hf : ∀ y, f (f y) = f y`   (idempotence of `f`).

No hypothesis whatsoever is imposed on `g` (in particular not idempotence of `g`,
nor commutativity of `f` and `g`); the proof needs none, matching line 10.
Idempotence of `f` on the other hand *is* needed; see the witness at the end.
-/

namespace Swarm

/-- If `x` is a fixed point of the composite `f ∘ g` and `f` is idempotent,
then `x` is a fixed point of `f`. Apply `f` to `f (g x) = x`, and use
idempotence of `f` at `g x`. -/
theorem proposal {α : Type} (f g : α → α) (hf : ∀ y, f (f y) = f y)
    (x : α) (h : f (g x) = x) : f x = x := by
  simpa [h] using hf (g x)

/-- Idempotence of `f` cannot be dropped: on `Bool` with `f = not` and
`g` sending `true` to `false`, the point `true` is fixed by `f ∘ g` but not
by `f`. -/
example : ¬ ∀ (f g : Bool → Bool) (x : Bool), f (g x) = x → f x = x := by
  intro h
  have h2 := h (fun b => !b) (fun _ => false) true (by decide)
  exact absurd h2 (by decide)

end Swarm
