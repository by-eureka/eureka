/-
  A short, self-contained model of the scalar recurrences in `KSPSolve_CR`
  (`src/ksp/ksp/impls/cr/cr.c`, lines 10-137).

  The C loop carries only three scalars across one pass of the `do { ... } while`
  body, and this file models exactly those three, in the order the C code
  computes them:

    * `btop = (RT, ART)`  -- opened at line 43, consumed at line 88 and 130,
      saved into `bbot` at line 93, recomputed at line 94 (and re-collected by
      `VecDotEnd` at lines 98/102/105/110).
    * `bbot`              -- the value of `btop` from the *previous* iteration
      (line 93 `bbot = btop;`, the "save then overwrite" order).
    * `apq  = (AP, Q)`    -- line 81, the denominator of the step length.

  The two derived scalars are the two coefficients the C code forms by division:

    * `ai = btop / apq`   -- line 88 `ai = btop / apq;`
    * `bi = btop / bbot`  -- line 130 `bi = btop / bbot;`

  All arithmetic is exact in `ℚ`; `Rat` is used because the project has no
  Mathlib (`Real`, `ℝ`, `sqrt` are unavailable).  This is a *scalar-algebra*
  model: it does not model vectors, the preconditioner `B`, `VecAXPY`,
  `VecAYPX`, or floating point.

  Source order that the statement depends on (do not permute!):
    line 81  `VecDot(AP, Q, &apq)`
    line 83  `if (PetscRealPart(apq) <= 0.0)` -- reject/break branch
    line 88  `ai = btop / apq`
    line 90  `VecAXPY(X, ai, P)`
    line 91  `VecAXPY(RT, -ai, Q)`
    line 92  `KSP_MatMult(..., RT, ART)`
    line 93  `bbot = btop`
    line 94  `VecDotBegin(RT, ART, &btop)`  -- `bbot` holds the *old* value
    line 130 `bi = btop / bbot`
    line 131 `VecAYPX(P, bi, RT)`
    line 132 `VecAYPX(AP, bi, ART)`
-/

namespace Swarm

/-- The scalars `KSPSolve_CR` carries across one loop iteration. -/
structure CRState where
  /-- `(RT, ART)`, lines 43 and 94/102. -/
  btop : Rat
  /-- Previous iteration's `btop`, captured at line 93. -/
  bbot : Rat
  /-- `(AP, Q)`, line 81. -/
  apq : Rat

/-- Line 88: the step length `ai = btop / apq`. -/
def CRState.ai (s : CRState) : Rat := s.btop / s.apq

/-- Line 130: the orthogonalization coefficient `bi = btop / bbot`. -/
def CRState.bi (s : CRState) : Rat := s.btop / s.bbot

/-- Positivity of a quotient, from positivity of both operands.
(No Mathlib: proved from `Rat.div_def` and `Rat.mul_pos`.) -/
theorem rat_div_pos {a b : Rat} (ha : 0 < a) (hb : 0 < b) : 0 < a / b := by
  rw [Rat.div_def]
  exact Rat.mul_pos ha ((Rat.inv_pos (a := b)).mpr hb)

/-- Line 88, sign part: an accepted step (`apq > 0`, line 83 does not fire)
with a positive numerator gives a positive step length. -/
theorem CRState.ai_pos (s : CRState) (hp : 0 < s.apq) (hb : 0 < s.btop) :
    0 < s.ai := rat_div_pos hb hp

/-- Line 130, sign part: two consecutive positive numerators give a positive
orthogonalization coefficient. -/
theorem CRState.bi_pos (s : CRState) (hb : 0 < s.btop) (hbb : 0 < s.bbot) :
    0 < s.bi := rat_div_pos hb hbb

/-- Line 88, exactness part: `apq * ai` reproduces the numerator `btop`, i.e.
the step length times the denominator it was formed from is the dot product
that line 94 will recompute one step later. -/
theorem CRState.ai_mul_apq (s : CRState) (h : s.apq ≠ 0) :
    s.ai * s.apq = s.btop :=
  Rat.div_mul_cancel h

/-- Line 130, exactness part: `bbot * bi` reproduces the numerator `btop`. -/
theorem CRState.bi_mul_bbot (s : CRState) (h : s.bbot ≠ 0) :
    s.bi * s.bbot = s.btop :=
  Rat.div_mul_cancel h

/-- **The one-step invariant of the CR recurrence.**

Assume the iteration is accepted by the line 83 test (`0 < apq`) and that both
the current and the previous numerator are positive.  (`0 < btop` is a *hypothesis*
of this theorem, not a consequence of the code: the line 114 guard
`PetscAbsScalar(btop) < 0.0` is constant-false and does not exclude `btop < 0` --
see `abs_btop_not_neg` below.)  Under that hypothesis:

* both coefficients formed by division are positive, so the two vector updates
  `X <- X + ai*P` (line 90) and `P <- RT + bi*P` (line 131) use positive
  multiples of `P` and of `RT`;
* and both are *exact* bridges back to the running numerator: the denominator
  used to form each coefficient, multiplied by that coefficient, is `btop`.

In particular the numerator `btop` is the single quantity that is exchanged
between the `ai` branch (denominator `apq`) and the `bi` branch (denominator
`bbot = btop_prev`): it is the invariant of the pair of recurrences. -/
theorem proposal (s : CRState) (hapq : 0 < s.apq) (hbtop : 0 < s.btop)
    (hbbot : 0 < s.bbot) :
    0 < s.ai ∧ 0 < s.bi ∧ s.ai * s.apq = s.btop ∧ s.bi * s.bbot = s.btop := by
  refine ⟨s.ai_pos hapq hbtop, s.bi_pos hbtop hbbot, ?_, ?_⟩
  · exact s.ai_mul_apq ((Rat.ne_of_lt hapq).symm)
  · exact s.bi_mul_bbot ((Rat.ne_of_lt hbbot).symm)

/-! ### A finite witness that the line 83 test really splits the branch

Two states with the *same* numerator `btop = 1` and the same `bbot = 1/2`, but
`apq = 2` (accepted) versus `apq = 0` (line 83 fires and the loop `break`s at
line 86 *before* line 88 is ever evaluated).

The witness is phrased on the line 83 test itself (`PetscRealPart(apq) <= 0.0`,
modelled as `¬ 0 < apq`) together with the line 88 value `ai` on the accepted
side, precisely so that the model never has to give a meaning to `1 / 0`: on
the rejected state the C code breaks at line 86 and `ai` is never formed. -/

/-- Lines 81/88 on an accepted iteration: `apq = 2 > 0`. -/
def accepted : CRState := ⟨1, 1 / 2, 2⟩

/-- Lines 81/83 on a rejected iteration: `apq = 0` makes line 83 break. -/
def rejected : CRState := ⟨1, 1 / 2, 0⟩

/-- Lines 83/88: with identical numerators `btop = 1`, the accepted state has a
positive step length while the rejected state fails the line 83 test, so the
`ai` coefficient is not determined by `btop` and `bbot` alone. -/
theorem branch_witness :
    0 < accepted.ai ∧ ¬ (0 < rejected.apq) ∧ rejected.btop = accepted.btop := by
  refine ⟨?_, ?_, rfl⟩
  · exact rat_div_pos (a := 1) (b := 2) (by decide) (by decide)
  · decide

/-- Line 83 rejects strictly negative denominators too (`PetscRealPart(apq) <= 0.0`,
not just `= 0`).  Same numerator `btop = 1` and same `bbot = 1/2` as `accepted`,
but `apq = -3`, so the `break` at line 86 fires before line 88. -/
def rejected_neg : CRState := ⟨1, 1 / 2, -3⟩

/-- Lines 83/86: a negative denominator takes the same exit as `apq = 0`. -/
theorem branch_witness_neg :
    ¬ (0 < rejected_neg.apq) ∧ rejected_neg.btop = accepted.btop := by
  refine ⟨by decide, rfl⟩

/-! ### The line 62 / line 114 guards are unsatisfiable

`if (PetscAbsScalar(btop) < 0.0)` appears at line 62 and again at line 114 and is
the only test that sets `KSP_DIVERGED_INDEFINITE_MAT`.  A real absolute value is
never negative, so over `ℚ` this guard is `False`, whatever `btop` is; the
`KSP_DIVERGED_INDEFINITE_MAT` branch is therefore unreachable, and the
indefiniteness detection that actually fires in `KSPSolve_CR` is the *other*
test, `PetscRealPart(apq) <= 0.0` at line 83 (`KSP_DIVERGED_INDEFINITE_PC`). -/

/-- Lines 62/114: `PetscAbsScalar(btop) < 0.0` cannot hold, for any numerator. -/
theorem abs_btop_not_neg (b : Rat) : ¬ (b.abs < 0) :=
  Rat.not_lt.mpr (Rat.abs_nonneg (x := b))

/-- The same fact at a concrete state, including one with a negative numerator. -/
theorem abs_btop_not_neg_witness :
    ¬ (accepted.btop.abs < 0) ∧ ¬ ((CRState.mk 1 (1 / 2) (-3)).btop.abs < 0) ∧
      ¬ ((-1 : Rat).abs < 0) :=
  ⟨abs_btop_not_neg _, abs_btop_not_neg _, abs_btop_not_neg _⟩

end Swarm
