/-
  Swarm model of one PIPEBCGS inner step.

  Source: src/ksp/ksp/impls/bcgs/pipebcgs/pipebcgs.c, KSPSolve_PIPEBCGS
  (commit 6a416413e7b2a40f0a13d928bcbb657bfe50a5b0, lines 15-198).

  The step modelled here is the "y / omega" block of the main loop:

    L104  VecWAXPY(Q, -alpha, S, R)     q  <- r - alpha s
    L106  VecWAXPY(Y, -alpha, Z, W)     y  <- w - alpha z
    L108  VecDotBegin(Q, Y, &d1)        d1 <- (q,y)
    L109  VecDotBegin(Y, Y, &d2)        d2 <- (y,y)
    L118  if (d2 == 0.0) { ... }        degenerate branch (breakdown / exact solve)
    L135  omega = d1 / d2               omega <- (q'y)/(y'y)
    L137  VecWAXPY(R, -omega, Y, Q)     r  <- q - omega y

  Model choices (see the report):
  * vectors are `Fin 2 -> Int` (2 coordinates, exact integer arithmetic), and `dot` is
    the Euclidean inner product, i.e. `VecDot`;
  * the division at L135 is *not* modelled: instead of `r' = q - (d1/d2) y` we model
    the cleared-denominator (scaled) residual `d2 * r' = d2 q - d1 y`.  This keeps the
    model in `Int` (no division) and still carries the exact vector identity that the
    C code produces;
  * the preconditioner `K` is taken to be the identity and `A` is not modelled, so
    `alpha` is an abstract integer parameter; `beta`, the `VecAXPBYPCZ` updates of
    L99-L102, the residual replacement of L169-L181 and the norms/iteration control
    are all omitted.
-/

namespace Swarm

/-- Euclidean dot product on two coordinates (model of `VecDot`, e.g. C lines 108-109). -/
def dot (x y : Fin 2 → Int) : Int := x 0 * y 0 + x 1 * y 1

/-- Coordinate constructor, so that concrete inputs can be written down. -/
def vec (a b : Int) : Fin 2 → Int := fun i => if (i : Nat) = 0 then a else b

/-- C line 104: `q <- r - alpha s`. -/
def mkq (r s : Fin 2 → Int) (alpha : Int) : Fin 2 → Int := fun i => r i - alpha * s i

/-- C line 106: `y <- w - alpha z`. -/
def mky (w z : Fin 2 → Int) (alpha : Int) : Fin 2 → Int := fun i => w i - alpha * z i

/-- Cleared-denominator residual of C lines 135/137:
`mkr q y = d2 * (q - (d1/d2) y) = d2 q - d1 y`, with `d1 = q·y` and `d2 = y·y`. -/
def mkr (q y : Fin 2 → Int) : Fin 2 → Int := fun i => dot y y * q i - dot q y * y i

/-- `dot` is symmetric. -/
theorem dot_comm (x y : Fin 2 → Int) : dot x y = dot y x := by
  simp [dot, Int.mul_comm]

/-- `dot` is additive in its first argument. -/
theorem dot_sub (x z y : Fin 2 → Int) :
    dot (fun i => x i - z i) y = dot x y - dot z y := by
  simp only [dot, Int.sub_mul]
  omega

/-- `dot` is homogeneous in its first argument. -/
theorem dot_smul (a : Int) (x y : Fin 2 → Int) :
    dot (fun i => a * x i) y = a * dot x y := by
  simp only [dot, Int.mul_comm, Int.mul_left_comm, Int.mul_add]

/-- Full bilinear expansion of `dot (a x - b y) (a x - b y)`, written with a doubled
cross term so that only `Int` commutativity/distributivity is needed. -/
theorem dot_quad (a b : Int) (x y : Fin 2 → Int) :
    dot (fun i => a * x i - b * y i) (fun i => a * x i - b * y i)
      = a * a * dot x x - (a * b * dot x y + a * b * dot x y) + b * b * dot y y := by
  simp only [dot, Int.mul_assoc, Int.mul_add, Int.mul_neg, Int.neg_add, Int.sub_eq_add_neg,
    Int.mul_comm, Int.mul_left_comm, Int.add_assoc, Int.add_comm, Int.add_left_comm]
  omega

/-- **Residual invariant of one PIPEBCGS inner step (orthogonality form).**

`r' = q - (d1/d2) y` with `omega = d1/d2` satisfies `(r', y) = 0`: the update at
C line 137 removes exactly the component of `q = r - alpha s` (L104) along
`y = w - alpha z` (L106), i.e. `omega` is the least-squares step minimising
`‖q - omega y‖`.  Written in cleared-denominator form, so it holds also in the
degenerate case `d2 = 0` (C line 118), where the C code does not form `omega`.

The second component is the Pythagoras identity: after the update the squared
residual is `‖q‖² - (q·y)²/(y·y)`, scaled by `d2²`. -/
theorem proposal (q y : Fin 2 → Int) :
    dot (mkr q y) y = 0 ∧
    dot (mkr q y) (mkr q y)
      = dot y y * (dot y y * dot q q - dot q y * dot q y) := by
  have h1 : dot (mkr q y) y = 0 := by
    unfold mkr
    rw [dot_sub, dot_smul, dot_smul]
    rw [Int.mul_comm (dot q y) (dot y y)]
    omega
  refine ⟨h1, ?_⟩
  unfold mkr
  rw [dot_quad]
  simp only [Int.mul_assoc, Int.mul_add, Int.neg_add, Int.sub_eq_add_neg,
    Int.mul_comm, Int.mul_left_comm, Int.add_comm]
  rw [Int.neg_mul (dot q y * dot q y) (dot y y), Int.mul_assoc]
  omega

/-- Concrete witness separating the two branches at C line 118 on finite inputs.
`q = (1,1)`, `y = (1,0)`: `d2 = (y,y) = 1 ≠ 0`, `d1 = (q,y) = 1`, so the C code forms
`omega = 1`.  `q = (1,1)`, `y = (0,0)`: `d2 = 0`, so C never divides but takes the
early-exit / breakdown branch, while the cleared-denominator model still yields
`mkr q y = 0`. -/
theorem branch_witness :
    dot (vec 1 1) (vec 1 0) = 1 ∧ dot (vec 1 0) (vec 1 0) = 1 ∧
    dot (vec 1 1) (vec 0 0) = 0 ∧ dot (vec 0 0) (vec 0 0) = 0 ∧
    mkr (vec 1 1) (vec 0 0) 0 = 0 ∧ mkr (vec 1 1) (vec 0 0) 1 = 0 := by
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_⟩ <;> decide

end Swarm
