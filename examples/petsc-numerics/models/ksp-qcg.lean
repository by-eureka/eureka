/-
  Lean model of a fragment of `KSPSolve_QCG` (src/ksp/ksp/impls/qcg/qcg.c).

  The model keeps only the scalar (one-dimensional) data combined by the C code:
  the accepted iterate `W`, the search direction `P`, the scaled right-hand side
  `BS` (called `b` here), the operator `A` (called `a`), and the trust radius
  `delta`.

  Scalar reductions (source lines in comments):

  * `ptasp` = P . ASP                      (line 210; ASP = A P, lines 204-207)
  * `bt`    = bstp + wtasp = b.p + w.(A p) (lines 224-225)
  * q(step) = step * (bt + step/2 * ptasp) (lines 227-228)
  * X(step) = W + step * P                 (lines 244, 260)

  Everything is integral: `Q2 s = 2 * q(s)`, so `Q2 s1 <= Q2 s2` is exactly the
  C comparison `q1 <= q2` of line 229 (multiplication by 2 preserves order), and
  `onBoundary` is `||W + step P||^2 = delta^2`, the boundary equation solved by
  `KSPQCGQuadraticRoots` (lines 223, 258).
-/

namespace Swarm

/-- Scalar data of one QCG iteration (fixed, common scale). -/
structure Model where
  /-- `W`: current accepted iterate (line 272). -/
  w : Int
  /-- `P`: search direction (line 292). -/
  p : Int
  /-- `BS`: scaled right-hand side (line 178); `bstp = b.p` (line 225). -/
  b : Int
  /-- `A`: scaled operator; `ASP = a * p` (lines 204-207). -/
  a : Int
  /-- `delta`: trust-region radius (line 170). -/
  delta : Int

/-- `ptasp = P . (A P)` (line 210). -/
abbrev Model.ptasp (M : Model) : Int := M.a * M.p * M.p

/-- `bt2 = 2 * bt`, `bt = bstp + wtasp` (lines 224-225). -/
abbrev Model.bt2 (M : Model) : Int := 2 * (M.b * M.p + M.a * M.w * M.p)

/-- `Q2 s = 2 * q(s)`, `q(s) = s * (bt + s/2 * ptasp)` (lines 227-228). -/
abbrev Model.Q2 (M : Model) (s : Int) : Int := M.bt2 * s + M.ptasp * s * s

/-- `X = W + step * P` (lines 244, 260). -/
abbrev Model.X (M : Model) (s : Int) : Int := M.w + s * M.p

/-- `||W + step * P||^2 = delta^2` (lines 223, 258, and the invariant of
`pcgP->ltsnrm = pcgP->delta`, lines 232 and 262). -/
abbrev Model.onBoundary (M : Model) (s : Int) : Prop := M.X s * M.X s = M.delta * M.delta

/-- Step selection of lines 229-230 (and, unconditionally, of line 260). -/
abbrev Model.chooseStep (M : Model) (s1 s2 : Int) : Int :=
  if M.Q2 s1 ≤ M.Q2 s2 then s1 else s2

/-! ### Three finite inputs -/

/-- Negative curvature (`ptasp < 0`) with `bt = 0`. -/
def M1 : Model := { w := 1, p := 1, b := 1, a := -1, delta := 2 }

/-- Same geometry, `bt = -3`. -/
def M2 : Model := { w := 1, p := 1, b := -2, a := -1, delta := 2 }

/-- Positive curvature (`ptasp = 4`), interior critical step `s = -1`. -/
def M3 : Model := { w := 1, p := 2, b := 1, a := 1, delta := 3 }

/-- On `M1`: both quadratic roots are on the trust-region boundary, and the
`q1 <= q2` test of line 229 takes the *second* root (`step2 = -3`). -/
theorem negcurve_branch_takes_second :
    M1.onBoundary 1 ∧ M1.onBoundary (-3) ∧ M1.Q2 (-3) < M1.Q2 1 ∧
      M1.chooseStep 1 (-3) = -3 := by
  decide

/-- On `M2`: the same two roots, but now the first root wins (line 229). -/
theorem negcurve_branch_takes_first :
    M2.onBoundary 1 ∧ M2.onBoundary (-3) ∧ M2.Q2 1 < M2.Q2 (-3) ∧
      M2.chooseStep 1 (-3) = 1 := by
  decide

/-- On `M3`: the interior step `s = -1` is the critical point of the model
(`2 * ptasp * s + bt2 = 0`, i.e. `step = rtr / ptasp` of line 242 with
`rtr = -bt`), and the model increase away from it is the exact square
`ptasp * (t - s)^2`.  Both trust-region roots stay on the boundary. -/
theorem interior_step_is_critical :
    M3.ptasp = 4 ∧ 2 * M3.ptasp * (-1) + M3.bt2 = 0 ∧
      M3.Q2 1 - M3.Q2 (-1) = M3.ptasp * (1 - (-1)) * (1 - (-1)) ∧
      M3.Q2 (-2) - M3.Q2 (-1) = M3.ptasp * (-2 - (-1)) * (-2 - (-1)) ∧
      M3.onBoundary 1 ∧ M3.onBoundary (-2) := by
  decide

/-- Main claim: the model reproduces both branches of the negative-curvature
step selection (lines 222-230), keeps the trust-region boundary invariant
(lines 232, 262), and makes the interior step (line 242) the exact minimiser of
the model along `P`, with a `ptasp`-curvature square as the penalty. -/
theorem proposal :
    (M1.onBoundary 1 ∧ M1.onBoundary (-3) ∧ M1.Q2 (-3) < M1.Q2 1 ∧
      M1.chooseStep 1 (-3) = -3) ∧
    (M2.onBoundary 1 ∧ M2.onBoundary (-3) ∧ M2.Q2 1 < M2.Q2 (-3) ∧
      M2.chooseStep 1 (-3) = 1) ∧
    (M3.ptasp = 4 ∧ 2 * M3.ptasp * (-1) + M3.bt2 = 0 ∧
      M3.Q2 1 - M3.Q2 (-1) = M3.ptasp * (1 - (-1)) * (1 - (-1)) ∧
      M3.onBoundary 1 ∧ M3.onBoundary (-2)) := by
  decide

end Swarm
