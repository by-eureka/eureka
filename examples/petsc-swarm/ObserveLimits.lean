namespace StepLimits

/-- A failing update on a valid interval can leave the getter observing a reversed interval. -/
theorem getterWitness :
    let result := update (1, 4) (some 5) none
    result.1 = false ∧ result.2 = (5, 4) ∧ result.2.2 < result.2.1 := by
  sorry

end StepLimits
