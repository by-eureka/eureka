/-
  Numerical model of `SNESLineSearchApply_None`
  (src/snes/linesearch/impls/none/linesearchnone.c, lines 4-53 of the pinned revision
  6a416413e7b2a40f0a13d928bcbb657bfe50a5b0).

  The "none" line search performs no step selection and no decrease test: it accepts
  unconditionally, applies the single update

    W <- X - lambda * Y           (VecWAXPY(W, -lambda, Y, X), C:23)

  with `lambda = linesearch->damping` (C:14-15), and, if the post-check reports
  `changed_y` but not `changed_w`, recomputes the very same update (C:28-29).  The
  function is re-evaluated only under the guard `norms || iter < max_its - 1` (C:32),
  which is an equality boundary: at `iter = max_its - 1` with `norms` unset the
  evaluation is skipped.  Finally `W` is copied into `X` (C:51).

  This file models the arithmetic componentwise over `Rat` (a rational stand-in for
  `PetscReal`); a `Vec` is a component function `Nat -> Rat`.  Nothing here models
  `viproject` (C:24, C:30), the `snesfunc` evaluation (C:33), the norms (C:38-47), or
  the domain-error check (C:35).
-/

namespace Swarm

/-- A `Vec` of the model: its components, indexed by `Nat`. -/
abbrev Vec : Type := Nat → Rat

/-- `VecWAXPY(W, -lambda, Y, X)` (C:23, re-executed verbatim at C:29):
`W <- X + (-lambda) * Y = X - lambda * Y`, componentwise.  Note that the result does
not depend on the incoming contents of `W`. -/
def waxpy (lam : Rat) (x y : Vec) : Vec := fun i => x i - lam * y i

/-- The post-check fallback predicate `changed_y && !changed_w` (C:28-29). -/
def redoUpdate (changed_y changed_w : Bool) : Bool := changed_y && !changed_w

/-- The iterate actually copied into `X` at C:51, given the iterate `post` that the
post-check (C:27) left in `W`.  `changed_w = false` together with `changed_y = true`
triggers the C:29 recomputation; otherwise `W` is copied as it stands. -/
def final (changed_y changed_w : Bool) (post : Vec) (lam : Rat) (x y : Vec) : Vec :=
  if redoUpdate changed_y changed_w then waxpy lam x y else post

/-- The function-evaluation / norm guard of C:32:
`linesearch->norms || snes->iter < snes->max_its - 1`.  `Nat` subtraction is truncated,
which agrees with C signed arithmetic here since `iter >= 0`. -/
def evaluate (norms : Bool) (iter maxIts : Nat) : Bool := norms || iter < maxIts - 1

/-- Acceptance flag: C:17 sets `SNES_LINESEARCH_SUCCEEDED` unconditionally, and no later
line compares `fnorm` (C:34) or any norm against a bound; the "none" line search always
accepts. -/
def accepts : Bool := true

/-- The C:32 guard is off exactly when `norms` is unset and `iter` has reached the last
iteration `max_its - 1`. -/
theorem evaluate_false_iff (iter maxIts : Nat) :
    evaluate false iter maxIts = false ↔ maxIts ≤ iter + 1 := by
  simp only [evaluate, Bool.false_or, decide_eq_false_iff_not]
  omega

/-- Model claim for `SNESLineSearchApply_None`, in three parts:

1. *Fallback (C:28-29).* When the post-check reports `changed_y` and not `changed_w`, the
   iterate copied into `X` is exactly the C:23 update `X - lambda * Y`; in particular the
   copy is independent of whatever the post-check left in `W`, and `changed_y` alone (with
   `changed_w` set) does not recompute the update.
2. *Zero-damping boundary.* With `lambda = 0` the accepted step is `X` itself: the "none"
   line search accepts a step that does not move the iterate.
3. *Evaluation-boundary (C:32).* At `iter = max_its - 1` (and for any later `iter`) the
   function evaluation is skipped unless `norms` is set; with `norms` set it always runs.

Also recorded: acceptance (C:17) is unconditional. -/
theorem proposal (lam : Rat) (x y post : Vec) (iter maxIts : Nat) :
    -- 1. fallback: the C:29 recomputation overwrites the post-check state of `W`
    final true false post lam x y = waxpy lam x y
    ∧ final true false post lam x y = (fun i => x i - lam * y i)
    -- (`changed_w` set => `W` is kept, so the post-check output survives)
    ∧ final true true post lam x y = post
    -- no re-update without `changed_y`
    ∧ final false false post lam x y = post
    -- 2. zero damping leaves `X` fixed, and is accepted
    ∧ waxpy 0 x y = x
    ∧ accepts = true
    -- 3. equality boundary of the C:32 guard
    ∧ evaluate false iter (iter + 1) = false
    ∧ evaluate true iter maxIts = true
    ∧ (evaluate false iter maxIts = false ↔ maxIts ≤ iter + 1) := by
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, evaluate_false_iff iter maxIts⟩
  · simp [final, redoUpdate]
  · rfl
  · simp [final, redoUpdate]
  · simp [final, redoUpdate]
  · funext i
    show x i - 0 * y i = x i
    rw [Rat.zero_mul, Rat.sub_eq_add_neg, Rat.neg_zero, Rat.add_zero]
  · simp [accepts]
  · simp [evaluate]
  · simp [evaluate]

end Swarm
