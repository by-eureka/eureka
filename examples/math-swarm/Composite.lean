namespace Retracts

theorem composite {α : Type} (f g : α → α) (hf : ∀ x, f (f x) = f x)
    (hg : ∀ x, g (g x) = g x) (comm : ∀ x, g (f x) = f (g x)) (x : α) :
    f (g (f (g x))) = f (g x) := by
  sorry

end Retracts
