/-
Model of one iteration of `KSPSolve_BCGS` (src/ksp/ksp/impls/bcgs/bcgs.c lines 74-112).

Vectors are pairs of rationals, so all arithmetic below is exact; the dot products,
`VecWAXPY` and `VecAXPBYPCZ` primitives are the ones used by the C code.
-/
namespace Swarm

/-- Two-dimensional rational vector model. -/
abbrev Vec := Rat × Rat

/-- `VecDot` (bcgs.c lines 74, 78, 89). -/
def dot (u v : Vec) : Rat := u.1 * v.1 + u.2 * v.2

/-- Vector sum. -/
def vadd (u w : Vec) : Vec := (u.1 + w.1, u.2 + w.2)

/-- Vector difference. -/
def vsub (u w : Vec) : Vec := (u.1 - w.1, u.2 - w.2)

/-- Scalar multiple (`VecScale`). -/
def vsmul (c : Rat) (u : Vec) : Vec := (c * u.1, c * u.2)

/-- `VecWAXPY(z, c, x, y)` = `z <- c x + y` (bcgs.c lines 87, 112). -/
def waxpy (c : Rat) (u w : Vec) : Vec := (c * u.1 + w.1, c * u.2 + w.2)

/-- `VecAXPBYPCZ(z, c, d, e, x, y)` = `z <- c x + d y + e z` (bcgs.c lines 76, 111). -/
def axpbypcz (c d e : Rat) (u w z : Vec) : Vec :=
  (c * u.1 + d * w.1 + e * z.1, c * u.2 + d * w.2 + e * z.2)

/-- Petrov-Galerkin condition of CGS: line 86 (`alpha = rho / d1` with `d1 = (v,rp)`,
line 78) combined with line 87 (`s = r - alpha v`) gives `(s, rp) = 0`. -/
theorem petrov_galerkin {r rp v s : Vec} {alpha : Rat}
    (hd1 : dot v rp ≠ 0) (halpha : alpha = dot r rp / dot v rp)
    (hs : s = waxpy (-alpha) v r) : dot s rp = 0 := by
  have h : alpha * dot v rp = dot r rp := by
    rw [halpha, Rat.div_mul_cancel hd1]
  grind [dot, waxpy]

/-- Residual minimisation of lines 110-112: with `omega = (t,s)/(t,t)`
(`VecDotNorm2` at line 89) the updated residual `r' = s - omega t` (line 112)
satisfies `(t,r') = 0`, and for every `w` the residual `s - w t` is longer by
`(w - omega)^2 (t,t)`. -/
theorem residual_optimal {s t r' : Vec} {omega : Rat}
    (htt : dot t t ≠ 0) (homega : omega = dot t s / dot t t)
    (hr' : r' = waxpy (-omega) t s) :
    dot t r' = 0 ∧
      ∀ w : Rat, dot (waxpy (-w) t s) (waxpy (-w) t s)
        = dot r' r' + (w - omega) * (w - omega) * dot t t := by
  have h : omega * dot t t = dot t s := by
    rw [homega, Rat.div_mul_cancel htt]
  subst hr'
  refine ⟨?_, ?_⟩
  · grind [dot, waxpy]
  · intro w
    grind [dot, waxpy]

/-- **Main invariant of one BCGS loop body (lines 74-112).**

`A` is the (identity-preconditioned) operator applied by `KSP_PCApplyBAorAB`
(lines 77, 88), taken additive and homogeneous.  If `r = b - A x` is the current
true residual (line 37) and `v = A p` (line 77), then with `alpha = rho/d1`
(line 86) and `omega = (t,s)/(t,t)` (line 110):

* `s = r - alpha v` (line 87) is the true residual at `x + alpha p`,
* `x' = alpha p + omega s + x` (line 111) with `r' = s - omega t` (line 112)
  satisfies `r' = b - A x'`, i.e. the residual stored in `R` is again the true
  residual of the iterate stored in `X`,
* `(s,rp) = 0` (Petrov-Galerkin, lines 78/86/87),
* `(t,r') = 0` and `r'` minimises `|s - w t|` over `w` (lines 89/110/112).
-/
theorem proposal (A : Vec → Vec) {b x p r v s t r' x' rp : Vec}
    {alpha omega : Rat}
    (hAadd : ∀ u w : Vec, A (vadd u w) = vadd (A u) (A w))
    (hAsmul : ∀ (c : Rat) (u : Vec), A (vsmul c u) = vsmul c (A u))
    (hr : r = vsub b (A x))
    (hv : v = A p)
    (hd1 : dot v rp ≠ 0)
    (halpha : alpha = dot r rp / dot v rp)
    (hs : s = waxpy (-alpha) v r)
    (ht : t = A s)
    (htt : dot t t ≠ 0)
    (homega : omega = dot t s / dot t t)
    (hx' : x' = axpbypcz alpha omega 1 p s x)
    (hr' : r' = waxpy (-omega) t s) :
    s = vsub b (A (vadd x (vsmul alpha p))) ∧
    x' = vadd x (vadd (vsmul alpha p) (vsmul omega s)) ∧
    r' = vsub b (A x') ∧
    dot s rp = 0 ∧ dot t r' = 0 ∧
    ∀ w : Rat, dot (waxpy (-w) t s) (waxpy (-w) t s)
      = dot r' r' + (w - omega) * (w - omega) * dot t t := by
  have hβ : alpha * dot v rp = dot r rp := by
    rw [halpha, Rat.div_mul_cancel hd1]
  have hω : omega * dot t t = dot t s := by
    rw [homega, Rat.div_mul_cancel htt]
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_⟩
  · grind [dot, waxpy, vadd, vsub, vsmul]
  · grind [axpbypcz, vadd, vsmul]
  · have hx'' : x' = vadd x (vadd (vsmul alpha p) (vsmul omega s)) := by
      grind [axpbypcz, vadd, vsmul]
    have hA : A x' = vadd (A x) (vadd (vsmul alpha (A p)) (vsmul omega (A s))) := by
      rw [hx'', hAadd, hAadd, hAsmul, hAsmul]
    rw [hr', hs, hr, hv, ht, hA]
    simp only [waxpy, vadd, vsub, vsmul]
    clear hAadd hAsmul hr hv hd1 halpha hs ht htt homega hx' hr' hβ hω hx'' hA
    refine Prod.ext ?_ ?_ <;> grind
  · grind [dot, waxpy]
  · grind [dot, waxpy]
  · intro w
    grind [dot, waxpy]

/-- Branch of lines 90-108 taken: with `r = v = (1,0)`, `alpha = 1` and `A = id`
we get `s = r - alpha v = 0`, hence `t = A s = 0` and `(s,s) = 0`: the code takes
`x <- x + alpha p`, `rnorm = 0`, `KSP_CONVERGED_RTOL`. -/
theorem branch_converged :
    waxpy (-(1 : Rat)) (1, 0) (1, 0) = ((0 : Rat), 0) ∧
    dot (waxpy (-(1 : Rat)) (1, 0) (1, 0)) (waxpy (-(1 : Rat)) (1, 0) (1, 0)) = 0 := by
  refine ⟨?_, ?_⟩ <;> grind [dot, waxpy]

/-- The other side of the same branch test, lines 90-99: with `r = (1,1)`, `v = (1,0)`,
`alpha = 1` and the singular operator `A(x,y) = (x,0)` we get `s = (0,1) ≠ 0` while
`t = A s = 0`.  `d2 = (t,t) = 0` but `(s,s) = 1 ≠ 0`, so the code sets
`KSP_DIVERGED_BREAKDOWN` (line 96) instead of doing the `x <- x + alpha p` step. -/
theorem branch_breakdown :
    dot ((waxpy (-(1 : Rat)) (1, 0) (1, 1)).1, 0) ((waxpy (-(1 : Rat)) (1, 0) (1, 1)).1, 0)
        = 0 ∧
      dot (waxpy (-(1 : Rat)) (1, 0) (1, 1)) (waxpy (-(1 : Rat)) (1, 0) (1, 1)) ≠ 0 := by
  refine ⟨?_, ?_⟩ <;> grind [dot, waxpy]

/-- Line 110 can return `omega = 0` while the guard `d2 == 0` of line 90 is *not*
taken: with the skew operator `A(x,y) = (y,-x)` and `s = (1,0)` we get
`t = (0,-1)`, so `(t,t) = 1 ≠ 0` and `(t,s) = 0`, i.e. `omega = (t,s)/(t,t) = 0`.
Line 119 then sets `omegaold = 0`, and line 75 computes `beta` as
`(rho/rhoold) * (alpha/omegaold)`: no rational `beta` at all satisfies the defining
equation `beta * omegaold = (rho/rhoold) * alpha` when the right-hand side is nonzero. -/
theorem omega_zero_breaks_beta :
    dot ((0 : Rat), -1) ((0 : Rat), -1) ≠ 0 ∧ dot ((0 : Rat), -1) ((1 : Rat), 0) = 0 ∧
    (¬ ∃ beta : Rat, beta * 0 = 1) := by
  refine ⟨?_, ?_, ?_⟩
  · grind [dot]
  · grind [dot]
  · rintro ⟨beta, hb⟩
    grind

end Swarm
