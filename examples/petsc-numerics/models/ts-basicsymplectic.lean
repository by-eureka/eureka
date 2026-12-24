/-
# `TSStep_BasicSymplectic`: stage map, internal time accumulator, consistency

Source: `src/ts/impls/symplectic/basicsymplectic/basicsymplectic.c` lines 203-253
(pinned range of this task), specifically the stage loop:

```
 223  for (PetscInt iter = 0; iter < scheme->s; iter++) {
 228    if (scheme->c[iter]) {
 229      PetscCall(TSComputeRHSFunction(subts_q, ptime, p, q_update));
 230      PetscCall(VecAXPY(q, scheme->c[iter] * ts->time_step, q_update));
 231    }
 233    if (scheme->d[iter]) {
 234      ptime = ptime + scheme->d[iter] * ts->time_step;
 235      PetscCall(TSComputeRHSFunction(subts_p, ptime, q, p_update));
 236      PetscCall(VecAXPY(p, scheme->d[iter] * ts->time_step, p_update));
 237    }
```

Model: a state is a pair `(q, p)` of rationals, `F` is the `is_q` RHS (`dq/dt = F p`) and
`G` the `is_p` RHS (`dp/dt = G q`).  Both are assumed *autonomous* (no explicit `ptime`
argument), which is the one modelling restriction; see the module note at the end.

`stage` mirrors lines 228-237: `q` is advanced first, and the `p` RHS is evaluated at the
*already updated* `q` (line 235 reads `q` after line 230 wrote it).  `stageTime` mirrors the
`ptime` accumulator of line 234.  Both `if (scheme->c[iter])` / `if (scheme->d[iter])` guards
are redundancy-eliminated the same way C does: a zero coefficient contributes the arithmetic
value `0`, so the guard can be dropped (`stageTime_zero_head`, and the `c = 0` half of
`stage`), and when *both* coefficients vanish the stage is the identity (`stage_zero_coeffs`).

Main result (`Swarm.proposal`): the order/consistency condition `∑ dᵢ = 1` on the stage
coefficients makes the internal `ptime` end at `t + h`, i.e. exactly one `ts->time_step`
later, matching line 249 (`ts->ptime += next_time_step`) for *every* admissible coefficient
list (a whole family of inputs, not one instance).
-/

namespace Swarm

/-- Model of the `(q, p)` partitioned solution (`solution = (q, p)`, compare lines 225-226). -/
structure St where
  q : Rat
  p : Rat
  deriving DecidableEq, Repr

/-- One stage of the scheme, lines 227-237: position update with coefficient `c` using `F`,
then velocity update with coefficient `d` using `G` evaluated at the updated position. -/
def stage (F G : Rat → Rat) (h c d : Rat) (s : St) : St :=
  let q' := s.q + c * h * F s.p
  ⟨q', s.p + d * h * G q'⟩

/-- The full stage loop (line 223): fold `stage` over the coefficient table `(cᵢ, dᵢ)`. -/
def runStages (F G : Rat → Rat) (h : Rat) : List (Rat × Rat) → St → St
  | [], s => s
  | (c, d) :: rest, s => runStages F G h rest (stage F G h c d s)

/-- The internal time accumulator of line 234 (`ptime = ptime + d[iter]*time_step`). -/
def stageTime (h t : Rat) : List Rat → Rat
  | [] => t
  | d :: ds => stageTime h (t + d * h) ds

/-! ## Closed forms for the stage map (lines 228-237) -/

/-- Position update of one stage (line 230). -/
theorem stage_q (F G : Rat → Rat) (h c d : Rat) (s : St) :
    (stage F G h c d s).q = s.q + c * h * F s.p := rfl

/-- Velocity update of one stage (line 236): `G` is evaluated at the *updated* position. -/
theorem stage_p (F G : Rat → Rat) (h c d : Rat) (s : St) :
    (stage F G h c d s).p = s.p + d * h * G (s.q + c * h * F s.p) := rfl

/-- A stage with `c = 0` leaves the position untouched: dropping the `VecAXPY` of line 230
adds the arithmetic zero. -/
theorem stage_c_zero (F G : Rat → Rat) (h d : Rat) (s : St) :
    (stage F G h 0 d s).q = s.q := by
  rw [stage_q, Rat.zero_mul, Rat.zero_mul, Rat.add_zero]

/-- A stage with `d = 0` leaves the velocity untouched (line 236 skipped). -/
theorem stage_d_zero (F G : Rat → Rat) (h c : Rat) (s : St) :
    (stage F G h c 0 s).p = s.p := by
  rw [stage_p, Rat.zero_mul, Rat.zero_mul, Rat.add_zero]

/-- If both coefficients of a stage vanish, the whole stage is the identity on the state:
this is what "the guards at lines 228 and 233 are both false" means, and it also shows
that the guards are semantically redundant (a zero `d` moves `ptime` by `0`). -/
theorem stage_zero_coeffs (F G : Rat → Rat) (h : Rat) (s : St) :
    stage F G h 0 0 s = s := by
  obtain ⟨q, p⟩ := s
  simp only [stage, Rat.zero_mul, Rat.add_zero]

/-! ## The internal time accumulator (line 234) -/

/-- Exact value of the `ptime` accumulator after all stages: `t + h * ∑ dᵢ`. -/
theorem stageTime_eq (h t : Rat) (ds : List Rat) :
    stageTime h t ds = t + h * ds.sum := by
  induction ds generalizing t with
  | nil => simp only [stageTime, List.sum_nil, Rat.mul_zero, Rat.add_zero]
  | cons d ds ih =>
      rw [stageTime, ih, List.sum_cons, Rat.mul_add, Rat.add_assoc t (d * h) (h * ds.sum),
        Rat.mul_comm d h]

/-- Consistency / order-selection formula: if the `d` coefficients sum to `1`, the internal
time after the stage loop is `t + h`, exactly the `ts->ptime += next_time_step` of line 249.
This holds for the whole family of admissible coefficient tables. -/
theorem proposal (h t : Rat) (ds : List Rat) (hsum : ds.sum = 1) :
    stageTime h t ds = t + h := by
  rw [stageTime_eq, hsum, Rat.mul_one]

/-- The `if (scheme->d[iter])` guard of line 233 is arithmetically redundant: a leading zero
`d` coefficient leaves the accumulated time where it was. -/
theorem stageTime_zero_head (h t : Rat) (ds : List Rat) :
    stageTime h t (0 :: ds) = stageTime h t ds := by
  rw [stageTime, Rat.zero_mul, Rat.add_zero]

/-- Explicit admissible input, one-stage symplectic Euler (`c = 0`, `d = 1`), harmonic
oscillator `F p = p`, `G q = -q`, step size `1`, start `(q, p) = (1, 0)`: the state after the
stage is `(1, -1)` — i.e. the position is untouched (`c = 0`) and the velocity is advanced. -/
theorem euler_witness :
    runStages (fun p => p) (fun q => -q) 1 [(0, 1)] ⟨1, 0⟩ = ⟨1, -1⟩ := by
  simp only [runStages, stage, Rat.zero_mul, Rat.add_zero, Rat.zero_add, Rat.one_mul]

/-- Same input, two stages of coefficient `(0, 1)`: both stages only advance the velocity,
so the accumulated velocity is `-2`, and the time accumulator has advanced by `1 + 1 = 2`
stage-slots, while `∑ dᵢ = 2` (not `1`), so line 249's single `time_step` increment is a
different quantity. -/
theorem euler_witness_two_stages :
    runStages (fun p => p) (fun q => -q) 1 [(0, 1), (0, 1)] ⟨1, 0⟩ = ⟨1, -2⟩ ∧
      stageTime 1 0 [1, 1] = 2 := by
  refine ⟨?_, ?_⟩
  · simp only [runStages, stage, Rat.zero_mul, Rat.add_zero, Rat.zero_add, Rat.one_mul]
    decide +kernel
  · rw [stageTime_eq, List.sum_cons, List.sum_cons, List.sum_nil, Rat.zero_add]
    decide +kernel

/-- Sanity check on the same one-stage input: the state is *not* preserved, so a stage
rejection after line 230/236 has already mutated `solution` (see the C-level question in the
report about the `goto finally` of line 242). -/
theorem euler_witness_ne : runStages (fun p => p) (fun q => -q) 1 [(0, 1)] ⟨1, 0⟩ ≠ ⟨1, 0⟩ := by
  rw [euler_witness]
  intro h
  injection h with h1 h2
  exact absurd h2 (by decide +kernel)

end Swarm
