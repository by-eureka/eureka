/-
  A short Lean model of the inner loop of `KSPSolve_GCR_cycle`
  (`src/ksp/ksp/impls/gcr/gcr.c`, lines 38-57).

  Correspondence with the C code (all line numbers refer to `gcr.c`):

  * line 43 `KSP_PCApply(ksp, r, s)`     -> `s = B⁻¹ r`; abstracted away, `s` is a
    free vector of the model, only its relation `v = A s` (line 44) matters.
  * line 44 `KSP_MatMult(ksp, A, s, v)`  -> `v = A s`; abstracted away, the model
    takes `v` as given.
  * lines 46-49 `VecMDot`/`VecMAXPY` orthogonalising `v` and `s` against the
    stored directions `ctx->VV`, `ctx->SS`: *omitted*.  The model is a single
    step `k` of the loop, after that orthogonalisation has been performed (the
    model's `v` is the already-orthogonalised direction).
  * line 51 `VecDotNorm2(r, v, &r_dot_v, &nrm)` -> `r_dot_v = r·v`,
    `nrm = ‖v‖² = v·v`.
  * line 52 `nrm = PetscSqrtReal(nrm)`   -> `‖v‖`; not modelled, see below.
  * line 53 `r_dot_v = r_dot_v / nrm`    -> `(r·v)/‖v‖`.
  * lines 54-55 `VecScale(v, 1/nrm)`, `VecScale(s, 1/nrm)` -> `v/‖v‖`, `s/‖v‖`.
  * line 56 `VecAXPY(x, r_dot_v, s)`     -> `x := x + c • s`.
  * line 57 `VecAXPY(r, -r_dot_v, v)`    -> `r := r - c • v`.

  With `c = (r·v)/(v·v)` (lines 52-55 combine: `((r·v)/‖v‖) • (v/‖v‖)
  = ((r·v)/(v·v)) • v`), lines 56-57 are exactly

      x := x + ((r·v)/(v·v)) • s,     r := r - ((r·v)/(v·v)) • v,

  and multiplying by the nonzero factor `v·v` gives the division-free integer
  recurrences modelled below:

      x' := (v·v) • x + (r·v) • s,    r' := (v·v) • r + (-(r·v)) • v.

  `gcrResidual` is the second one, and `proposal` proves its defining
  invariant: the updated residual is orthogonal to the search direction `v`
  (exact line minimisation of `‖r‖` along `v`, i.e. the Galerkin condition
  which makes the stored direction reusable at line 46 with zero coefficient).
  The factor `v·v` removed by the normalisation is invisible to orthogonality,
  so this is a faithful transcription of the arithmetic of lines 51-57; the
  square root of line 52 and the divisions of lines 53-55 are exactly what the
  scaling removes.  `Int` keeps every computation exact and kernel-reducible
  (this project imports no Mathlib, so no `ring`/`norm_num`; core Lean has no
  `Real.sqrt`, and `Rat` division does not reduce under `decide`).

  Not modelled: the preconditioner `B`, the operator `A`, the Arnoldi storage
  and orthogonalisation of lines 46-49, the `ctx->modifypc` hook of line 41,
  the residual-norm monitoring and check-norm branch of lines 58-61 (where
  `norm_r` keeps its dummy value `0.0`), the bookkeeping of lines 63-67, the
  convergence test of lines 69-72, the `max_it` break of lines 74-77 and
  `ctx->n_restarts` of line 79.  Vectors are 2-dimensional over `Int`.
-/

namespace Swarm

/-- A 2-dimensional vector over the integers: an exact finite stand-in for a
PETSc `Vec` (the `v`, `s`, `r`, `x` of the code). -/
structure V2 where
  x : Int
  y : Int
deriving DecidableEq

namespace V2

/-- Vector sum. -/
def add (a b : V2) : V2 := ⟨a.x + b.x, a.y + b.y⟩

/-- Euclidean inner product: the `VecDot`/`VecMDot` of lines 46 and 51. -/
def dot (a b : V2) : Int := a.x * b.x + a.y * b.y

/-- Scalar multiple: the `VecScale` of lines 54-55 and the `VecAXPY` of 56-57. -/
def smul (c : Int) (a : V2) : V2 := ⟨c * a.x, c * a.y⟩

/-- The zero vector. -/
def zero : V2 := ⟨0, 0⟩

end V2

open V2

/-- Residual recurrence of line 57 cleared of the divisions of lines 52-55:
`r' = (v·v) • r + (-(r·v)) • v`, which is `v·v` times the `r - c • v` of
line 57. -/
def gcrResidual (r v : V2) : V2 := V2.add (V2.smul (V2.dot v v) r) (V2.smul (-(V2.dot r v)) v)

/-- Solution recurrence of line 56 cleared of the divisions in the same way:
`x' = (v·v) • x + (r·v) • s`, i.e. `v·v` times `x + c • s`, where `s` is the
preconditioned direction of line 43 with `v = A s` (line 44). -/
def gcrSolution (x s r v : V2) : V2 := V2.add (V2.smul (V2.dot v v) x) (V2.smul (V2.dot r v) s)

/-- `dot` is additive in its first argument (bilinearity of the inner product,
the algebra behind `VecMDot`/`VecMAXPY`). -/
theorem dot_add (a b c : V2) : V2.dot (V2.add a b) c = V2.dot a c + V2.dot b c := by
  simp [V2.add, V2.dot, Int.add_mul, Int.add_assoc, Int.add_left_comm]

/-- `dot` is homogeneous in its first argument: `(c • a)·b = c * (a·b)`. -/
theorem dot_smul (c : Int) (a b : V2) : V2.dot (V2.smul c a) b = c * V2.dot a b := by
  simp [V2.smul, V2.dot, Int.mul_add, Int.mul_comm, Int.mul_left_comm]

/-- **Main claim.**  The GCR residual update (line 57 together with the
normalisation of lines 52-55) puts the new residual in the orthogonal
complement of the search direction `v`: the step is exactly the line
minimisation of `‖r‖` along `v`, equivalently the Galerkin condition
`r_new ⟂ v` that makes the stored direction reusable in the next `VecMDot`
(line 46) with a zero coefficient.  The scale factor `v·v` that the
normalisation divides out is invisible to orthogonality, so the division-free
recurrence carries the same information. -/
theorem proposal (r v : V2) : V2.dot (gcrResidual r v) v = 0 := by
  simp [gcrResidual, dot_add, dot_smul, Int.neg_mul, Int.mul_comm, Int.add_right_neg]

/-- Witness, one branch: when the residual is already orthogonal to `v`
(`r_dot_v = 0` at line 53) the code adds nothing to `x` and subtracts nothing
from `r`; the model records this as `r' = (v·v) • r`, a positive rescaling, so
no progress is made along `v`.  Here `r = (1,-1)`, `v = (1,1)`, `v·v = 2`. -/
theorem proposal_witness_stagnation : gcrResidual ⟨1, -1⟩ ⟨1, 1⟩ = ⟨2, -2⟩ := by decide

/-- Witness, the other branch: when `r` is parallel to `v` (so `r·v = v·v`),
line 57 annihilates the residual exactly, and the model gives `r' = 0`.
Together with `proposal_witness_stagnation` this distinguishes the two
behaviours of the same recurrence on finite inputs. -/
theorem proposal_witness_termination : gcrResidual ⟨1, 1⟩ ⟨1, 1⟩ = V2.zero := by decide

/-- A non-vacuous branch: for `r = (2,0)`, `v = (1,1)` the coefficients agree
(`r·v = v·v = 2`), line 57 leaves the *nonzero* residual `(2,-2)`, and
`proposal` says it is orthogonal to `v`: the invariant is not vacuous. -/
theorem proposal_witness_nonzero : gcrResidual ⟨2, 0⟩ ⟨1, 1⟩ = ⟨2, -2⟩ := by decide

end Swarm
