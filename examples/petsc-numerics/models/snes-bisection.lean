/-
Formal model of the step-selection / acceptance rule of

  static PetscErrorCode SNESLineSearchApply_Bisection(SNESLineSearch linesearch)
  src/snes/linesearch/impls/bisection/linesearchbisection.c, lines 4-186

Model conventions (see the report for the full list of omissions):

* every scalar of the C code is modelled as an `Int`: `PetscReal` values
  (`lambda`, `lambda_left`, `lambda_right`, `lambda_old`, `ynorm`, `atol`,
  `ltol`, `it`, `max_it`) and the real part of the `PetscScalar` directional
  derivatives `fty`, `fty_left` (C lines 58, 130 take `PetscRealPart`);
* vector work (`SNESLineSearchGetVecs`, `VecWAXPY`, `VecDot`/`vidirderiv`,
  `viproject`, `snesfunc`, norms, monitors, `SNESLineSearchPreCheck` /
  `PostCheck`) is abstracted away: `fty_left`, `fty` are just numbers;
* `0.5 * (lambda_left + lambda_right)` (C line 141) is modelled as the integer
  division `(lambda_left + lambda_right) / 2`; it agrees with the C midpoint on
  every instance used below;
* the Inf/NaN guards (C lines 58, 72) and the relative-tolerance test
  (C line 98, which divides by `PetscAbsScalar(fty_initial)`) are omitted.
-/
namespace Swarm

/-- Absolute value on `Int`, written out so that closed instances reduce by
`decide`. -/
def iabs (x : Int) : Int := if x < 0 then -x else x

/-- Acceptance test of C line 58, `PetscRealPart(fty_left * fty) > 0.0`, with
the `PetscIsInfOrNanScalar fty` guard factored out.  When it holds the full
step `lambda` is kept (C lines 59-64); otherwise the bisection loop of
C lines 65-168 is entered. -/
def acceptsFullStep (ftyLeft fty : Int) : Bool := decide (0 < ftyLeft * fty)

/-- Acceptance test of C line 88, `PetscAbsScalar(fty) <= atol * ynorm`
(non-strict `<=`). -/
def absTolOk (atol ynorm fty : Int) : Bool := decide (iabs fty ≤ atol * ynorm)

/-- Acceptance test of C line 119, `PetscAbsReal(lambda - lambda_old) < ltol`
(strict `<`). -/
def stepTolOk (lambda lambdaOld ltol : Int) : Bool :=
  decide (iabs (lambda - lambdaOld) < ltol)

/-- Failure test of C line 108, `it > max_it` (strict `>`). -/
def iterLimitExceeded (it maxIt : Int) : Bool := decide (it > maxIt)

/-- Scalar output of one pass of the bisection loop: the contracted bracket
(`left` = `lambda_left`, `right` = `lambda_right`) and the new trial step
`next` (= `lambda` after C line 141). -/
structure Bisect where
  left : Int
  right : Int
  next : Int

/-- One pass of the loop body of C lines 128-141.  `it` is the loop counter
(`it = 0` is the 0th iteration, C line 129, where no contraction happens); the
direction test is C line 130, `PetscRealPart(fty * fty_left) <= 0.0`, whose
`then`-branch moves the *right* endpoint (C line 131) and whose `else`-branch
moves the left endpoint and refreshes `fty_left` (C lines 132-136).  The new
step is C line 141, `lambda = 0.5 * (lambda_left + lambda_right)`, computed
from the already contracted bracket. -/
def bisectStep (it : Int) (ftyLeft fty lambdaLeft lambda lambdaRight : Int) : Bisect :=
  if it = 0 then
    { left := lambdaLeft, right := lambdaRight, next := (lambdaLeft + lambdaRight) / 2 }
  else if fty * ftyLeft ≤ 0 then
    { left := lambdaLeft, right := lambda, next := (lambdaLeft + lambda) / 2 }
  else
    { left := lambda, right := lambdaRight, next := (lambda + lambdaRight) / 2 }

/-- The step stored back into the line search: on the accept-full-step fallback
of C line 59 the value `lambda` is unchanged (C line 172 stores it), on the
bisection branch it is the midpoint produced by C line 141. -/
def selectedLambda (fullStep : Bool) (lambda : Int) (b : Bisect) : Int :=
  if fullStep then lambda else b.next

/-- Boundary behaviour of the bisection step-selection rule, instantiated on the
run `lambda_left = 0`, `lambda = lambda_right = 4` (C lines 31-32), `fty_left = 1`.

(a) C:58 — the full-step test is a *strict* sign test: a vanishing product
    `fty_left * fty = 0` is not accepted, control falls through to the
    bisection loop (C:65); only a genuinely positive product accepts (C:59).
(b) C:88 — the absolute-tolerance test is non-strict: equality accepts.
(c) C:119 — the step-change test is strict: equality keeps iterating.
(d) C:108 — the iteration test is `it > max_it`, so `it = max_it` is allowed.
(e) C:130 — the direction test is `<= 0`, so the equality case
    `fty * fty_left = 0` moves the *right* endpoint `lambda_right := lambda`
    exactly as a negative product does (and leaves `fty_left` untouched).
(f) C:129/141 — on the 0th iteration the bracket `[0, 4]` is not contracted and
    the trial step is the midpoint `2`; after the contraction of (e) the bracket
    is `[0, 2]` and the next trial step is `1`, strictly inside it and strictly
    below the current step `2`.
(g) C:59 vs C:141/172 — on the accept branch the returned step is the
    unchanged `lambda = 4`; on the bisection branch it is `1`. -/
theorem proposal :
    -- (a) equality boundary of the full-step test
    acceptsFullStep 1 0 = false ∧
    acceptsFullStep 1 (-3) = false ∧
    acceptsFullStep 1 3 = true ∧
    -- (b) non-strict absolute tolerance
    absTolOk 1 1 1 = true ∧
    absTolOk 1 1 3 = false ∧
    -- (c) strict step tolerance
    stepTolOk 1 2 1 = false ∧
    stepTolOk 2 4 1 = false ∧
    -- (d) iteration limit boundary
    iterLimitExceeded 1 1 = false ∧
    iterLimitExceeded 2 1 = true ∧
    -- (e) equality boundary of the direction test
    (bisectStep 1 1 0 0 2 4).left = 0 ∧
    (bisectStep 1 1 0 0 2 4).right = 2 ∧
    (bisectStep 1 1 0 0 2 4).right = (bisectStep 1 1 (-3) 0 2 4).right ∧
    -- (f) midpoint updates, C:129 and C:141
    (bisectStep 0 1 3 0 2 4).left = 0 ∧
    (bisectStep 0 1 3 0 2 4).right = 4 ∧
    (bisectStep 0 1 3 0 2 4).next = 2 ∧
    (bisectStep 1 1 (-3) 0 2 4).next = 1 ∧
    (bisectStep 1 1 (-3) 0 2 4).next < 2 ∧
    -- (g) accepted step on either branch
    selectedLambda true 4 (bisectStep 1 1 (-3) 0 2 4) = 4 ∧
    selectedLambda false 4 (bisectStep 1 1 (-3) 0 2 4) = 1 := by
  decide

end Swarm
