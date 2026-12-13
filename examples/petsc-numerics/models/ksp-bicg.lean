/-
  Swarm task ksp-bicg: scalar model of the BiCG inner loop of
  src/ksp/ksp/impls/bicg/bicg.c (source.txt lines 10-108).

  Model: vectors are replaced by integers (the 1 x 1 / scalar shadow of the
  algorithm), the operator `A` is an additive and ℤ-homogeneous map
  `L : Int → Int`, and inner products are multiplication.  The two AXPYs
  `VecAXPY(X, a, Pr)` (bicg.c:78) and `VecAXPY(Rr, ma = -a, Zr)` (bicg.c:79-80)
  are modelled by `stepX` and `stepR` below, in that order.
-/

namespace Swarm

/-- `x <- x + a p`  (bicg.c:78, `VecAXPY(X, a, Pr)`). -/
def stepX (a p x : Int) : Int := x + a * p

/-- `r <- r - a (A p)`  (bicg.c:79-80, `ma = -a; VecAXPY(Rr, ma, Zr)` with
`Zr = A p` from bicg.c:73). -/
def stepR (L : Int → Int) (a p r : Int) : Int := r - a * L p

/-- Residual/x consistency invariant: `r = b - A x`.  This is exactly the
initial state after bicg.c:30-35 (or the `guess_zero` copy at bicg.c:34). -/
def Inv (L : Int → Int) (b x r : Int) : Prop := r = b - L x

/-- Key claim: one BiCG inner-loop iteration preserves `r = b - A x`,
because `A` is linear.  This is the invariant that ties the residual update
(bicg.c:79-80) to the solution update (bicg.c:78). -/
theorem proposal (L : Int → Int)
    (hadd : ∀ u v, L (u + v) = L u + L v)
    (hsmul : ∀ a u, L (a * u) = a * L u)
    {b x r : Int} (hinv : Inv L b x r) (a p : Int) :
    Inv L b (stepX a p x) (stepR L a p r) := by
  unfold Inv stepX stepR at *
  rw [hinv, hadd x (a * p), hsmul a p, Int.sub_sub]

/-- Run the inner loop over a finite list of (step size, search direction)
pairs, in the same order as the C code. -/
def run (L : Int → Int) : List (Int × Int) → Int × Int → Int × Int
  | [], s => s
  | (a, p) :: t, s => run L t (stepX a p s.1, stepR L a p s.2)

/-- After any finite number of BiCG iterations the residual is still
`b - A x`; hence the accumulated search directions satisfy
`r_k = b - A x_k = b - A x_0 - Σ a_i A p_i`. -/
theorem run_invariant (L : Int → Int)
    (hadd : ∀ u v, L (u + v) = L u + L v)
    (hsmul : ∀ a u, L (a * u) = a * L u)
    (b : Int) :
    ∀ (l : List (Int × Int)) (x r : Int),
      Inv L b x r → Inv L b (run L l (x, r)).1 (run L l (x, r)).2
  | [], _x, _r, h => h
  | (a, p) :: t, _x, _r, h =>
      run_invariant L hadd hsmul b t (stepX a p _x) (stepR L a p _r)
        (proposal L hadd hsmul h a p)

/-- Finite witness: with `A = identity`, `b = 5`, `x = 0`, `r = 5` and the
first step `a = 1`, `p = 5` (the `i = 0` branch `p <- z`, bicg.c:64), the
solution becomes the exact solution and the residual vanishes; the invariant
`r = b - A x` holds with both sides zero. -/
theorem witness_identity_step :
    stepX 1 5 0 = 5 ∧ stepR (fun z => z) 1 5 5 = 0 ∧
      stepR (fun z => z) 1 5 5 = 5 - (fun z => z) (stepX 1 5 0) := by
  refine ⟨rfl, rfl, rfl⟩

/-- Finite witness for the `i = 0` branch: the first search direction is
`p = z` (bicg.c:64, `VecCopy(Zr, Pr)`), whereas at `i > 0` it is
`p = z + (beta / betaold) p_prev` (bicg.c:67-68).  With `z = 3`, `p_prev = 1`,
`beta = 6`, `betaold = 2` the two branches give different directions. -/
theorem witness_branch_split :
    (3 : Int) = 3 ∧ 3 + (6 / 2) * 1 = 6 ∧ (6 / 2) * 1 = 3 := by
  refine ⟨rfl, rfl, rfl⟩

end Swarm
