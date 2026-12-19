/-
Swarm model of the secant step selection in SNESLineSearchApply_Secant
(src/snes/linesearch/impls/secant/linesearchsecant.c, rev 6a41641, lines 121-181).
Rational arithmetic (core Lean `Rat`). See the report for omissions.
-/
namespace Swarm

def Rabs (x : Rat) : Rat := if x < 0 then -x else x

/-- Loop-body state: lambda, lambda_old, fnrm, fnrm_mid, fnrm_old, tolerances. -/
structure St where
  lam : Rat      -- C 27
  lamOld : Rat   -- C 37, C 178
  f : Rat        -- C 68 / C 79
  fMid : Rat     -- C 71 / C 75
  fOld : Rat     -- C 39 / C 41, C 180
  minLam : Rat   -- C 30
  maxLam : Rat   -- C 30, C 102
  atol : Rat     -- C 30
  ltol : Rat     -- C 30

def St.dLam (s : St) : Rat := s.lam - s.lamOld                     -- C 121
def St.dF (s : St) : Rat := (3 * s.f - 4 * s.fMid + s.fOld) / s.dLam     -- C 134
def St.dFOld (s : St) : Rat := (-3 * s.fOld + 4 * s.fMid - s.f) / s.dLam -- C 135
def St.d2F (s : St) : Rat := (s.dF - s.dFOld) / s.dLam             -- C 138

/-- Secant candidate before the minlambda clamp, C 151-159. -/
def St.secant (s : St) : Rat :=
  if 0 < s.d2F then s.lam - s.dF / s.d2F else s.lam + s.dF / s.d2F

/-- Candidate after the C 163 clamp (`lambda_update < minlambda` -> midpoint). -/
def St.clamped (s : St) : Rat :=
  if s.secant < s.minLam then (s.lam + s.lamOld) / 2 else s.secant

inductive Outcome where
  | stop (lam : Rat)      -- break, keep lambda (C 126, 143, 155, 164)
  | accept (lam : Rat)    -- C 178-181: lambda := update
  deriving DecidableEq, Repr

/-- One pass of the loop body, in C's test order; `del2Fnrm = 0` breaks
before any division (C 153-159). -/
def step (s : St) : Outcome :=
  if Rabs s.dLam < s.ltol then .stop s.lam
  else if Rabs s.dF ≤ s.atol then .stop s.lam
  else if s.d2F = 0 then .stop s.lam
  else if s.maxLam < s.clamped then .stop s.lam
  else .accept s.clamped

theorem Rat.div_pos {a b : Rat} (ha : 0 < a) (hb : 0 < b) : 0 < a / b := by
  rw [Rat.div_def]
  exact Rat.mul_pos ha (Rat.inv_pos.mpr hb)

theorem Rat.sub_lt_self {l x : Rat} (hx : 0 < x) : l - x < l := by
  have h := (Rat.add_lt_add_left (c := l - x) (a := 0) (b := x)).mpr hx
  simpa [Rat.add_zero, Rat.sub_add_cancel] using h

/-- Tolerance guards off, positive centered second difference (first secant
branch) and positive slope: the accepted step is strictly downhill (C 150). -/
theorem proposal (s : St)
    (hltol : ¬ Rabs s.dLam < s.ltol)
    (hatol : ¬ Rabs s.dF ≤ s.atol)
    (hd2 : 0 < s.d2F)
    (hdf : 0 < s.dF)
    (hclamp : ¬ s.lam - s.dF / s.d2F < s.minLam)
    (hmax : s.lam ≤ s.maxLam) :
    step s = .accept (s.lam - s.dF / s.d2F) ∧ s.lam - s.dF / s.d2F < s.lam := by
  have hne : s.d2F ≠ 0 := fun h => Rat.lt_irrefl (h ▸ hd2)
  have hcl : s.clamped = s.lam - s.dF / s.d2F := by
    unfold St.clamped St.secant
    rw [if_pos hd2, if_neg hclamp]
  have hlt : s.lam - s.dF / s.d2F < s.lam :=
    Rat.sub_lt_self (Rat.div_pos hdf hd2)
  have hmaxok : ¬ s.maxLam < s.clamped := by
    rw [hcl]
    exact (Rat.not_lt).mpr (Rat.le_trans (Rat.le_of_lt hlt) hmax)
  refine ⟨?_, hlt⟩
  unfold step
  rw [if_neg hltol, if_neg hatol, if_neg hne, if_neg hmaxok, hcl]

/-- Equality boundary: del2Fnrm = 0 is a break, not a division (C 153-159). -/
theorem boundary_stop (s : St)
    (hltol : ¬ Rabs s.dLam < s.ltol)
    (hatol : ¬ Rabs s.dF ≤ s.atol)
    (h0 : s.d2F = 0) : step s = .stop s.lam := by
  unfold step
  rw [if_neg hltol, if_neg hatol, if_pos h0]

/-- Acceptance boundary: the atol test is non-strict (C 141), so equality
`|delFnrm| = atol` stops the search before any secant division, in contrast to
the strict ltol test on `delLambda` (C 124). -/
theorem atol_boundary_stop (s : St)
    (hltol : ¬ Rabs s.dLam < s.ltol)
    (h : Rabs s.dF = s.atol) : step s = .stop s.lam := by
  unfold step
  have hle : Rabs s.dF ≤ s.atol := by rw [h]; exact Rat.le_refl
  rw [if_neg hltol, if_pos hle]

end Swarm
