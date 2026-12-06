namespace Retracts

theorem commonFixed {α : Type} (f g : α → α) (hf : ∀ x, f (f x) = f x)
    (hg : ∀ x, g (g x) = g x) (comm : ∀ x, f (g x) = g (f x)) (x : α) :
    f (g x) = x ↔ f x = x ∧ g x = x := by
  sorry

end Retracts
