namespace Retracts

theorem leftFixed {α : Type} (f g : α → α) (hf : ∀ y, f (f y) = f y)
    (x : α) (h : f (g x) = x) : f x = x := by
  have h' : f (f (g x)) = f x := congrArg f h
  rw [hf (g x)] at h'
  rw [h] at h'
  exact h'.symm

end Retracts
