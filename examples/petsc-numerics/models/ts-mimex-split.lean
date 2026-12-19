/-
  Candidate solution: per-slot stage / order-selection model of
  `TSStep_Mimex_Split` (`src/ts/impls/mimex/mimex.c`, lines 143--210).

  See the final report for the line-by-line source mapping.  All arithmetic is
  over `Rat`, i.e. `PetscScalar` is modelled as an exact rational scalar.
-/

namespace Swarm

/-- One unconstrained scalar slot (`d < fdof - fcdof`, line 180/202) of one
field `f` at one point `p`.

`sol`   -- the old solution value `as[d]` (from `ts->vec_sol`, line 149);
`stage` -- the value read back as `au[d]` from the work vector `update` after
           `SNESSolve` (lines 163--164, 178) or after `TSComputeRHSFunction`
           (lines 186, 200);
`implicit` -- `PetscDSGetImplicit prob f` (lines 170 / 192). -/
def post (dt sol stage : Rat) (implicit : Bool) : Rat :=
  if implicit then stage else sol + dt * stage

/-- Boundary case `dt = 0` (`dt = ts->time_step`, line 151): the explicit
branch adds `0 * au[d]`, leaving `as[d]` unchanged (line 202), while the
implicit branch still copies `au[d]` (line 180). -/
theorem post_zero (sol stage : Rat) (implicit : Bool) :
    post 0 sol stage implicit = if implicit then stage else sol := by
  cases implicit <;> simp [post, Rat.add_zero]

/-- Order selection, implicit side: line 180 copies the stage value, so the
result does not depend on `dt` at all. -/
theorem post_implicit (sol stage dt : Rat) : post dt sol stage true = stage := by
  simp [post]

/-- Order selection, implicit side: two different time steps give the same
implicit slot value. -/
theorem post_implicit_dt_free (sol stage dt₁ dt₂ : Rat) :
    post dt₁ sol stage true = post dt₂ sol stage true := by
  simp [post]

/-- Order selection, explicit side: line 202 is exactly one forward-Euler
increment, with slope in `dt` equal to the RHS value `stage`. -/
theorem post_explicit (sol stage dt : Rat) :
    post dt sol stage false = sol + dt * stage := by
  simp [post]

/-- Family statement for the explicit side: the increment is affine in `dt`,
so two admissible time steps differ by `(dt₁ - dt₂) * stage`.  Stated in
addition-only form so that it holds with the core `Rat` lemmas. -/
theorem post_explicit_family (sol stage dt₁ dt₂ : Rat) :
    post dt₁ sol stage false + dt₂ * stage
      = post dt₂ sol stage false + dt₁ * stage := by
  simp [post, Rat.add_assoc, Rat.add_comm, Rat.add_left_comm]

/-- Consequence for an admissible input: an explicit slot whose RHS vanishes
at the stage state is unchanged by the step. -/
theorem post_explicit_of_stage_zero (sol dt : Rat) :
    post dt sol 0 false = sol := by
  simp [post, Rat.mul_zero, Rat.add_zero]

/-- Whole-field version: applying the split slot by slot to a family of slots. -/
def stepAll {ι : Type} (dt : Rat) (sol stage : ι → Rat) (implicit : ι → Bool) :
    ι → Rat :=
  fun i => post dt (sol i) (stage i) (implicit i)

/-- The state that the explicit RHS at line 186 is evaluated on is the *mixed*
state: implicit slots already hold their new (stage) value (written at line
180), explicit slots still hold the old value.  In the model this is the
`dt = 0` split. -/
theorem stepAll_zero_eq_mixed {ι : Type} (sol stage : ι → Rat)
    (implicit : ι → Bool) :
    stepAll 0 sol stage implicit
      = fun i => if implicit i then stage i else sol i := by
  funext i
  exact post_zero (sol i) (stage i) (implicit i)

/-- Two explicit steps with a frozen RHS value `stage` accumulate their time
steps: `dt₂`-step after `dt₁`-step adds `(dt₁ + dt₂) * stage`. -/
theorem post_explicit_two_step (sol stage dt₁ dt₂ : Rat) :
    post dt₂ (post dt₁ sol stage false) stage false
      = sol + (dt₁ + dt₂) * stage := by
  simp [post, Rat.add_mul, Rat.add_assoc]

/-- Numerical witness, explicit side: `sol = 3`, `stage = 2`, `dt = 1`
gives `3 + 1*2 = 5` (line 202). -/
example : post 1 3 2 false = 5 := by
  rw [post_explicit]
  rw [Rat.one_mul, Rat.add_def]
  rfl

/-- Numerical witness, implicit side: the same data give `2`, independent of
`dt` (line 180). -/
example : post 1 3 2 true = 2 := by
  rw [post_implicit]

/-- Numerical witness that the implicit slot does not see the time step:
`dt = 1` and `dt = 7` give the same value. -/
example : post 1 3 2 true = post 7 3 2 true :=
  post_implicit_dt_free 3 2 1 7

/-- The main combined proposal: zero-step consistency, implicit branch is
time-step independent, explicit branch is one forward-Euler increment. -/
theorem proposal :
    (∀ (sol stage : Rat) (implicit : Bool),
        post 0 sol stage implicit = if implicit then stage else sol)
    ∧ (∀ (sol stage dt : Rat), post dt sol stage true = stage)
    ∧ (∀ (sol stage dt : Rat), post dt sol stage false = sol + dt * stage) :=
  ⟨post_zero, fun _ _ _ => post_implicit _ _ _, fun _ _ _ => post_explicit _ _ _⟩

end Swarm
