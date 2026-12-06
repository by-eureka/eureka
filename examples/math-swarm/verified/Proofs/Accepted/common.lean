import Proofs.Accepted.«left»
namespace Retracts

theorem commonFixed {α : Type} (f g : α → α) (hf : ∀ x, f (f x) = f x)
    (hg : ∀ x, g (g x) = g x) (comm : ∀ x, f (g x) = g (f x)) (x : α) :
    f (g x) = x ↔ f x = x ∧ g x = x := by
  constructor
  · intro h
    refine ⟨leftFixed f g hf x h, ?_⟩
    exact leftFixed g f hg x (by rw [← comm]; exact h)
  · rintro ⟨hfx, hgx⟩
    rw [hgx, hfx]

end Retracts
