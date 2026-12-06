namespace Retracts

theorem leftFixed {α : Type} (f g : α → α) (hf : ∀ y, f (f y) = f y)
    (x : α) (h : f (g x) = x) : f x = x := by
  sorry

end Retracts
