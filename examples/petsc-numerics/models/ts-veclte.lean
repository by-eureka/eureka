/-
# Lean model of `TSBDF_VecLTE` (src/ts/impls/bdf/bdf.c:132-148)

C code (line numbers from source.txt):

  135  n = order + 1;
  141  LagrangeBasisDers(n + 0, time[0], time, a);
  142  a[n] = 0;
  143  LagrangeBasisDers(n + 1, time[0], time, b);
  144  for (i = 0; i < n + 1; i++) alpha[i] = (a[i] - b[i]) / a[0];
  145  VecZeroEntries(lte);
  146  VecMAXPY(lte, n + 1, alpha, vecs);

So the desired truncation-error vector is the linear combination

  lte = sum_{i=0}^{n} alpha[i] * vecs[i],   alpha[i] = (a[i] - b[i]) / a[0].

`a` and `b` are *derivative* interpolant weights (Lagrange basis derivatives at
`time[0]`), hence each reproduces constants exactly, i.e. `sum_i a[i] = 0` and
`sum_i b[i] = 0`.  That is the only arithmetic property of `LagrangeBasisDers`
(this file does not pin down) that the model needs.

The model below abstracts the (unpinned) Lagrange arithmetic into the two
sum-zero hypotheses and keeps the literal difference of line 144 in the form
`diffW a b = [a[i] - b[i]]`.  The division by `a[0]` of line 144 is a nonzero
scalar rescaling (it needs `a[0] ≠ 0`); it is *not* modelled, because vanishing
of a weight sum is invariant under a nonzero rescaling (`wsum_map_mul` below
records exactly that invariance).  Weights are integers, which is a rescaling of
the rational weights by a common positive integer (see the witness below).

Main consequence: the LTE weight vector annihilates constant solution histories,
i.e. the `VecMAXPY` of lines 145-146 applied to `vecs[i] = c` returns `0`.  This
is the necessary consistency property of the BDF LTE estimator.
-/

namespace Swarm

/-- Sum of a weight list. -/
def wsum : List Int → Int
  | [] => 0
  | x :: xs => x + wsum xs

/-- Line 144 without the `1 / a[0]` rescaling: `[a[i] - b[i]]`. -/
def diffW : List Int → List Int → List Int
  | x :: xs, y :: ys => (x - y) :: diffW xs ys
  | _, _ => []

/-- Line 144's rescaling: scaling all weights by a constant scales the sum. -/
theorem wsum_map_mul (l : List Int) (c : Int) :
    wsum (l.map fun w => w * c) = wsum l * c := by
  induction l with
  | nil => simp [wsum]
  | cons x xs ih => simp only [List.map_cons, wsum, ih, Int.add_mul]

/-- The difference weights sum to the difference of the sums. -/
theorem wsum_diffW (a b : List Int) (h : a.length = b.length) :
    wsum (diffW a b) = wsum a - wsum b := by
  induction a generalizing b with
  | nil =>
      cases b with
      | nil => simp [wsum, diffW]
      | cons y ys => simp at h
  | cons x xs ih =>
      cases b with
      | nil => simp at h
      | cons y ys =>
          have h' : xs.length = ys.length := by simpa using h
          simp only [diffW, wsum, ih ys h']
          omega

/-- `Swarm.proposal`: if the derivative weights `a` (lines 141-142) and `b`
(line 143) both annihilate constants (`sum = 0`), then for any constant history
value `c` the `VecMAXPY` combination built on lines 144-146 vanishes. -/
theorem proposal (a b : List Int) (c : Int) (hlen : a.length = b.length)
    (ha : wsum a = 0) (hb : wsum b = 0) :
    wsum ((diffW a b).map fun w => w * c) = 0 := by
  rw [wsum_map_mul, wsum_diffW a b hlen, ha, hb]
  simp

/-- Explicit admissible witness matching `time = (0, -1, -2)` and `order = 1`
(`n = 2`, cf. line 135): Lagrange basis derivatives at `time[0] = 0` over the
2 nodes `(0, -1)` give `a = (1, -1, 0)` (`a[2] = 0` from line 142), and over the
3 nodes `(0, -1, -2)` give `b = (3/2, -2, 1/2)`; scaled by 2 these are
`a = (2, -2, 0)`, `b = (3, -4, 1)`, so `alpha ∝ a - b = (-1, 2, -1)`
(the common factor `a[0] = 2` cancels against line 144's division). -/
example (c : Int) :
    wsum ((diffW [2, -2, 0] [3, -4, 1]).map fun w => w * c) = 0 :=
  proposal [2, -2, 0] [3, -4, 1] c (by decide) (by decide) (by decide)

end Swarm
