/-
  Model of one CGLS iteration step of `KSPSolve_CGLS`,
  src/ksp/ksp/impls/cg/cgls.c lines 50-80.

  Source mapping of the operands of the step (original line numbers):
    l.51  r_0 = b - A x_0                      (residual vector r)
    l.62  q   = A p                            (A times search direction)
    l.63  alpha = ||q||_2                      (VecNorm)
    l.65  alpha = ||q||_2^2                    (squared, = <q,q> =: Q)
    l.66  alpha = gamma / alpha                (step size gamma / Q)
    l.67  x += alpha p                         (NOT modelled: solution update)
    l.68  r -= alpha q                         (residual update; this is modelled)
    l.69  ss = A^T r,  l.71 gamma = ||ss||_2,  l.78 gamma = ||s||_2^2
    l.79  beta = gamma / oldgamma, l.80 p = s + beta p   (NOT modelled)

  The scalar `gamma` at l.66 is `||A^T r||_2^2`; the code uses it in place of the true
  inner product `<r, q> = <A^T r, p>`.  The identity `<A^T r, p> = gamma`, which makes
  `alpha` the exact one-dimensional least-squares minimiser, is an additional invariant
  (CGLS conjugacy, lines 69-80) and is *assumed here, not proved*.

  Model: the one-step least-squares subproblem with rational data kept in
  clear-denominator (integer) form.  Take `r = (1,2)`, `q = (3,1)`; then
  `gamma = <r,q> = 5` and `Q = <q,q> = 10`, so `alpha = gamma/Q = 1/2` (l.66) and
  `r - alpha q = (-1/2, 3/2)` (l.68).  Scaling by `Q` clears denominators:
  `Q*r - gamma*q = (-5, 15)`.

  Checked below, for this input:
    (1) reduction identity  ||Q r - gamma q||^2 = Q^2 ||r||^2 - Q gamma^2,
        i.e.  Q^2 ||r - alpha q||^2 = Q^2||r||^2 - Q gamma^2  (the exact
        completing-the-square value of the step, l.65-68);
    (2) the CGLS step is strictly better than the unit step `alpha = 1`:
        ||Q r - gamma q||^2 < ||Q r - Q q||^2, a witness distinguishing the two branches.
-/
namespace Swarm

/-- Euclidean dot product of two 2-dimensional integer vectors. -/
def dot (u v : Int × Int) : Int := u.1 * v.1 + u.2 * v.2

/-- Residual data of the modelled step: `r` (line 51) and `q = A p` (line 62). -/
def r : Int × Int := (1, 2)
def q : Int × Int := (3, 1)

/-- `Q = ||q||^2` (line 65). -/
def Q : Int := 10
/-- `gamma = <r,q>`, the value the code uses at line 66. -/
def gamma : Int := 5

/-- Residual direction of `r -= alpha q` (line 68) with `alpha = gamma/Q`, scaled by `Q`
to stay integral: `Q*(r - alpha q) = Q*r - gamma*q`. -/
def newRes : Int × Int := (Q * r.1 - gamma * q.1, Q * r.2 - gamma * q.2)

/-- The same residual for the competing step size `alpha = 1`: `Q*(r - q)`. -/
def altRes : Int × Int := (Q * r.1 - Q * q.1, Q * r.2 - Q * q.2)

theorem proposal :
    dot newRes newRes = Q ^ 2 * dot r r - Q * gamma ^ 2 ∧
    dot newRes newRes < dot altRes altRes := by
  decide

end Swarm
