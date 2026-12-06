/-
Lean model of the ARKIMEX step-completion arithmetic in
`TSEvaluateStep_ARKIMEX` (src/ts/impls/arkimex/arkimex.c lines 1225-1298).
Scalar-per-component model over `Int` (core Lean only).
-/

namespace Swarm

/-- Pointwise equality of mapped lists. -/
theorem map_congr' (l : List Nat) (f g : Nat → Int) (h : ∀ j, f j = g j) :
    l.map f = l.map g := by
  induction l with
  | nil => rfl
  | cons x xs ih => simp [h x, ih]

/-- `h * Sum_{j<n} w j * ydot j`: scalar effect of `w[j] = h*w[j]` followed by
`VecMAXPY(X,n,w,ydot)` (line 1252-1253, and 1269-1270, 1280-1281 with other weights). -/
def inc (n : Nat) (h : Int) (w ydot : Nat → Int) : Int :=
  h * ((List.range n).map (fun j => w j * ydot j)).sum

/-- Pointwise differences sum to the difference of the sums. -/
theorem sum_map_sub (l : List Nat) (a b : Nat → Int) :
    (l.map (fun j => a j - b j)).sum = (l.map a).sum - (l.map b).sum := by
  induction l with
  | nil => simp
  | cons x xs ih =>
    simp only [List.map_cons, List.sum_cons, ih]
    omega

/-- The `(bembedt - bt)` increment (lines 1280-1281) is the difference of the
embedded increment (1269-1270) and the standard increment (1252-1253). -/
theorem inc_sub (n : Nat) (h : Int) (bt be ydot : Nat → Int) :
    inc n h (fun j => be j - bt j) ydot = inc n h be ydot - inc n h bt ydot := by
  unfold inc
  rw [map_congr' (List.range n) (fun j => (be j - bt j) * ydot j)
    (fun j => be j * ydot j - bt j * ydot j) (fun j => by rw [Int.sub_mul])]
  rw [sum_map_sub (List.range n) (fun j => be j * ydot j) (fun j => bt j * ydot j)]
  rw [Int.mul_sub]

/-- Rollback-and-re-complete (lines 1278-1281): if `sol` (`ts->vec_sol`, copied
at line 1279) already carries the standard completion increment from the step
start `x0`, then adding the `(bembedt - bt)` increment gives the embedded
completion of lines 1269-1270. -/
theorem rollback (x0 sol h : Int) (n : Nat) (bt be ydot : Nat → Int)
    (hsol : sol = x0 + inc n h bt ydot) :
    sol + inc n h (fun j => be j - bt j) ydot = x0 + inc n h be ydot := by
  rw [hsol, inc_sub]
  omega

/-- Completion value: initial value + implicit increment + explicit increment;
the explicit increment is `0` unless `tab->additive && ark->imex && hasE`
(lines 1254-1260). -/
def complete (x0 impl exp : Int) : Int := x0 + impl + exp

/-- Lines 1254-1260 with the explicit completion switched off (not additive, not
IMEX, or no RHS function): the standard completion is implicit-only. -/
theorem complete_implicit_only (x0 h : Int) (n : Nat) (bt b ydotI ydotR : Nat → Int) :
    complete x0 (inc n h bt ydotI) (if false then inc n h b ydotR else 0)
      = x0 + inc n h bt ydotI := by
  unfold complete
  simp

/-- Order selection for `*done`: `tab->order` (line 1246) always succeeds; the
embedded order `tab->order - 1` (line 1265) succeeds only if `tab->bembedt`
exists (line 1266 `goto unavailable`); all other orders fall through to
lines 1293-1296, which set `*done = PETSC_FALSE`. Assumes `done` is non-null. -/
def doneFlag (tabOrder order : Int) (hasEmbet : Bool) : Bool :=
  if order = tabOrder then true
  else if order = tabOrder - 1 then hasEmbet
  else false

theorem doneFlag_iff (tabOrder order : Int) (hasEmbet : Bool) :
    doneFlag tabOrder order hasEmbet = true ↔
      (order = tabOrder ∨ (order = tabOrder - 1 ∧ hasEmbet = true)) := by
  unfold doneFlag
  by_cases h1 : order = tabOrder
  · simp [h1]
  · by_cases h2 : order = tabOrder - 1
    · simp [h2]
    · simp [h1, h2]

/-- In the embedded branch (`order = tab->order - 1`, line 1265) the flag written to
`*done` is exactly `tab->bembedt != NULL` (`true` at line 1290 / 1263, `false` at
line 1296 when line 1266 jumps to `unavailable`).  Consequently, when the tableau has
an embedded solution `bembedt` and the step is already complete, the rollback path
(lines 1279-1281) reproduces exactly the embedded completion that the incomplete-step
path (lines 1268-1270) would have computed from the step start `x0`. -/
theorem proposal (tabOrder order : Int) (hasEmbet : Bool)
    (x0 sol h : Int) (n : Nat) (bt be ydot : Nat → Int)
    (hord : order = tabOrder - 1)
    (hsol : sol = x0 + inc n h bt ydot) :
    doneFlag tabOrder order hasEmbet = hasEmbet ∧
    (hasEmbet = true →
      sol + inc n h (fun j => be j - bt j) ydot = x0 + inc n h be ydot) := by
  refine ⟨?_, ?_⟩
  · unfold doneFlag
    rw [hord]
    have hne : tabOrder - 1 ≠ tabOrder := by omega
    simp [hne]
  · intro _
    exact rollback x0 sol h n bt be ydot hsol

/-- Numerical witness for the same branch with `s = 1`, `h = 2`, `tab->order = 2`,
`order = 1`, `bt 0 = 1`, `bembedt 0 = 3`, `ydotI 0 = 1`, step start `x0 = 0`.
The standard completion is `2`, the rollback increment is `h*(3-1)*1 = 4`, and the
resulting embedded completion `6` equals `x0 + h*bembedt 0*ydotI 0`. -/
theorem witness :
    doneFlag 2 1 true = true ∧
    (0 + inc 1 2 (fun _ => 1) (fun _ => 1)) + inc 1 2 (fun _ => (3 : Int) - 1) (fun _ => 1)
      = 0 + inc 1 2 (fun _ => (3 : Int)) (fun _ => 1) ∧
    doneFlag 2 1 false = false := by
  refine ⟨by decide, ?_, by decide⟩
  decide

end Swarm
