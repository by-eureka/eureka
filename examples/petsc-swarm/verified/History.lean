namespace History

/-- TSHistoryGetTimeStep on a nonempty sorted history, indexed in forward order.
Use integer-valued times and exact arithmetic. The count is last + 1. -/
def forward (t : Nat → Int) (last step : Nat) : Int :=
  t (min (step + 1) last) - t (min step last)

/-- In reverse traversal the C routine clamps both signed indices at zero. -/
def backward (t : Nat → Int) (last step : Nat) : Int :=
  t (last - step) - t (last - step - 1)

/-- The last sample index of a nonempty history (`n - 1` in tshistory.c:71-72). -/
theorem forward_saturates (t : Nat → Int) (last k : Nat) (h : last ≤ k) :
    forward t last k = 0 := by
  simp [forward, Nat.min_eq_right (show last ≤ k + 1 by omega), Nat.min_eq_right h]

/-- Reverse direction: index `n - k - 1` is clamped to `0` once `k ≥ last`,
so the corresponding time step is `t 0 - t 0 = 0`. -/
theorem backward_saturates (t : Nat → Int) (last k : Nat) (h : last ≤ k) :
    backward t last k = 0 := by
  simp [backward, Nat.sub_eq_zero_of_le h]

/-- The guard `last ≤ k` is tight in both directions: at `k = last - 1` a
strictly increasing history gives a nonzero time step. -/
theorem guard_tight :
    forward (fun i => (i : Int)) 2 1 = 1 ∧ backward (fun i => (i : Int)) 1 0 = 1 := by
  decide

/-- When the history controller asks for step + 1 at or beyond the final entry,
both directions return zero. The C guard also requires step + 1 ≤ last + 1. -/
theorem terminal (t : Nat → Int) (last step : Nat)
    (h : last ≤ step + 1) (inRange : step + 1 ≤ last + 1) :
    forward t last (step + 1) = 0 ∧ backward t last (step + 1) = 0 := by
  have h1 : min (step + 1 + 1) last = last := Nat.min_eq_right (by omega)
  have h2 : min (step + 1) last = last := Nat.min_eq_right (by omega)
  have h3 : last - (step + 1) = 0 := by omega
  constructor
  · simp [forward, h1, h2]
  · simp [backward, h3]

/-- Sample history `0, 5, 20` for the numerical witness. -/
def sample : Nat → Int
  | 0 => 0
  | 1 => 5
  | _ => 20

/-- Numerical witness (tshistory.c:71-72): the terminal forward interval and
the terminal backward interval of the sample history both vanish. -/
theorem sample_witness :
    forward sample 2 1 = 15 ∧ forward sample 2 2 = 0 ∧
    backward sample 2 1 = 5 ∧ backward sample 2 2 = 0 := by
  decide

end History
