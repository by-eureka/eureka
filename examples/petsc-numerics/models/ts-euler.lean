/-
  Swarm task `ts-euler` (PETSc `TSStep_Euler`, src/ts/impls/explicit/euler/euler.c, lines 10-43).

  Model of one accepted forward-Euler step, following the call order of `TSStep_Euler`:

    line 19  TSComputeRHSFunction(ts, ts->ptime, solution, update)
               update <- f(t_n, y_n)              (right-hand side at the *old* iterate)
    line 20  VecAYPX(update, ts->time_step, solution)
               update <- dt * update + solution   i.e. y_{n+1} = y_n + h * f(t_n, y_n)
    line 33  TSAdaptChoose(..., &next_time_step, &accept)  (does not touch the iterate)
    line 38  VecCopy(update, solution)        solution <- y_{n+1}   (iterate written only here)
    line 40  ts->ptime += ts->time_step;      t_{n+1} = t_n + h
    line 41  ts->time_step = next_time_step;  h <- h_next

  Scalar integer-valued instantiation of the linear test problem y' = lam * y, so
  that every operation is exact and only core Lean is needed.

  Omitted (not modelled): TSPreStage / TSPostStage (lines 18, 21),
  TSAdaptCheckStage (line 22) and TSFunctionDomainError (line 27) together with the
  rejection control flow (lines 23-37), the step-size change on line 41 (the model
  keeps `h` constant over the `n` steps), and all Vec/MPI/kernel details of
  VecAYPX and VecCopy.
-/

namespace Swarm

/-- Integrator state: current time `t` (`ts->ptime`) and scalar iterate `y`
(`ts->vec_sol`). -/
structure State where
  t : Int
  y : Int

/-- One forward-Euler step in the order of `TSStep_Euler`: the right-hand side
`lam * y` is formed from the old iterate (line 19), `AYPX` replaces
`update <- h * update + solution` (line 20), and the time is advanced by `h`
(line 40). -/
def step (lam h : Int) (s : State) : State :=
  { t := s.t + h, y := s.y + h * (lam * s.y) }

/-- `n` successive accepted Euler steps. -/
def iter (lam h : Int) : Nat → State → State
  | 0, s => s
  | n + 1, s => step lam h (iter lam h n s)

/-- Lines 19-20: with `update = lam * y` after the RHS evaluation, `VecAYPX`
collapses to one multiplication by the amplification factor `1 + h*lam`. -/
theorem step_y (lam h y : Int) : (step lam h ⟨0, y⟩).y = (1 + h * lam) * y := by
  show y + h * (lam * y) = (1 + h * lam) * y
  rw [← Int.mul_assoc, Int.add_mul, Int.one_mul]

/-- Associativity/commutativity rearrangement used in the induction step. -/
theorem mul_rot (c y A : Int) : c * (y * A) = y * (A * c) := by
  rw [← Int.mul_assoc, Int.mul_comm c y, Int.mul_assoc, Int.mul_comm c A]

/-- Factoring `y*P + h*(lam*(y*P))` into `y*(P*(1 + h*lam))`, the algebraic
content of one Euler step applied to a closed form. -/
theorem step_factor (lam h y P : Int) :
    y * P + h * (lam * (y * P)) = y * (P * (1 + h * lam)) := by
  rw [← Int.mul_assoc h lam (y * P), Int.mul_comm (h * lam) (y * P)]
  have e : y * P * 1 + y * P * (h * lam) = y * (P * (1 + h * lam)) := by
    rw [← Int.mul_add, Int.mul_assoc]
  simpa using e

/-- Time bookkeeping (line 40): after `n` accepted steps of size `h`,
`t_n = t_0 + n*h`. -/
theorem iter_t (lam h : Int) : ∀ (n : Nat) (s : State),
    (iter lam h n s).t = s.t + (n : Int) * h
  | 0, s => by simp [iter]
  | n + 1, s => by
      have ih : (iter lam h n s).t = s.t + (n : Int) * h := iter_t lam h n s
      simp only [iter, step, ih, Int.natCast_add, Int.natCast_one]
      rw [Int.add_mul, Int.one_mul, ← Int.add_assoc]

/-- Iterate propagation (lines 19-20 and 38): after `n` accepted steps of size
`h`, `y_n = y_0 * (1 + h*lam)^n`. -/
theorem iter_y (lam h : Int) : ∀ (n : Nat) (s : State),
    (iter lam h n s).y = s.y * (1 + h * lam) ^ n
  | 0, s => by simp [iter]
  | n + 1, s => by
      have ih : (iter lam h n s).y = s.y * (1 + h * lam) ^ n := iter_y lam h n s
      simp only [iter, step, ih, Int.pow_succ]
      exact step_factor lam h s.y _

/-- **Main claim.** For the scalar linear test problem `y' = lam*y`, `n` accepted
explicit-Euler steps of constant step size `h` (as implemented by lines 19-20 for
the update and line 40 for the time) advance the time by exactly `n*h` and
multiply the initial data by exactly `(1 + h*lam)^n`. -/
theorem proposal (lam h t₀ y₀ : Int) (n : Nat) :
    (iter lam h n ⟨t₀, y₀⟩).t = t₀ + (n : Int) * h ∧
    (iter lam h n ⟨t₀, y₀⟩).y = y₀ * (1 + h * lam) ^ n :=
  ⟨iter_t lam h n ⟨t₀, y₀⟩, iter_y lam h n ⟨t₀, y₀⟩⟩

/-! ### Explicit admissible inputs -/

/-- Neutral case: `lam = -1`, `h = 2`, so the amplification factor is
`1 + 2*(-1) = -1` of modulus one; two steps return the initial data exactly. -/
example : (iter (-1) 2 2 ⟨0, 1⟩).y = 1 := by decide

/-- Divergent case: `lam = -1`, `h = 3`, so the factor is `1 + 3*(-1) = -2`; after
two steps the iterate is `4 = (-2)^2` (modulus doubling every step). -/
example : (iter (-1) 3 2 ⟨0, 1⟩).y = 4 := by decide

/-- The matching time bookkeeping for that input: `t_2 = 0 + 2*3 = 6` (line 40). -/
example : (iter (-1) 3 2 ⟨0, 1⟩).t = 6 := by decide

/-- Consistency of the closed form with the explicit computation, for `n = 2`. -/
example : (iter (-1) 3 2 ⟨0, 1⟩).y = 1 * (1 + 3 * (-1)) ^ 2 := by decide

end Swarm
