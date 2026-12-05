namespace History

/-- TSHistoryGetTimeStep on a nonempty sorted history, indexed in forward order.
Use integer-valued times and exact arithmetic. The count is last + 1. -/
def forward (t : Nat → Int) (last step : Nat) : Int :=
  t (min (step + 1) last) - t (min step last)

/-- In reverse traversal the C routine clamps both signed indices at zero. -/
def backward (t : Nat → Int) (last step : Nat) : Int :=
  t (last - step) - t (last - step - 1)

/-- When the history controller asks for step + 1 at or beyond the final entry,
both directions return zero. The C guard also requires step + 1 ≤ last + 1. -/
theorem terminal (t : Nat → Int) (last step : Nat)
    (h : last ≤ step + 1) (inRange : step + 1 ≤ last + 1) :
    forward t last (step + 1) = 0 ∧ backward t last (step + 1) = 0 := by
  sorry

end History
