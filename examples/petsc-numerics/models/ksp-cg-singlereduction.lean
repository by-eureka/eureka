/-!
# Model of one iteration of `KSPSolve_CG_SingleReduction` (src/ksp/ksp/impls/cg/cg.c 361-528)

The C routine keeps three scalars of the "single reduction" scheme:

* `delta = z'*A*z` (line 411 / 432 / 497), with `z = B*r`;
* `beta  = z'*r`   (line 412 / 433 / 499);
* `dpi   = p'*w`   with `w = A*p` (line 466 at `i = 0`, line 469 at `i > 0`);
* `b     = beta/betaold` (line 456), and `p <- z + b*p` (line 461).

At `i > 0` the code *does not* compute `p'*A*p`; it uses the recurrence
`dpi = delta - beta*beta*dpiold/(betaold*betaold)` (line 469), i.e. with
`b = beta/betaold`

  `dpi = delta - b*b*dpiold`.

This file models that single scalar update exactly, in exact (integer) arithmetic.
The true value of the new `p'*(A*p)` is, by bilinearity of the inner product and
symmetry of `A` (`z'*(A*p) = p'*(A*z)`, written `c` below),

  `p_new'*(A*p_new) = delta + b*c + b*c + b*(b*dpiold)`.

`Swarm.proposal` shows that the two agree **provided** the standard CG invariant
holds: the new search direction is `A`-orthogonal to the old one, equivalently
`c = -(b*dpiold)` (this is what the code silently assumes at line 469).
`Swarm.witnessNoOrth` exhibits finite integer inputs on which that invariant fails
and the code's recurrence differs from the true value, and `Swarm.firstIteration`
shows that the `i = 0` branch (`b = 0`, lines 452-466) is the `b = 0` instance of
the same recurrence.
-/

namespace Swarm

/-- True `p_new'*(A*p_new)` after `p_new = z + b*p`, expanded by bilinearity and
symmetry of `A`; `c = p'*(A*z) = z'*(A*p)`, `delta = z'*(A*z)`, `dpiold = p'*(A*p)`. -/
def cgDpi (delta b c dpiold : Int) : Int :=
  delta + b * c + b * c + b * (b * dpiold)

/-- The scalar update actually performed by cg.c line 469,
`delta - beta*beta*dpiold/(betaold*betaold)` with `b = beta/betaold`. -/
def codeDpi (delta b dpiold : Int) : Int :=
  delta - b * b * dpiold

/-- Arithmetic core: `delta + 2b(-(b d)) + b(b d) = delta - b(b d)`. -/
theorem key (delta x : Int) : delta + -x + -x + x = delta + -x := by omega

/-- **Single-reduction recurrence.** If the new search direction is `A`-orthogonal
to the previous one, `p'*(A*z) = -(b * p'*(A*p))`, the code's update
`delta - b*b*dpiold` is exactly the true `p_new'*A*p_new`. -/
theorem proposal (delta b c dpiold : Int) (h : c = -(b * dpiold)) :
    cgDpi delta b c dpiold = codeDpi delta b dpiold := by
  simp only [cgDpi, codeDpi, h, Int.mul_neg, Int.mul_assoc, Int.sub_eq_add_neg]
  omega

/-- The first-iteration branch: at `i = 0` the code sets `b = 0` (line 454) and
computes `dpi = p'*w = z'*A*z = delta` directly (lines 452-466). This agrees with
the `i > 0` recurrence evaluated at `b = 0`. -/
theorem firstIteration (delta c dpiold : Int) :
    cgDpi delta 0 c dpiold = codeDpi delta 0 dpiold := by
  simp only [cgDpi, codeDpi, Int.zero_mul, Int.mul_zero, Int.add_zero]
  omega

/-- Positive finite instance: with `delta = 0`, `b = 1`, `dpiold = 1` and the
`A`-orthogonality invariant `c = -1 = -(b*dpiold)`, the recurrence is exact. -/
theorem witnessOrth : cgDpi 0 1 (-1) 1 = codeDpi 0 1 1 := by decide

/-- **Negative finite witness**: with `delta = 0`, `b = 1`, `dpiold = 1` but
`c = 0` (no `A`-orthogonality, the situation the code can meet at line 469 when the
`i = 0` initialization is replaced by a raw update), the true value is `1` while the
code's recurrence gives `-1`, so the two branches are genuinely different. -/
theorem witnessNoOrth : cgDpi 0 1 0 1 ≠ codeDpi 0 1 1 := by decide

end Swarm
