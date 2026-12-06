import Std

/-!
# NLEQERR step-selection model (`SNESLineSearchApply_NLEQERR`)

Source: `src/snes/linesearch/impls/nleqerr/linesearchnleqerr.c` (pinned copy `source.txt`,
lines 33-256).  One pass of the inner `while` loop, lines 119-228:

* l. 139 `if (lambda <= minlambda)`: the **regularity test**, which sets `lambda = 1.0`
  (l. 146) and takes the full Newton step `G = X - 1.0*Y` (l. 147);
* l. 191 `if (theta >= 1.0)`: the **monotonicity test**, which shrinks
  `lambda = PetscMin(mudash, 0.5*lambda)` (l. 198) and then
  `lambda = PetscMax(lambda, minlambda)` (l. 199) and loops;
* otherwise (l. 201-226) the iterate is accepted, either as the simplified-Newton
  correction `X - Y - W` (l. 208-209) when `lambdadash == 1.0 && lambda == 1.0 &&
  wnorm <= stol` (l. 205), or plainly as `X - lambda*Y` (l. 224).

Modelled quantities (C `PetscReal`, here `Rat`): `lambda` (l. 39/51), `minlambda`
(l. 54), `theta = wnorm / ynorm` (l. 183), `mudash = (0.5*ynorm*lambda^2)/gnorm`
(l. 188), `lambdadash = PetscMin(1.0, mudash)` (l. 203).
`PetscMin`/`PetscMax` (l. 198, 203) are modelled by the explicit if-then-else
`mn`/`mx`, which is definitionally `min`/`max` on `Rat` (`Rat.min_def`,
`Rat.max_def`).

Not modelled: the vector operations (`VecWAXPY`, `KSPSolve`, `SNESComputeFunction`,
`VecNorm`), the `count >= max_it` failure path (l. 127-135), the `ynorm == 0.0`
precheck (l. 72-83), the initial Lipschitz estimate (l. 97-113), and the
state update order at l. 244-246.
-/

namespace Swarm

/-- `PetscMin a b` (l. 198, 203): explicit if-then-else, definitionally `min`. -/
def mn (a b : Rat) : Rat := if a ≤ b then a else b

/-- `PetscMax a b` (l. 199): explicit if-then-else, definitionally `max`. -/
def mx (a b : Rat) : Rat := if a ≤ b then b else a

theorem mn_eq_min (a b : Rat) : mn a b = min a b := rfl

theorem mx_eq_max (a b : Rat) : mx a b = max a b := rfl

/-- Totality of the order, as a usable implication (core `Rat.le_total`). -/
theorem le_of_not_le' {a b : Rat} (h : ¬ a ≤ b) : b ≤ a := by
  rcases Rat.le_total (a := a) (b := b) with h1 | h1
  · exact absurd h1 h
  · exact h1

theorem mn_le_left (a b : Rat) : mn a b ≤ a := by
  unfold mn
  split
  · exact Rat.le_refl
  · rename_i h
    exact le_of_not_le' h

theorem mn_le_right (a b : Rat) : mn a b ≤ b := by
  unfold mn
  split
  · rename_i h
    exact h
  · exact Rat.le_refl

theorem le_mx_left (a b : Rat) : a ≤ mx a b := by
  unfold mx
  split
  · rename_i h
    exact h
  · exact Rat.le_refl

theorem le_mx_right (a b : Rat) : b ≤ mx a b := by
  unfold mx
  split
  · exact Rat.le_refl
  · rename_i h
    exact le_of_not_le' h

theorem mx_le {a b c : Rat} (h1 : a ≤ c) (h2 : b ≤ c) : mx a b ≤ c := by
  unfold mx
  split
  · exact h2
  · exact h1

/-- Result of one pass of the inner loop (l. 119-228). -/
inductive Outcome where
  /-- l. 139-160: `lambda <= minlambda`, take the full Newton step. -/
  | fullNewton
  /-- l. 191-200: `theta >= 1`, shrink `lambda` and loop again. -/
  | retry (lam : Rat)
  /-- l. 201-226: accept the trial iterate. -/
  | accept (lam : Rat)
  deriving DecidableEq, Repr

/-- One pass of the NLEQERR inner loop.  The regularity test (l. 139) runs **first**,
then the monotonicity test (l. 191) decides between shrinking (l. 198-199) and
accepting (l. 224); shrinking re-enters the loop at the regularity test, which is
not modelled here (single pass). -/
def pass (lam mlam theta mudash : Rat) : Outcome :=
  if lam ≤ mlam then Outcome.fullNewton
  else if 1 ≤ theta then Outcome.retry (mx (mn mudash (lam / 2)) mlam)
  else Outcome.accept lam

/-- The full Newton step (l. 146-147, `lambda = 1`) is taken exactly when
`lambda <= minlambda` (l. 139). -/
theorem pass_fullNewton_iff (lam mlam theta mudash : Rat) :
    pass lam mlam theta mudash = Outcome.fullNewton ↔ lam ≤ mlam := by
  unfold pass
  by_cases h : lam ≤ mlam
  · rw [if_pos h]
    exact ⟨fun _ => h, fun _ => rfl⟩
  · rw [if_neg h]
    by_cases h2 : 1 ≤ theta
    · rw [if_pos h2]
      exact ⟨fun hh => Outcome.noConfusion hh, fun hh => absurd hh h⟩
    · rw [if_neg h2]
      exact ⟨fun hh => Outcome.noConfusion hh, fun hh => absurd hh h⟩

/-- Equality boundary of the regularity test: at `lambda = minlambda` the full
Newton step is taken unconditionally (l. 139 uses `<=`). -/
theorem pass_boundary (mlam theta mudash : Rat) :
    pass mlam mlam theta mudash = Outcome.fullNewton :=
  (pass_fullNewton_iff _ _ _ _).2 Rat.le_refl

/-- On the shrinking branch (equality boundary `theta = 1` included) the new
`lambda` is `max (min mudash (0.5*lambda)) minlambda` (l. 198-199): it never drops
below `minlambda` and never exceeds `max (lambda/2) minlambda`. -/
theorem pass_retry_bounds (lam mlam mudash r : Rat)
    (h : pass lam mlam 1 mudash = Outcome.retry r) :
    mlam ≤ r ∧ r ≤ mx (lam / 2) mlam := by
  unfold pass at h
  by_cases h1 : lam ≤ mlam
  · rw [if_pos h1] at h
    exact absurd h (Outcome.noConfusion)
  · rw [if_neg h1] at h
    rw [if_pos (Rat.le_refl (a := (1 : Rat)))] at h
    injection h with hr
    subst hr
    exact ⟨le_mx_right _ _,
      mx_le (Rat.le_trans (mn_le_right _ _) (le_mx_left _ _)) (le_mx_right _ _)⟩

/-- The acceptance test of l. 205: `lambdadash = PetscMin(1.0, mudash)` (l. 203)
equals `1` exactly when `1 <= mudash`, so the "full step plus simplified Newton
correction" branch of l. 205-210 is entered only with `1 <= mudash` (together with
`lambda = 1` and `wnorm <= stol`). -/
theorem lambdadash_eq_one_iff (mudash : Rat) : mn 1 mudash = 1 ↔ 1 ≤ mudash := by
  unfold mn
  by_cases h : (1 : Rat) ≤ mudash
  · rw [if_pos h]
    exact ⟨fun _ => h, fun _ => rfl⟩
  · rw [if_neg h]
    refine ⟨fun hh => ?_, fun hh => absurd hh h⟩
    rw [hh]
    exact Rat.le_refl

theorem mn_le_of_both {a b c : Rat} (h1 : a ≤ c) (h2 : b ≤ c) : mn a b ≤ c := by
  unfold mn
  split
  · exact h1
  · exact h2

/-- Fallback of the `PetscMax` on l. 199: at the equality boundary of the
monotonicity test (`theta = 1`, so l. 191 `theta >= 1.0` fires) the shrink candidate
`min mudash (0.5*lambda)` (l. 198) is clamped up to `minlambda`.  Numerically: with
`lambda = 2`, `minlambda = 1/4`, `mudash = 1/10` the candidate is
`min (1/10) 1`, which is below `minlambda`, so the returned step length is exactly
`minlambda = 1/4` rather than `0.1`. -/
theorem pass_retry_clamped (lam mlam mudash : Rat)
    (h1 : ¬ lam ≤ mlam) (h2 : mudash ≤ mlam) (h3 : lam / 2 ≤ mlam) :
    pass lam mlam 1 mudash = Outcome.retry mlam := by
  unfold pass
  rw [if_neg h1, if_pos (Rat.le_refl (a := (1 : Rat)))]
  congr 1
  unfold mx
  rw [if_pos (mn_le_of_both h2 h3)]

/-- Collected checked facts about the model. -/
theorem proposal (lam mlam theta mudash : Rat) :
    (pass lam mlam theta mudash = Outcome.fullNewton ↔ lam ≤ mlam) ∧
      pass mlam mlam theta mudash = Outcome.fullNewton ∧
      (∀ r, pass lam mlam 1 mudash = Outcome.retry r →
        mlam ≤ r ∧ r ≤ mx (lam / 2) mlam) :=
  ⟨pass_fullNewton_iff _ _ _ _, pass_boundary _ _ _,
   fun _ hr => pass_retry_bounds _ _ _ _ hr⟩

end Swarm
