/-!
# A short Lean model of the order-selection / completion formula of
`TSEvaluateStep_RosW` (`src/ts/impls/rosw/rosw.c`, ll. 1088--1123)

The C routine evaluates the Rosenbrock-W step at a requested order:

* `order == tab->order` (l. 1096): if the step is incomplete, form
  `U = ts->vec_sol + MAXPY(tab->bt, ros->Y)` (ll. 1098--1100), otherwise copy
  `ts->vec_sol` (l. 1101); report `done = PETSC_TRUE` (l. 1102).
* `order == tab->order - 1` (l. 1104): require `tab->bembedt` (l. 1105); if the
  step is incomplete use the embedded weights `tab->bembedt`
  (ll. 1106--1109), otherwise use the rollback-and-recomplete weights
  `tab->bembedt - tab->bt` (ll. 1110--1113).
* any other order falls through to `unavailable` (ll. 1118--1121): report
  `done = PETSC_FALSE` (l. 1121).

Modelling choices (all arithmetic is exact, over `Int`):

* `dot w Y` is exactly the `VecMAXPY` increment `Σ_i w[i]*Y[i]` applied to a
  `VecCopy` of `ts->vec_sol`, so the vector arithmetic is represented by
  integer arithmetic on a single representative component.  The C code touches
  the vectors only through `VecCopy`/`VecMAXPY`, so a component-level model is
  faithful.
* `Option` encodes the answer: `some v` means `done = PETSC_TRUE` with
  `U = v`, `none` means the `unavailable` path, i.e. `done = PETSC_FALSE`.
* The `PetscCheck(done, ...)` guard at l. 1119 (error when `done` is a NULL
  pointer) is omitted: the model assumes `done` is a valid pointer.
* Nothing here models `ros->status` transitions, the Newton solves that build
  `ros->Y`, or the tableau data beyond `s`, `order`, `bt`, `bembedt`.
-/

namespace Swarm

/-- The part of `RosWTableau` inspected by `TSEvaluateStep_RosW`: number of
stages `s`, the method order `tab->order` (l. 1096), the completion weights
`tab->bt` (ll. 1099, 1111) and the optional embedded weights `tab->bembedt`
(ll. 1105, 1108, 1111); `none` is the C case `!tab->bembedt`. -/
structure Tab where
  /-- number of stages, `tab->s` -/
  s : Nat
  /-- method order, `tab->order` -/
  order : Nat
  /-- completion weights, `tab->bt` -/
  bt : Fin s → Int
  /-- embedded weights, `tab->bembedt` (`none` when absent) -/
  bemt : Option (Fin s → Int)

/-- The solver data used by the evaluation: the current solution
`ts->vec_sol` (`u`), the stages `ros->Y`, and whether
`ros->status == TS_STEP_INCOMPLETE`. -/
structure State (s : Nat) where
  /-- `ts->vec_sol` -/
  u : Int
  /-- `ros->Y` -/
  Y : Fin s → Int
  /-- `ros->status == TS_STEP_INCOMPLETE` -/
  incomplete : Bool

/-- `VecMAXPY(V, s, w, Y)` with `V` a copy of `ts->vec_sol`:
`Σ_{i<s} w[i] * Y[i]`. -/
def dot {s : Nat} (w Y : Fin s → Int) : Int :=
  (List.finRange s).foldl (fun a i => a + w i * Y i) 0

/-- The value of `U` after `VecCopy(ts->vec_sol, U)` followed by
`VecMAXPY(U, s, w, Y)` (ll. 1098--1100, 1107--1109, 1112--1113). -/
def completion {s : Nat} (st : State s) (w : Fin s → Int) : Int :=
  st.u + dot w st.Y

/-- `TSEvaluateStep_RosW` as a value-valued function:
`some U` means `*done = PETSC_TRUE` and `U` is the computed solution,
`none` is the `unavailable` fall-through (ll. 1118--1121), i.e.
`*done = PETSC_FALSE`. -/
def evalStep (tab : Tab) (st : State tab.s) (order : Nat) : Option Int :=
  if order = tab.order then
    if st.incomplete then some (completion st tab.bt) else some st.u
  else if order = tab.order - 1 then
    match tab.bemt with
    | none => none
    | some bemt =>
      if st.incomplete then some (completion st bemt)
      else some (completion st (fun i => bemt i - tab.bt i))
  else none

/-! ## Linearity of the `VecMAXPY` increment -/

/-- `Σ_i (w i - v i) * Y i = Σ_i w i * Y i - Σ_i v i * Y i`: the
rollback-and-recomplete increment (l. 1111) is the difference of the two
completion increments. -/
theorem dot_sub {s : Nat} (w v Y : Fin s → Int) :
    dot (fun i => w i - v i) Y = dot w Y - dot v Y := by
  have key : ∀ (l : List (Fin s)) (a b : Int),
      l.foldl (fun acc i => acc + (w i - v i) * Y i) (a - b)
        = l.foldl (fun acc i => acc + w i * Y i) a
          - l.foldl (fun acc i => acc + v i * Y i) b := by
    intro l
    induction l with
    | nil => intro a b; simp
    | cons i l ih =>
      intro a b
      simp only [List.foldl_cons]
      have h1 : (a - b) + (w i - v i) * Y i = (a + w i * Y i) - (b + v i * Y i) := by
        rw [Int.sub_mul]; omega
      rw [h1]
      exact ih _ _
  have h2 := key (List.finRange s) 0 0
  simpa [dot] using h2

/-! ## Order selection -/

/-- The requested order coincides with the method order (l. 1096): the
standard completion formula is used when the step is incomplete, and
`ts->vec_sol` is copied verbatim once the step is complete (l. 1101). -/
theorem evalStep_order (tab : Tab) (st : State tab.s) :
    evalStep tab st tab.order
      = some (if st.incomplete then completion st tab.bt else st.u) := by
  unfold evalStep
  rw [if_pos rfl]
  by_cases h : st.incomplete <;> simp [h]

/-- The requested order is `tab->order - 1` (l. 1104) and embedded weights are
present (l. 1105): the embedded completion formula is used for an incomplete
step (ll. 1106--1109), the rollback-and-recomplete weights `bembedt - bt` for
a complete one (ll. 1110--1113).

The hypothesis `0 < tab.order` is the admissibility condition on the tableau:
in C, `tab->order - 1` is `-1` for `tab->order = 0` and hence never equal to
the nonnegative `order`, whereas `Nat` subtraction truncates (`0 - 1 = 0`).
Only genuine tableaux (order at least 1) are modelled. -/
theorem evalStep_embedded (tab : Tab) (st : State tab.s) (bemt : Fin tab.s → Int)
    (hpos : 0 < tab.order) (hb : tab.bemt = some bemt) {order : Nat}
    (hord : order = tab.order - 1) :
    evalStep tab st order
      = some (if st.incomplete then completion st bemt
              else completion st (fun i => bemt i - tab.bt i)) := by
  unfold evalStep
  have hne : ¬ (order = tab.order) := by omega
  rw [if_neg hne, hord, hb]
  by_cases h : st.incomplete <;> simp [h]

/-- `tab->order - 1` is requested but the tableau has no embedded weights
(l. 1105): the routine falls through to `unavailable`.  Same admissibility
condition `0 < tab.order` as in `evalStep_embedded`. -/
theorem evalStep_no_bembedt (tab : Tab) (st : State tab.s) (hpos : 0 < tab.order)
    (hb : tab.bemt = none) {order : Nat} (hord : order = tab.order - 1) :
    evalStep tab st order = none := by
  unfold evalStep
  have hne : ¬ (order = tab.order) := by omega
  rw [if_neg hne, hord, hb]
  simp

/-- Any order other than `tab->order` and `tab->order - 1` is unavailable
(ll. 1118--1121), i.e. `*done = PETSC_FALSE`. -/
theorem evalStep_unavailable (tab : Tab) (st : State tab.s) {order : Nat}
    (h1 : order ≠ tab.order) (h2 : order ≠ tab.order - 1) :
    evalStep tab st order = none := by
  unfold evalStep
  rw [if_neg h1, if_neg h2]

/-! ## The main checked claim -/

/-- The embedded order-`(p-1)` solution is the order-`p` completion plus the
rollback correction `Σ_i (bembedt_i - bt_i) Y_i` (ll. 1111--1113). -/
theorem embedded_eq_full_plus_correction {s : Nat} (st : State s)
    (bt bemt : Fin s → Int) :
    completion st bemt
      = completion st bt + dot (fun i => bemt i - bt i) st.Y := by
  have h := dot_sub bemt bt st.Y
  unfold completion
  omega

/-- **Order selection and the embedded/rollback formulas of
`TSEvaluateStep_RosW`.**  For every admissible tableau (`0 < tab.order`, see
`evalStep_embedded`) and every state:

1. at the method order the standard completion formula is used (and `done`
   is true);
2. at order `tab->order - 1` with embedded weights present the embedded
   completion formula (incomplete step) or the rollback-and-recomplete
   formula (complete step) is used;
3. at order `tab->order - 1` without embedded weights the result is
   unavailable;
4. every other order is unavailable;
5. the embedded solution differs from the full-order completion by exactly
   the rollback increment `Σ_i (bembedt_i - bt_i) Y_i`. -/
theorem proposal (tab : Tab) (st : State tab.s) (hpos : 0 < tab.order) :
    evalStep tab st tab.order
        = some (if st.incomplete then completion st tab.bt else st.u)
    ∧ (∀ (bemt : Fin tab.s → Int), tab.bemt = some bemt →
        ∀ order, order = tab.order - 1 →
          evalStep tab st order
            = some (if st.incomplete then completion st bemt
                    else completion st (fun i => bemt i - tab.bt i)))
    ∧ (tab.bemt = none →
        ∀ order, order = tab.order - 1 → evalStep tab st order = none)
    ∧ (∀ order, order ≠ tab.order → order ≠ tab.order - 1 →
        evalStep tab st order = none)
    ∧ (∀ (bemt : Fin tab.s → Int), tab.bemt = some bemt →
        completion st bemt
          = completion st tab.bt + dot (fun i => bemt i - tab.bt i) st.Y) := by
  refine ⟨evalStep_order tab st, ?_, ?_, ?_, ?_⟩
  · intro bemt hb order hord
    exact evalStep_embedded tab st bemt hpos hb hord
  · intro hb order hord
    exact evalStep_no_bembedt tab st hpos hb hord
  · intro order h1 h2
    exact evalStep_unavailable tab st h1 h2
  · intro bemt _
    exact embedded_eq_full_plus_correction st tab.bt bemt

/-! ## A numerical witness -/

/-- A two-stage tableau of order 2 with `bt = (0,1)` and embedded weights
`bembedt = (1,1)` (a stand-in for a `RosWTableau` with `s = 2`). -/
def exTab : Tab :=
  { s := 2, order := 2, bt := fun i => if i = 1 then 1 else 0,
    bemt := some (fun _ => 1) }

/-- An incomplete step with `u = 3`, `Y = (2,5)`. -/
def exState : State 2 :=
  { u := 3, Y := fun i => if i = 0 then 2 else 5, incomplete := true }

/-- Order 2 (`= tab->order`): `U = 3 + 0*2 + 1*5 = 8`. -/
example : evalStep exTab exState 2 = some 8 := by decide

/-- Order 1 (`= tab->order - 1`, embedded): `U = 3 + 1*2 + 1*5 = 10`. -/
example : evalStep exTab exState 1 = some 10 := by decide

/-- Order 0 is unavailable: `*done = PETSC_FALSE`. -/
example : evalStep exTab exState 0 = none := by decide

/-- The correction identity on the witness: `10 = 8 + (1-0)*2 + (1-1)*5`. -/
example : completion exState (fun _ => (1 : Int))
    = completion exState exTab.bt + dot (fun i => (1 : Int) - exTab.bt i) exState.Y := by
  decide

end Swarm
