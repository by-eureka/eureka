/-
  Model of `TSInterpolate_EIMEX` (src/ts/impls/eimex/eimex.c:149-172).

  Informal source (cubic Hermite interpolation of the EIMEX step, on the closed
  step `[ts->ptime - h, ts->ptime]`):

    h     = ts->ptime - ts->ptime_prev                        -- eimex.c:154
    t     = (itime - ts->ptime + h) / h                       -- eimex.c:157
    D0    = YdotI after TSComputeIFunction(ptime - h, Y0)      -- eimex.c:160-161
    a1    = 2t^3 - 3t^2 + 1,  b1 = -(t^3 - 2t^2 + t) * h       -- eimex.c:163-164
    X     = a1 * Y0 + b1 * D0                                  -- eimex.c:165
    D1    = YdotI after TSComputeIFunction(ptime, Y1)          -- eimex.c:167
    a2    = -2t^3 + 3t^2,     b2 = -(t^3 - t^2) * h            -- eimex.c:168-169
    X     = a2 * Y1 + b2 * D1 + X                              -- eimex.c:170

  We keep only the scalar/algebraic skeleton: each component of `X`, `Y0`,
  `Y1`, `D0`, `D1` obeys the same scalar recurrence, so one `Int`-valued
  component models the update exactly (coefficients and `h` are integers here;
  C uses `PetscReal`).  `t` is an argument, so the quotient at eimex.c:157 and
  a possible `h = 0` are not modelled.

  Omitted (see the report note): floating point, `VecZeroEntries`,
  the `VecAXPBYPCZ` kernels of eimex.c:165 and eimex.c:170 (in particular the
  accumulate flag `z = 1.0`), and the two `TSComputeIFunction` solver calls
  eimex.c:161 / eimex.c:167 that produce `D0` and `D1`.
-/

namespace Swarm

/-- eimex.c:163 weight of the previous solution: `2*t*t*t - 3*t*t + 1`. -/
def a1 (t : Int) : Int := 2 * t ^ 3 - 3 * t ^ 2 + 1

/-- eimex.c:164 weight of the left derivative: `-(t*t*t - 2*t*t + t) * h`. -/
def b1 (t h : Int) : Int := -(t ^ 3 - 2 * t ^ 2 + t) * h

/-- eimex.c:168 weight of the current solution: `-2*t*t*t + 3*t*t`. -/
def a2 (t : Int) : Int := -2 * t ^ 3 + 3 * t ^ 2

/-- eimex.c:169 weight of the right derivative: `-(t*t*t - t*t) * h`. -/
def b2 (t h : Int) : Int := -(t ^ 3 - t ^ 2) * h

/-- One scalar component of `X` after the two `VecAXPBYPCZ` calls
(eimex.c:165 and eimex.c:170).  `Y0`, `Y1` are the components of
`ext->VecSolPrev` and `ext->Y`, `D0` and `D1` the components of `YdotI`
produced by the calls at eimex.c:161 and eimex.c:167 respectively. -/
def interp (Y0 Y1 D0 D1 t h : Int) : Int :=
  a1 t * Y0 + b1 t h * D0 + (a2 t * Y1 + b2 t h * D1)

/-- Cumulated derivative weight of the interpolant (eimex.c:164+169). -/
def bsum (t h : Int) : Int := b1 t h + b2 t h

/-- The two `a` weights form a partition of unity (eimex.c:163, 168). -/
theorem a1_add_a2 (t : Int) : a1 t + a2 t = 1 := by
  unfold a1 a2
  grind

/-- The two `b` weights cumulate to `-(2*t^3-3*t^2+t) * h`. -/
theorem bsum_eq (t h : Int) : bsum t h = -(2 * t ^ 3 - 3 * t ^ 2 + t) * h := by
  unfold bsum b1 b2
  grind

/-- Left derivative weight is `-h*(t^3-2t^2+t)`, i.e. it vanishes at `t = 0`
(eimex.c:164). -/
theorem b1_zero (h : Int) : b1 0 h = 0 := by
  unfold b1
  grind

/-- Left derivative weight vanishes at `t = 1` (eimex.c:164). -/
theorem b1_one (h : Int) : b1 1 h = 0 := by
  unfold b1
  grind

/-- Right derivative weight vanishes at `t = 0` (eimex.c:169). -/
theorem b2_zero (h : Int) : b2 0 h = 0 := by
  unfold b2
  grind

/-- Right derivative weight vanishes at `t = 1` (eimex.c:169). -/
theorem b2_one (h : Int) : b2 1 h = 0 := by
  unfold b2
  grind

/-- At the right end of the step (`t = 1`, i.e. `itime = ts->ptime`) the update
reproduces `Y1` exactly, independently of `Y0`, `D0`, `D1` and `h`. -/
theorem interp_one (Y0 Y1 D0 D1 h : Int) : interp Y0 Y1 D0 D1 1 h = Y1 := by
  unfold interp a1 a2
  rw [b1_one, b2_one]
  grind

/-- At the left end of the step (`t = 0`, i.e. `itime = ts->ptime - h`) the
update reproduces `Y0` exactly. -/
theorem interp_zero (Y0 Y1 D0 D1 h : Int) : interp Y0 Y1 D0 D1 0 h = Y0 := by
  unfold interp a1 a2
  rw [b1_zero, b2_zero]
  grind

/-- Constant-flow consistency: for a stationary state (`Y0 = Y1 = Y`,
`D0 = D1 = 0`) the interpolant is `Y` for every parameter `t` and step `h`.
Family form of the partition of unity `a1 t + a2 t = 1`. -/
theorem interp_const (Y t h : Int) : interp Y Y 0 0 t h = Y := by
  unfold interp
  have hsum : a1 t + a2 t = 1 := a1_add_a2 t
  grind

/-- Main checked consequence of `TSInterpolate_EIMEX`: the `a` weights are a
partition of unity, the cumulative `b` weight is the Hermite weight
`-(2t^3-3t^2+t)h`, and the assembled update reproduces both endpoints of the
step and every stationary state. -/
theorem proposal (Y0 Y1 D0 D1 h : Int) :
    (∀ t, a1 t + a2 t = 1) ∧
    (∀ t, bsum t h = -(2 * t ^ 3 - 3 * t ^ 2 + t) * h) ∧
    interp Y0 Y1 D0 D1 1 h = Y1 ∧
    interp Y0 Y1 D0 D1 0 h = Y0 ∧
    (∀ t, interp Y0 Y0 0 0 t h = Y0) :=
  ⟨a1_add_a2, fun t => bsum_eq t h, interp_one Y0 Y1 D0 D1 h, interp_zero Y0 Y1 D0 D1 h,
   fun t => interp_const Y0 t h⟩

end Swarm
