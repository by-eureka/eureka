/-
  Model of the recurrences of `KSPSolve_GROPPCG`
  (`src/ksp/ksp/impls/cg/groppcg/groppcg.c`, lines 23-138).

  Carrier: 2-dimensional integer vectors (`Int` keeps the model core-Lean only;
  nothing below uses the ring structure beyond commutativity, and no rounding).

  * `Vec`      : a stand-in for `Vec` (work vectors `r, p, s, S, z, Z`).
  * `LinMap`   : a linear operator, standing for `KSP_MatMult` (A) / `KSP_PCApply` (B).
                 Linearity is a hypothesis (field), exactly as in the solver, where
                 `Amat`/`Pmat` are fixed linear operators.
  * `State`    : the four vectors carried across one iteration of the do-loop.
  * `step`     : one iteration, in the order of the C code lines 91-132.

  Main claim `Swarm.proposal`: the two "implicit" recursions
     z <- z - alpha*B*s      (line 98, avoids a fresh PCApply of the new residual)
     s <- A*z + beta*s       (line 132, avoids a fresh MatMult of the new direction)
  preserve the exact-arithmetic invariants  z = B r  and  s = A p.
-/

namespace Swarm

/-- A 2-dimensional vector of integers (stand-in for a PETSc `Vec`). -/
structure Vec where
  x : Int
  y : Int
  deriving DecidableEq, Repr

namespace Vec

/-- Vector addition. -/
def add (u v : Vec) : Vec := ⟨u.x + v.x, u.y + v.y⟩

/-- Scalar-vector multiplication. -/
def smul (c : Int) (v : Vec) : Vec := ⟨c * v.x, c * v.y⟩

/-- Euclidean inner product, as used by `VecDot` (lines 53, 56, 88, 93, 105, 115). -/
def dot (u v : Vec) : Int := u.x * v.x + u.y * v.y

/-- Squared 2-norm, as used by `VecNorm` (lines 61, 65, 101, 103, 111, 113). -/
def normSq (v : Vec) : Int := dot v v

end Vec

/-- A linear operator: `KSP_MatMult` with `Amat` (operator `A`) or
`KSP_PCApply` with `Pmat` (preconditioner `B`).  Linearity is assumed. -/
structure LinMap where
  f : Vec → Vec
  map_add : ∀ u v : Vec, f (Vec.add u v) = Vec.add (f u) (f v)
  map_smul : ∀ (c : Int) (v : Vec), f (Vec.smul c v) = Vec.smul c (f v)

/-- The vectors alive during one iteration of the `do` loop. -/
structure State where
  /-- `r = ksp->work[0]`, residual (lines 45-48, 97). -/
  r : Vec
  /-- `z = ksp->work[4]`, preconditioned residual (lines 51, 98). -/
  z : Vec
  /-- `p = ksp->work[1]`, search direction (lines 52, 131). -/
  p : Vec
  /-- `s = ksp->work[2]`, `A*p` (lines 55, 132). -/
  s : Vec

/-- One Gropp-PCG iteration, mirroring the update order of the C code.

`z'` is computed once and reused, following line 98 (`z <- z - alpha*S`, with
`S <- B s` from line 91); line 131 then sets `p <- z + beta*p` and line 132 sets
`s <- Z + beta*s`, where `Z <- A z` (line 108) is `A` applied to the *new* `z`. -/
def step (A B : LinMap) (alpha beta : Int) (st : State) : State :=
  let z' := Vec.add st.z (Vec.smul (-alpha) (B.f st.s))          -- lines 91, 98
  { r := Vec.add st.r (Vec.smul (-alpha) st.s)                   -- line 97
    z := z'                                                      -- line 98
    p := Vec.add z' (Vec.smul beta st.p)                         -- line 131
    s := Vec.add (A.f z') (Vec.smul beta st.s) }                 -- lines 108, 132

/-- Invariant half 1: `z = B r` is preserved (`z` is the preconditioned residual). -/
theorem step_z (A B : LinMap) (alpha beta : Int) (st : State)
    (hz : st.z = B.f st.r) :
    (step A B alpha beta st).z = B.f (step A B alpha beta st).r := by
  simp only [step]
  rw [LinMap.map_add, LinMap.map_smul, ← hz]

/-- Invariant half 2: `s = A p` is preserved (`s` is the matrix applied to the
search direction, so `VecDot p s` in line 88 really is `p' A p`). -/
theorem step_s (A B : LinMap) (alpha beta : Int) (st : State)
    (hs : st.s = A.f st.p) :
    (step A B alpha beta st).s = A.f (step A B alpha beta st).p := by
  simp only [step]
  simp only [LinMap.map_add, LinMap.map_smul, hs]

/-- **Main claim.**  In exact arithmetic the recursions of lines 91-98 and
108-132 keep both implicit quantities exact: the updated `z` equals `B` applied to
the updated residual `r`, and the updated `s` equals `A` applied to the updated
search direction `p`.  Hence `gammaNew = VecDot r z` (line 105) is the true
preconditioned residual norm squared and `t = VecDot p s` (line 88) is `p' A p`,
without recomputing `B r` or `A p`. -/
theorem proposal (A B : LinMap) (alpha beta : Int) (st : State)
    (hz : st.z = B.f st.r) (hs : st.s = A.f st.p) :
    (step A B alpha beta st).z = B.f (step A B alpha beta st).r ∧
    (step A B alpha beta st).s = A.f (step A B alpha beta st).p :=
  ⟨step_z A B alpha beta st hz, step_s A B alpha beta st hs⟩

/-! ### Norm-branch witness (lines 58-76 vs 117-122)

Finite witness separating the three norm branches on the same iterate: take the
residual `r = (1,1)` and the preconditioned residual `z = (1,-1)` (this is
`z = B r` for the diagonal preconditioner `B = diag(1,-1)`, i.e. an indefinite
preconditioner).  Then

* `KSP_NORM_NATURAL`      : `gamma = r'z = 0`, so `dp = sqrt|gamma| = 0`;
* `KSP_NORM_UNPRECONDITIONED`: `dp^2 = r'r = 2`;
* `KSP_NORM_PRECONDITIONED`  : `dp^2 = z'z = 2`.

So the natural-norm branch reports a *zero* residual norm while `r != 0`, and the
convergence test of lines 80/126 sees `dp = 0`; the two other branches see `2`. -/

/-- Residual of the witness point. -/
def rW : Vec := ⟨1, 1⟩

/-- Preconditioned residual of the witness point (`z = B r`, `B = diag(1,-1)`). -/
def zW : Vec := ⟨1, -1⟩

/-- The witness: the natural branch sees `gamma = 0` (hence `dp = 0`) while the
preconditioned and unpreconditioned branches see squared norm `2`. -/
theorem norm_branch_witness :
    Vec.dot rW zW = 0 ∧ Vec.normSq rW = 2 ∧ Vec.normSq zW = 2 ∧ rW ≠ zW := by
  decide

end Swarm
