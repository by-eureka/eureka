namespace MatchStep

/-- The three assignments in TSAdaptChoose, with the default match factors.
Inputs count time ticks. The result counts half-ticks to represent gap / 2 exactly.
The caller accepted the step, t < tmax, and the cache did not replace the proposal. -/
def nextTwice (proposal gap : Nat) : Nat :=
  let initial := if proposal > gap then 2 * gap else 2 * proposal
  let split := if proposal < gap ∧ 2 * proposal > gap then gap else initial
  if proposal < gap ∧ 101 * proposal > 100 * gap then 2 * gap else split

/-- With unit method coefficient and safety, an unclipped CFL proposal equals its limit.
The default matchstep adjustment can then increase the returned step above that limit. -/
theorem aboveCfl (limit gap : Nat) (h₁ : limit < gap) (h₂ : 100 * gap < 101 * limit) :
    nextTwice limit gap = 2 * gap ∧ 2 * limit < nextTwice limit gap := by
  -- `limit > gap` (source line 1019) fails, and `101 * limit > 100 * gap`
  -- (source line 1021, `a = 1 + matchstepfac[0] = 101/100`) holds, so the
  -- final assignment overwrites both the initial proposal (line 1019) and the
  -- half-step assignment (line 1020).
  simp only [nextTwice]
  rw [ite_eq_left ⟨h₁, h₂⟩]
  omega

/-- A concrete case in which the later assignment overrides the half-step assignment. -/
theorem bothGuards : 2 * 200 > 201 ∧ nextTwice 200 201 = 402 := by
  -- proposal = 200, gap = 201: `2 * proposal > gap` (line 1020) and
  -- `101 * proposal > 100 * gap` (line 1021) both fire; the later assignment wins.
  decide

end MatchStep
