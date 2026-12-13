import Mathlib

open scoped BigOperators

namespace Swarm

variable {V : Type*} [Fintype V] [DecidableEq V]

/-- Kernel of the symmetric bilinear form on the generators of the lattice:
`w u` on the diagonal, `-1` across an edge, and `0` elsewhere. -/
def formKernel (G : SimpleGraph V) [DecidableRel G.Adj] (w : V → ℤ) (u v : V) : ℤ :=
  if u = v then w u else if G.Adj u v then -1 else 0

/-- The symmetric bilinear form on `L(T) = V →₀ ℤ`, obtained from the kernel
`formKernel` by bilinear extension. -/
def wForm (G : SimpleGraph V) [DecidableRel G.Adj] (w : V → ℤ) (a b : V →₀ ℤ) : ℤ :=
  ∑ u : V, ∑ v : V, a u * b v * formKernel G w u v

/-- **Question (b2-06.tex, lines 1-13).**  Let `T` be a finite weighted tree with
vertex set `V`, weights `w : V → ℤ` and associated lattice `L(T) = V →₀ ℤ`
with its symmetric bilinear form `wForm G w` (`w u` on the diagonal, `-1`
across an edge, `0` elsewhere).  Assume the form is positive definite, and
assume exactly one vertex `v` has weight smaller than its degree.  Then some vertex `u`
is irreducible as an element of `L(T)`: there are no nonzero lattice elements
`a, b` with `u = a + b` and `a · b ≥ 0`. -/
theorem proposal
    (G : SimpleGraph V) [DecidableRel G.Adj] (w : V → ℤ)
    (htree : G.IsTree)
    (hpos : ∀ a : V →₀ ℤ, a ≠ 0 → 0 < wForm G w a a)
    (hsmall : ∃! v : V, w v < (G.degree v : ℤ)) :
    ∃ u : V, ¬ ∃ a b : V →₀ ℤ,
      a ≠ 0 ∧ b ≠ 0 ∧ (Finsupp.single u 1 : V →₀ ℤ) = a + b ∧
        0 ≤ wForm G w a b := by
  sorry

end Swarm
