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
  sorry

end StepLimits
