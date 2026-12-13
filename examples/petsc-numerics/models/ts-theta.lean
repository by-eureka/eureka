/-
Model of the arithmetic in `TSStep_Theta` (PETSc, src/ts/impls/implicit/theta/theta.c, lines 197-268).

Source lines used:
  212  th->shift      = 1 / (th->Theta * ts->time_step)
  213  th->stage_time = ts->ptime + (th->endpoint ? 1 : th->Theta) * ts->time_step
  220  affine scaled by (th->Theta - 1) / th->Theta        (endpoint formulation, not modelled)
  215  VectorAXPY(th->X, 1/th->shift, th->Xdot)            (extrapolated initial guess, not modelled)
  230  VectorAXPBYPCZ(th->Xdot, -shift, shift, 0, X0, X)   => Xdot = -shift*X0 + shift*X
  233  VecAXPY(ts->vec_sol, ts->time_step, th->Xdot)       => u_new = u_old + dt*Xdot

Only the scalar arithmetic of those lines is modelled; SNESSolve (line 223) and the
adaptivity steps (lines 225, 243) are abstracted into hypotheses.
-/
namespace Swarm

/-- theta.c:212 `th->shift = 1/(Theta * dt)` -/
def shift (θ dt : Rat) : Rat := 1 / (θ * dt)

/-- theta.c:213, non-endpoint branch: `stage_time = ptime + Theta * dt` -/
def stageTime (p θ dt : Rat) : Rat := p + θ * dt

/-- theta.c:230, folded form: `Xdot = -shift*X0 + shift*X` -/
def xdot (θ dt X0 X : Rat) : Rat := shift θ dt * (X - X0)

/-- theta.c:230 in the literal C operand order `-shift*X0 + shift*X` -/
def xdotC (θ dt X0 X : Rat) : Rat := - (shift θ dt) * X0 + shift θ dt * X

/-- theta.c:233: `vec_sol += dt * Xdot` -/
def newtonStep (θ dt X0 X : Rat) : Rat := X0 + dt * xdot θ dt X0 X

/-- affine-in-time trajectory `u t = a + b * t` -/
def affine (a b t : Rat) : Rat := a + b * t

/-- The two spellings of `th->Xdot` used in theta.c:230 agree. -/
theorem xdot_eq_xdotC (θ dt X0 X : Rat) : xdot θ dt X0 X = xdotC θ dt X0 X := by
  rw [xdot, xdotC, Rat.sub_eq_add_neg, Rat.mul_add, Rat.mul_neg, Rat.neg_mul,
    Rat.add_comm]

/-- theta.c:212-213 reciprocal relation: `shift * (Theta*dt) = 1`. -/
theorem shift_mul (θ dt : Rat) (hq : θ * dt ≠ 0) : shift θ dt * (θ * dt) = 1 := by
  simpa [shift] using Rat.div_mul_cancel (a := 1) (b := θ * dt) hq

/-- theta.c:230 + 233: on a stage increment of size `b*(Theta*dt)` the update is `X0 + b*dt`. -/
theorem newtonStep_affine (b θ dt X0 X : Rat) (hq : θ * dt ≠ 0)
    (hX : X - X0 = b * (θ * dt)) :
    newtonStep θ dt X0 X = X0 + b * dt := by
  have hs : shift θ dt * (θ * dt) = 1 := shift_mul θ dt hq
  have hcore : dt * (shift θ dt * (X - X0)) = b * dt := by
    rw [hX]
    rw [show shift θ dt * (b * (θ * dt)) = b * (shift θ dt * (θ * dt)) from by
          rw [← Rat.mul_assoc, Rat.mul_comm (shift θ dt) b, Rat.mul_assoc]]
    rw [hs, Rat.mul_one, Rat.mul_comm]
  show X0 + dt * (shift θ dt * (X - X0)) = X0 + b * dt
  rw [hcore]

/-- Main claim: for any affine trajectory `u t = a + b*t`, if the stage value at
`stage_time = t0 + Theta*dt` (theta.c:213, non-endpoint branch) is exact, i.e.
`X - X0 = u (t0 + Theta*dt) - u t0 = b*(Theta*dt)`, then the accepted solution built by
theta.c:230/233 is exactly `u (t0 + dt)`: the step is exact on affine solutions. -/
theorem proposal (a b t0 θ dt X0 X : Rat) (hq : θ * dt ≠ 0)
    (hX0 : X0 = affine a b t0) (hX : X - X0 = b * (θ * dt)) :
    newtonStep θ dt X0 X = affine a b (t0 + dt) := by
  have h1 : newtonStep θ dt X0 X = X0 + b * dt := newtonStep_affine b θ dt X0 X hq hX
  subst hX0
  rw [h1, affine, affine, Rat.mul_add, Rat.add_assoc]

/- Scope note: all statements above are in exact rational arithmetic.  In binary64
(PetscReal on a default build) the composed update `dt*(shift*Δ)` with
`shift = 1/(Theta*dt)` (theta.c:212,230,233) is *not* always the same double as the
mathematically equal `Δ/Theta`; e.g. dt = 0.1, Theta = 0.7, Δ = 1 gives values that
differ by one ulp (`#eval` check).  So `proposal` formalizes the exactness property of
the theta update, not its floating-point evaluation. -/

end Swarm
