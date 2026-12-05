namespace StepLimits

/-- A missing argument denotes PETSC_CURRENT. The pair holds the stored minimum and maximum. -/
abbrev Limits := Int × Int

/-- The return flag records success. The second component is what the getter can observe. -/
def update (old : Limits) (lo hi : Option Int) : Bool × Limits :=
  if (lo.any (· < 0)) || (hi.any (· < 0)) then (false, old)
  else
    let next := (lo.getD old.1, hi.getD old.2)
    (decide (next.1 < next.2), next)

/-- Leaving the old maximum in place and raising the minimum past it fails after the write. -/
theorem rejectedMin (old : Limits) (lo : Int) (hn : 0 ≤ lo) (h : old.2 < lo) :
    update old (some lo) none = (false, (lo, old.2)) := by
  unfold update
  have h1 : ¬ (lo < 0) := by omega
  have h2 : ¬ (lo < old.2) := by omega
  simp [h1, h2]

/-- A negative minimum is an early failure: the stored pair is never touched. -/
theorem rejectedNegativeMin (old : Limits) (lo : Int) (h : lo < 0) :
    update old (some lo) none = (false, old) := by
  unfold update
  simp [Option.any, h]

/-- A negative maximum is likewise an early failure: the stored pair is never touched. -/
theorem rejectedNegativeMax (old : Limits) (hi : Int) (h : hi < 0) :
    update old none (some hi) = (false, old) := by
  unfold update
  simp [Option.any, h]

/-- Concrete witness: from `(1,2)`, raising the minimum to `5` fails late and
leaves `(5,2)` behind -- the observable state now has minimum above maximum. -/
theorem witnessLateFailure : update (1, 2) (some 5) none = (false, (5, 2)) := by decide

end StepLimits
