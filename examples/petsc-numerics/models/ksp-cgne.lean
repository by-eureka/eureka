/-
Swarm proposal (ksp-cgne): the residual / search-direction orthogonality
invariant of the CGNE recurrence in `KSPSolve_CGNE` (cgne.c lines 41-170).

Model.  `Vec n := Fin n → Rat` (exact arithmetic, no floating point).  The CGNE
inner product is left abstract as `dot : Vec n → Vec n → Rat` together with the
two structural facts the C code relies on: symmetry (`hsym`; the code forms
`beta = Z'R` at line 107 but the denominator at line 134 as `dpi = P'Z` where
`Z` at that point is `A'*(A*P)` from lines 132-133) and linearity in the first
slot (`hsub`, `hsmul`, for the updates at lines 138-139).  `K : Vec n → Vec n`
stands for one application of the normal matrix, `K p = A'*(A*p)`, so line 136
is `a = beta / dpi` and line 139 is `r <- r - a*(K p)`.

Claim (`Swarm.proposal`, first step).  With `p = z` (lines 121-122),
`beta = <z,r>` (line 107) and `dpi = <z, K z>` (lines 133-134), setting
`a = beta/dpi` (line 136) makes the updated residual orthogonal to the search
direction: `<r - a*(K z), z> = 0`, provided `dpi != 0`.

Claim (`Swarm.proposal_step`, both branches).  The same computation covers the
`i > 0` branch (lines 123-130, `p <- z + b*p_old`, `b = beta/betaold`): it only
needs the CG relation `<r,p> = <z,r>`, which holds at `i = 0` because `p = z`,
and at `i > 0` because `<r, p_old> = 0` is the invariant carried over from the
previous iteration.  So the search direction of either branch is orthogonal to
the new residual.

Omitted solver operations: preconditioner applications (lines 83-87, 141-146,
159-164), the matrix-vector products `A`, `A'` (lines 74-78, 132-133), the
`KSPCheckDot` calls (lines 108, 135; they test for NaN/Inf, not for zero),
eigenvalue recurrences (127, 137), norms and the convergence tests (89-101,
140-157), and loop bookkeeping.  The `beta == 0.0` early exit (109-112) and the
indefinite-preconditioner exit (114-117) are outside the model; the
`p = z` / `p <- z + b*p` branching itself is what `proposal_step`'s hypothesis
`hcg` records.
-/
import Init.Data.Rat.Lemmas

namespace Swarm

/-- Finite vectors over `Rat` (exact arithmetic; no floating point). -/
abbrev Vec (n : Nat) := Fin n → Rat

/-- Pointwise difference (`r <- r - a z`, cgne.c line 139). -/
def vsub {n : Nat} (u w : Vec n) : Vec n := fun i => u i - w i

/-- Pointwise scalar multiple (`x <- x + a p`, cgne.c line 138). -/
def smul {n : Nat} (c : Rat) (u : Vec n) : Vec n := fun i => c * u i

/-- CGNE first-step invariant: the residual updated at line 139,
`r <- r - a*(K z)` with `a = beta/dpi` (lines 136, 139), is orthogonal to the
first search direction `p = z` (lines 121-122), where `K z = A'*(A*z)` is the
vector built in lines 132-133 and `dpi = <z, K z>` is line 134. -/
theorem proposal {n : Nat}
    (dot : Vec n → Vec n → Rat) (K : Vec n → Vec n)
    (hsym : ∀ u v, dot u v = dot v u)
    (hsub : ∀ (u w v : Vec n), dot (vsub u w) v = dot u v - dot w v)
    (hsmul : ∀ (c : Rat) (u v : Vec n), dot (smul c u) v = c * dot u v)
    (z r : Vec n) (hdp : dot z (K z) ≠ 0) :
    dot (vsub r (smul (dot z r / dot z (K z)) (K z))) z = 0 := by
  rw [hsub, hsmul, hsym (K z) z, hsym r z, Rat.div_def, Rat.mul_assoc,
    Rat.inv_mul_cancel (dot z (K z)) hdp, Rat.mul_one, Rat.sub_self]

/-- CGNE invariant for an arbitrary search direction `p`: if the CG relation
`<r,p> = <z,r>` holds (true for `p = z` at the first step, line 121, and for
`p = z + b*p_old` at lines 124-129 because the previous residual is orthogonal
to `p_old`), then the update of line 139 leaves the new residual orthogonal to
`p`.  This covers both branches of the `if (!i)` test at lines 120-130. -/
theorem proposal_step {n : Nat}
    (dot : Vec n → Vec n → Rat) (K : Vec n → Vec n)
    (hsym : ∀ u v, dot u v = dot v u)
    (hsub : ∀ (u w v : Vec n), dot (vsub u w) v = dot u v - dot w v)
    (hsmul : ∀ (c : Rat) (u v : Vec n), dot (smul c u) v = c * dot u v)
    (z r p : Vec n) (hcg : dot r p = dot z r) (hdp : dot p (K p) ≠ 0) :
    dot (vsub r (smul (dot z r / dot p (K p)) (K p))) p = 0 := by
  rw [hsub, hsmul, hsym (K p) p, hcg, Rat.div_def, Rat.mul_assoc,
    Rat.inv_mul_cancel (dot p (K p)) hdp, Rat.mul_one, Rat.sub_self]

end Swarm
