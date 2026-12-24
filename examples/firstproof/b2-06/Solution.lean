import Mathlib

/-!
# Irreducible vertices in a weighted tree

The main result is `Swarm.proposal`. We use all integer functions on the
finite vertex set for the proof, then transfer back to the free abelian group.

A vertex of weight one is irreducible. Otherwise consider the unique vertex
`v` of weight below degree. Given a proposed decomposition of its generator,
`minimal` compares two vectors vanishing at `v` by summing over level sets on
each branch. The comparison forces a summand to vanish at `v` by
`discriminant`. Its support would have to contain a leaf of weight one.
-/

namespace TreeProof

open Matrix

variable {V : Type*}

/-! ## The branches after removing a vertex -/

/-- Mark a branch by the first vertex after `v` on its unique path. -/
theorem branches (G : SimpleGraph V) (ht : G.IsTree) (v : V) :
    ∃ mark : V → V, (∀ i, G.Adj v i → mark i = i) ∧
      ∀ i j, i ≠ v → j ≠ v → G.Adj i j → mark i = mark j := by
  classical
  have ha : G.IsAcyclic := ht.isAcyclic
  -- For every vertex `k`, the unique simple path from `v` to `k`.
  let p : (k : V) → G.Walk v k := fun k => Classical.choose (ht.existsUnique_path v k)
  have hp : ∀ k, (p k).IsPath := fun k => (Classical.choose_spec (ht.existsUnique_path v k)).1
  refine ⟨fun k => (p k).snd, ?_, ?_⟩
  · intro i hi
    have hmem : i ∈ (p i).support := SimpleGraph.Walk.end_mem_support (p i)
    exact (ha.eq_snd_of_adj_start (hp i) hi hmem).symm
  · intro i j hi hj hij
    have hlen : ∀ k, k ≠ v → 1 ≤ (p k).length := by
      intro k hk
      by_contra h
      have h0 : (p k).length = 0 := by omega
      exact hk (SimpleGraph.Walk.Nil.eq (SimpleGraph.Walk.length_eq_zero_iff.mp h0)).symm
    have hsc : ∀ {u w : V} (q : G.Walk v u) (h : G.Adj u w), 1 ≤ q.length →
        (q.concat h).snd = q.snd := by
      intro u w q h hl
      show (q.concat h).getVert 1 = q.getVert 1
      rw [SimpleGraph.Walk.concat_eq_append, SimpleGraph.Walk.getVert_append']
      simp [hl]
    by_cases hmem : i ∈ (p j).support
    · have hcat : p j = (p i).concat hij := ha.path_concat (hp i) (hp j) hij hmem
      show (p i).snd = (p j).snd
      rw [hcat, hsc (p i) hij (hlen i hi)]
    · have hmem' : j ∈ (p i).support := by
        by_contra hcon
        exact hmem (ha.mem_support_of_ne_mem_support_of_adj_of_isPath (p := p j) (q := p i)
          (hp j) (hp i) hij.symm hcon)
      have hcat : p i = (p j).concat hij.symm := ha.path_concat (hp j) (hp i) hij.symm hmem'
      show (p i).snd = (p j).snd
      rw [hcat, hsc (p j) hij.symm (hlen j hj)]

variable [DecidableEq V]

/-! ## Integral constraints on a decomposition -/

theorem small (B : LinearMap.BilinForm ℤ (V → ℤ))
    (hs : ∀ x y, B x y = B y x) (hp : ∀ x, x ≠ 0 → 0 < B x x)
    (u : V) (hu : B (Pi.single u 1) (Pi.single u 1) ≤ 1)
    (a b : V → ℤ) (ha : a ≠ 0) (hb : b ≠ 0)
    (he : a + b = Pi.single u 1) : B a b < 0 := by
  rw [← he] at hu
  simp only [map_add, LinearMap.add_apply] at hu
  have hpa : 0 < B a a := hp a ha
  have hpb : 0 < B b b := hp b hb
  have hsym : B b a = B a b := hs b a
  omega

/-- Expanding the energy comparison gives `(a v - b v)^2 ≤ 1`. -/
theorem discriminant (B : LinearMap.BilinForm ℤ (V → ℤ)) (v : V)
    (a b z : V → ℤ) (D : ℤ) (hD : 0 < D) (hz : 0 < z v)
    (hs : ∀ x y, B x y = B y x) (he : a + b = Pi.single v 1)
    (hp : ∀ t, B t z = D * t v) (hab : 0 ≤ B a b)
    (hmin : let s := z v
            let u : V → ℤ := Pi.single v 1
            let Y := s • (a - b) - (a v - b v) • z
            let Z := z - s • u
            B Z Z ≤ B Y Y) :
    a v = 0 ∨ b v = 0 := by
  have huv : (Pi.single v (1:ℤ) : V → ℤ) v = 1 := Pi.single_eq_same v 1
  have hsum : a v + b v = 1 := by
    simpa [huv] using congrFun he v
  have hexp : ∀ (p q : ℤ) (x y : V → ℤ),
      B (p • x - q • y) (p • x - q • y)
        = p^2 * B x x - p * q * B x y - p * q * B y x + q^2 * B y y := by
    intro p q x y
    simp only [map_sub, map_smul, LinearMap.sub_apply, LinearMap.smul_apply, smul_eq_mul]
    ring
  -- pairings against the reference vector
  have hzz : B z z = D * (z v) := hp z
  have hzu : B z (Pi.single v (1:ℤ) : V → ℤ) = D := by
    rw [hs, hp, huv, mul_one]
  have huz : B (Pi.single v (1:ℤ) : V → ℤ) z = D := by
    rw [hp, huv, mul_one]
  have hbz : B (a - b) z = D * (a v - b v) := by
    rw [hp]
    simp
  have hzb : B z (a - b) = D * (a v - b v) := by
    rw [hs, hbz]
  -- norm of `a - b`, obtained by cancelling against `B (a + b) (a + b)`
  have hbb : B (a - b) (a - b)
      = B (Pi.single v (1:ℤ) : V → ℤ) (Pi.single v (1:ℤ) : V → ℤ) - 4 * B a b := by
    have h1 : B (a - b) (a - b) = B a a - B a b - B b a + B b b := by
      simp only [map_sub, LinearMap.sub_apply]
      ring
    have h2 : B (a + b) (a + b) = B a a + B a b + B b a + B b b := by
      simp only [map_add, LinearMap.add_apply]
      ring
    have h3 : B (a + b) (a + b)
        = B (Pi.single v (1:ℤ) : V → ℤ) (Pi.single v (1:ℤ) : V → ℤ) := by
      rw [he]
    linear_combination h1 - h2 + h3 - 2 * hs b a
  -- both sides of the minimality hypothesis, expanded by `hexp`
  dsimp only at hmin
  have hZZ : B (z - (z v) • (Pi.single v (1:ℤ) : V → ℤ))
        (z - (z v) • (Pi.single v (1:ℤ) : V → ℤ))
      = (z v)^2 * B (Pi.single v (1:ℤ) : V → ℤ) (Pi.single v (1:ℤ) : V → ℤ)
        - D * (z v) := by
    have h := hexp 1 (z v) z (Pi.single v (1:ℤ))
    simp only [one_smul, one_pow, one_mul] at h
    rw [h, hzz, hzu, huz]
    ring
  have hYY : B ((z v) • (a - b) - (a v - b v) • z)
        ((z v) • (a - b) - (a v - b v) • z)
      = (z v)^2 * B (Pi.single v (1:ℤ) : V → ℤ) (Pi.single v (1:ℤ) : V → ℤ)
        - 4 * (z v)^2 * B a b - (z v) * D * (a v - b v)^2 := by
    have h := hexp (z v) (a v - b v) (a - b) z
    rw [h, hbb, hbz, hzb, hzz]
    ring
  have hmain : D * (z v) * ((a v - b v)^2 - 1) + 4 * (z v)^2 * B a b ≤ 0 := by
    rw [hZZ, hYY] at hmin
    linarith
  have hpos : 0 < D * (z v) := mul_pos hD hz
  have h4 : 0 ≤ 4 * (z v)^2 * B a b := by nlinarith [hab, sq_nonneg (z v)]
  have hle : D * (z v) * ((a v - b v)^2 - 1) ≤ 0 := by linarith
  have hsq : (a v - b v)^2 ≤ 1 := by
    have hneg : ((a v - b v)^2 - 1) ≤ 0 := by
      by_contra hc
      push Not at hc
      nlinarith [hpos, hle, hc]
    linarith
  have hb1 : -(1:ℤ) ≤ a v - b v := by nlinarith [hsq]
  have hb2 : a v - b v ≤ 1 := by nlinarith [hsq]
  omega

/-- When a cut hits one neighbor, the two pairings sum to −1.
Their difference is odd, hence nonzero. -/
theorem parity (B : LinearMap.BilinForm ℤ (V → ℤ)) (v : V)
    (a b z t : V → ℤ) (hz : 0 < z v) (he : a + b = Pi.single v 1)
    (ht : B t z = 0) (hc : B t (Pi.single v 1) = 0 ∨ B t (Pi.single v 1) = -1) :
    B t (z - z v • (Pi.single v (1 : ℤ))) ≤
        |B t (z v • (a - b) - (a v - b v) • z)| := by
  set e : V → ℤ := Pi.single v (1 : ℤ) with he_def
  have hle : B t (z - z v • e) = -(z v) * B t e := by
    rw [map_sub, map_smul, ht]
    simp
  have hre : B t (z v • (a - b) - (a v - b v) • z) = z v * B t (a - b) := by
    rw [map_sub, map_smul, map_smul, ht]
    simp
  rw [hle, hre]
  have hsum : B t a + B t b = B t e := by
    rw [← map_add, he]
  rcases hc with h0 | hneg
  · rw [h0]; simp; positivity
  · rw [hneg]
    have hb_eq : B t a + B t b = -1 := by rw [hsum, hneg]
    have hdiff : B t (a - b) = 2 * B t a + 1 := by
      rw [map_sub]; omega
    have hne : B t (a - b) ≠ 0 := by
      rw [hdiff]; omega
    have habs : 1 ≤ |B t (a - b)| := Int.one_le_abs hne
    have hzv : (0:ℤ) ≤ z v := le_of_lt hz
    have hmul : z v * 1 ≤ z v * |B t (a - b)| := mul_le_mul_of_nonneg_left habs hzv
    have habsmul : |z v * B t (a - b)| = z v * |B t (a - b)| := by
      rw [abs_mul, abs_of_pos hz]
    rw [habsmul]
    simpa using hmul

variable [Fintype V]

/-- Solve `M z = D eᵥ` integrally, taking `D = det(M)^2`. -/
theorem potential (M : Matrix V V ℤ) (v : V)
    (hp : ∀ x : V → ℤ, x ≠ 0 → 0 < M.toBilin' x x) :
    ∃ (z : V → ℤ) (D : ℤ), 0 < D ∧ 0 < z v ∧ ∀ t, M.toBilin' t z = D * t v := by
  classical
  have hdet : M.det ≠ 0 := by
    intro h
    obtain ⟨x, hxne, hxm⟩ := Matrix.exists_mulVec_eq_zero_iff.mpr h
    have hp' := hp x hxne
    rw [Matrix.toBilin'_apply', hxm, dotProduct_zero] at hp'
    exact lt_irrefl _ hp'
  have hDpos : (0 : ℤ) < M.det * M.det := mul_self_pos.mpr hdet
  have hmv : M *ᵥ (M.det • M.cramer (Pi.single v 1))
      = (M.det * M.det) • Pi.single v 1 := by
    rw [Matrix.mulVec_smul, Matrix.mulVec_cramer, smul_smul]
  have hz : (M.det • M.cramer (Pi.single v 1)) ≠ 0 := by
    intro h
    have h1 : M *ᵥ (M.det • M.cramer (Pi.single v 1)) = 0 := by
      rw [h, Matrix.mulVec_zero]
    rw [hmv] at h1
    have h2 := congr_fun h1 v
    simp only [Pi.smul_apply, Pi.single_eq_same, Pi.zero_apply, smul_eq_mul,
      mul_one] at h2
    exact absurd h2 hDpos.ne'
  have hid : ∀ t : V → ℤ,
      M.toBilin' t (M.det • M.cramer (Pi.single v 1)) = (M.det * M.det) * t v := by
    intro t
    rw [Matrix.toBilin'_apply', hmv, dotProduct_smul, dotProduct_single, mul_one,
      smul_eq_mul]
  refine ⟨M.det • M.cramer (Pi.single v 1), M.det * M.det, hDpos, ?_, hid⟩
  have hpz := hp _ hz
  rw [hid _] at hpz
  exact pos_of_mul_pos_right hpz (le_of_lt hDpos)

omit [DecidableEq V] in
/-- A nonempty union of branches contains a leaf. -/
theorem leaf (G : SimpleGraph V) [DecidableRel G.Adj] (ht : G.IsTree)
    (v : V) (S : Set V) (hv : v ∉ S) (hne : S.Nonempty)
    (hclosed : ∀ i ∈ S, ∀ j, G.Adj i j → j ≠ v → j ∈ S) :
    ∃ i ∈ S, G.degree i = 1 := by
  classical
  have hconn : G.Connected := ht.connected
  -- a distance bound along the support of any walk
  have key : ∀ (a c b : V) (n : ℕ), G.Adj a c → G.dist c b ≤ n → G.dist a b ≤ n + 1 := by
    intro a c b n hac hcb
    have h1 : G.dist a c = 1 := SimpleGraph.dist_eq_one_iff_adj.mpr hac
    have h2 : G.dist a b ≤ G.dist a c + G.dist c b := hconn.dist_triangle
    omega
  have hsupp_gen : ∀ (a b : V) (q : G.Walk a b) (y : V), y ∈ q.support → G.dist a y ≤ q.length := by
    intro a b q
    induction q with
    | nil =>
      intro y hy
      simp only [SimpleGraph.Walk.support_nil, List.mem_singleton] at hy
      subst hy
      simp
    | cons h q ih =>
      intro y hy
      rw [SimpleGraph.Walk.support_cons, List.mem_cons] at hy
      rw [SimpleGraph.Walk.length_cons]
      rcases hy with rfl | hy
      · simp
      · exact key _ _ _ _ h (ih y hy)
  -- pick a vertex of `S` at maximal distance from `v`
  obtain ⟨i, hiS, hmax⟩ : ∃ i ∈ S, ∀ y ∈ S, G.dist v y ≤ G.dist v i := by
    obtain ⟨s, hs⟩ := hne
    obtain ⟨i, hi, hmax⟩ := Finset.exists_max_image (Finset.univ.filter (fun x => x ∈ S))
      (fun x => G.dist v x) ⟨s, Finset.mem_filter.mpr ⟨Finset.mem_univ s, hs⟩⟩
    exact ⟨i, (Finset.mem_filter.mp hi).2,
      fun y hy => hmax y (Finset.mem_filter.mpr ⟨Finset.mem_univ y, hy⟩)⟩
  refine ⟨i, hiS, ?_⟩
  have hiv : i ≠ v := fun h => hv (h ▸ hiS)
  rw [SimpleGraph.degree_eq_one_iff_existsUnique_adj]
  obtain ⟨p, hp_path, hp_len⟩ := hconn.exists_path_of_dist v i
  have hdpos : 0 < G.dist v i := hconn.pos_dist_of_ne (Ne.symm hiv)
  have hlen : 0 < p.length := by rw [hp_len]; exact hdpos
  have hpnil : ¬ p.Nil := SimpleGraph.Walk.not_nil_iff_lt_length.mpr hlen
  refine ⟨p.penultimate, (SimpleGraph.Walk.adj_penultimate hpnil).symm, ?_⟩
  intro w hw
  have hdich := SimpleGraph.IsTree.dist_eq_dist_add_one_of_adj ht v hw
  have h1 : G.dist v i = G.dist v w + 1 := by
    rcases hdich with h | h
    · exact h
    · exfalso
      have hwv : w ≠ v := by
        intro hwv
        rw [hwv, SimpleGraph.dist_self] at h
        omega
      have hwS : w ∈ S := hclosed i hiS w hw hwv
      have := hmax w hwS
      omega
  -- `i` cannot lie on a geodesic from `v` to `w`, so the geodesic extends to a path `v → i`
  obtain ⟨q, hq_path, hq_len⟩ := hconn.exists_path_of_dist v w
  have hnotmem : i ∉ q.support := by
    intro hmem
    have := hsupp_gen v w q i hmem
    rw [hq_len] at this
    omega
  have hr_path : (q.concat hw.symm).IsPath := hq_path.concat hnotmem hw.symm
  obtain ⟨r, hr, huniq⟩ := ht.existsUnique_path v i
  have hpr : p = q.concat hw.symm :=
    (huniq p hp_path).trans ((huniq (q.concat hw.symm) hr_path).symm)
  rw [hpr, SimpleGraph.Walk.penultimate_concat]

/-! ## Level sets on each branch -/

/-- Indicator of height above `n` and branch `r`. -/
def gate (mark : V → V) (n : ℕ) (r i : V) (x : ℤ) : ℤ :=
  if mark i = r ∧ (n : ℤ) < x then 1 else 0

/-- Counting the natural numbers `n < N` with `n < x`. -/
lemma indicator_sum (N : ℕ) (x : ℤ) (hx : x ≤ (N : ℤ)) :
    (∑ n ∈ Finset.range N, (if (n : ℤ) < x then (1 : ℤ) else 0)) = max x 0 := by
  rw [Finset.sum_boole]
  have hf : (Finset.range N).filter (fun n : ℕ => (n : ℤ) < x)
      = Finset.range (min N (max x 0).toNat) := by
    ext n
    simp only [Finset.mem_filter, Finset.mem_range]
    omega
  rw [hf, Finset.card_range]
  omega

omit [Fintype V] in
/-- `gate` is the product of the indicator of `mark i = r` with a threshold. -/
lemma gate_eq (mark : V → V) (n : ℕ) (r i : V) (x : ℤ) :
    gate mark n r i x =
      if mark i = r then (if (n : ℤ) < x then (1 : ℤ) else 0) else 0 := by
  simp only [gate]
  by_cases h : mark i = r <;> by_cases h2 : (n : ℤ) < x <;> simp [h, h2]

/-- Summing a gate over all vertices leaves the threshold. -/
lemma sum_gate (mark : V → V) (n : ℕ) (i : V) (x : ℤ) :
    (∑ r : V, gate mark n r i x) = if (n : ℤ) < x then (1 : ℤ) else 0 := by
  simp only [gate_eq]
  rw [Finset.sum_ite_eq]
  simp

omit [Fintype V] in
/-- A cut is monotone in the height of a vertex on a fixed branch. -/
lemma gate_le (mark : V → V) (n : ℕ) (r i j : V) {x y : ℤ} (hxy : x ≤ y)
    (h : mark i = mark j ∨ x = 0 ∨ y = 0) :
    gate mark n r i x ≤ gate mark n r j y := by
  by_cases h1 : mark i = r ∧ (n : ℤ) < x
  · have hlt : (n : ℤ) < y := by omega
    have hmark : mark j = r := by
      rcases h with h | h | h
      · rw [← h]; exact h1.1
      · omega
      · omega
    simp [gate, h1, hmark, hlt]
  · simp only [gate, ite_eq_right h1]
    split <;> omega

/-- The layered distance bound in the ordered case. -/
lemma layers_of_le (mark : V → V) (i j : V) (x y : ℤ) (N : ℕ)
    (hy : y ≤ (N : ℤ)) (hxy : x ≤ y)
    (h : mark i = mark j ∨ x = 0 ∨ y = 0) :
    (∑ n ∈ Finset.range N, ∑ r : V,
        |gate mark n r i x - gate mark n r j y|) ≤ y - x := by
  have hx : x ≤ (N : ℤ) := le_trans hxy hy
  have hterm : ∀ n ∈ Finset.range N,
      (∑ r : V, |gate mark n r i x - gate mark n r j y|)
        = (if (n : ℤ) < y then (1 : ℤ) else 0) -
            (if (n : ℤ) < x then (1 : ℤ) else 0) := by
    intro n _
    have hpt : ∀ r : V, |gate mark n r i x - gate mark n r j y|
        = gate mark n r j y - gate mark n r i x := by
      intro r
      have hle := gate_le mark n r i j hxy h
      rw [abs_sub_comm, abs_of_nonneg (by omega)]
    rw [Finset.sum_congr rfl (fun r _ => hpt r), Finset.sum_sub_distrib, sum_gate,
      sum_gate]
  rw [Finset.sum_congr rfl hterm, Finset.sum_sub_distrib, indicator_sum N y hy,
    indicator_sum N x hx]
  omega

theorem layers (mark : V → V) (i j : V) (x y : ℤ) (N : ℕ)
    (hx : x ≤ (N : ℤ)) (hy : y ≤ (N : ℤ))
    (h : mark i = mark j ∨ x = 0 ∨ y = 0) :
    (∑ n ∈ Finset.range N, ∑ r : V,
        |gate mark n r i x - gate mark n r j y|) ≤ |x - y| := by
  rcases le_total x y with hxy | hxy
  · have hmain := layers_of_le mark i j x y N hy hxy h
    rw [abs_of_nonpos (by omega : x - y ≤ 0)]
    omega
  · have h' : mark j = mark i ∨ y = 0 ∨ x = 0 := by
      rcases h with h1 | h1 | h1
      · exact Or.inl h1.symm
      · exact Or.inr (Or.inr h1)
      · exact Or.inr (Or.inl h1)
    have hflip : (∑ n ∈ Finset.range N, ∑ r : V,
          |gate mark n r i x - gate mark n r j y|)
        = ∑ n ∈ Finset.range N, ∑ r : V,
            |gate mark n r j y - gate mark n r i x| :=
      Finset.sum_congr rfl
        (fun n _ => Finset.sum_congr rfl (fun r _ => abs_sub_comm _ _))
    have hmain := layers_of_le mark j i y x N hx hxy h'
    rw [hflip, abs_of_nonneg (by omega : 0 ≤ x - y)]
    exact hmain

/-! ## The form as a sum of edge differences and a diagonal correction -/

variable (G : SimpleGraph V) [DecidableRel G.Adj] (w : V → ℤ)

def gram : Matrix V V ℤ :=
  Matrix.of fun i j => if i = j then w i else if G.Adj i j then -1 else 0

theorem energy (x y : V → ℤ) :
    2 * (gram G w).toBilin' x y =
      (∑ i : V, ∑ j : V, if G.Adj i j then (x i - x j) * (y i - y j) else 0) +
        2 * ∑ i : V, (w i - (G.degree i : ℤ)) * (x i * y i) := by
  rw [Matrix.toBilin'_apply]
  have hA : (∑ i : V, ∑ j : V, x i * gram G w i j * y j) =
      (∑ i : V, w i * (x i * y i)) -
        (∑ i : V, ∑ j : V, if G.Adj i j then x i * y j else 0) := by
    have hinner : ∀ i j : V, x i * gram G w i j * y j =
        (if i = j then w i * (x i * y i) else 0) - (if G.Adj i j then x i * y j else 0) := by
      intro i j
      unfold gram
      simp only [Matrix.of_apply]
      split_ifs <;> simp_all [SimpleGraph.irrefl]
      all_goals ring
    simp only [hinner, Finset.sum_sub_distrib]
    congr 1
    apply Finset.sum_congr rfl
    intro i _
    simp
  have hswap : ∀ f : V → V → ℤ,
      (∑ i : V, ∑ j : V, if G.Adj i j then f j i else 0) =
        (∑ i : V, ∑ j : V, if G.Adj i j then f i j else 0) := by
    intro f
    rw [Finset.sum_comm]
    simp only [SimpleGraph.adj_comm]
  have hF : (∑ i : V, ∑ j : V, if G.Adj i j then (x i - x j) * (y i - y j) else 0) =
      2 * (∑ i : V, (G.degree i : ℤ) * (x i * y i)) -
        2 * (∑ i : V, ∑ j : V, if G.Adj i j then x i * y j else 0) := by
    have hexp : ∀ i j : V, (if G.Adj i j then (x i - x j) * (y i - y j) else 0) =
        (if G.Adj i j then x i * y i else 0) - (if G.Adj i j then x i * y j else 0) -
          ((if G.Adj i j then x j * y i else 0) - (if G.Adj i j then x j * y j else 0)) := by
      intro i j
      by_cases h : G.Adj i j <;> simp [h]
      ring
    have h1 : (∑ i : V, ∑ j : V, if G.Adj i j then x i * y i else 0) =
        (∑ i : V, (G.degree i : ℤ) * (x i * y i)) := by
      apply Finset.sum_congr rfl
      intro i _
      rw [← Finset.sum_filter, Finset.sum_const, ← SimpleGraph.neighborFinset_eq_filter,
        nsmul_eq_mul, SimpleGraph.card_neighborFinset_eq_degree]
    have h2 : (∑ i : V, ∑ j : V, if G.Adj i j then x j * y i else 0) =
        (∑ i : V, ∑ j : V, if G.Adj i j then x i * y j else 0) :=
      hswap fun a b => x a * y b
    have h3 : (∑ i : V, ∑ j : V, if G.Adj i j then x j * y j else 0) =
        (∑ i : V, (G.degree i : ℤ) * (x i * y i)) := by
      exact (hswap fun a _ => x a * y a).trans h1
    simp only [hexp, Finset.sum_sub_distrib]
    rw [h1, h2, h3]
    ring
  have hC : (∑ i : V, (w i - (G.degree i : ℤ)) * (x i * y i)) =
      (∑ i : V, w i * (x i * y i)) - (∑ i : V, (G.degree i : ℤ) * (x i * y i)) := by
    rw [← Finset.sum_sub_distrib]
    apply Finset.sum_congr rfl
    intro i _
    ring
  rw [hA, hF, hC]
  ring

/-- Sum over the neighbors of the distinguished vertex. -/
def hit (v : V) (t : V → ℤ) : ℤ := ∑ i ∈ G.neighborFinset v, t i

def cut (mark : V → V) (Z : V → ℤ) (n : ℕ) (r i : V) : ℤ := gate mark n r i (Z i)

theorem incidence (v : V) (mark : V → V) (hm : ∀ i, G.Adj v i → mark i = i)
    (Z : V → ℤ) (N : ℕ) (hn : ∀ i, Z i ≤ (N : ℤ)) :
    (∀ n r, hit G v (cut mark Z n r) = 0 ∨ hit G v (cut mark Z n r) = 1) ∧
    hit G v Z ≤ ∑ n ∈ Finset.range N, ∑ r : V, hit G v (cut mark Z n r) := by
  have hmem : ∀ i ∈ G.neighborFinset v, mark i = i :=
    fun i hi => hm i ((SimpleGraph.mem_neighborFinset G v i).mp hi)
  constructor
  · intro n r
    have hbody : ∀ i ∈ G.neighborFinset v,
        cut mark Z n r i = if i = r then (if (n : ℤ) < Z i then (1 : ℤ) else 0) else 0 := by
      intro i hi
      show gate mark n r i (Z i) = _
      rw [gate_eq, hmem i hi]
    have h1 : hit G v (cut mark Z n r)
        = ∑ i ∈ G.neighborFinset v,
            (if i = r then (if (n : ℤ) < Z i then (1 : ℤ) else 0) else 0) :=
      Finset.sum_congr rfl hbody
    rw [h1, Finset.sum_ite_eq']
    split_ifs <;> simp
  · have hinner : ∀ i ∈ G.neighborFinset v,
        (∑ n ∈ Finset.range N, ∑ r : V, gate mark n r i (Z i)) = max (Z i) 0 := by
      intro i _
      simp only [sum_gate]
      exact indicator_sum N (Z i) (hn i)
    calc hit G v Z
        = ∑ i ∈ G.neighborFinset v, Z i := rfl
      _ ≤ ∑ i ∈ G.neighborFinset v, max (Z i) 0 :=
          Finset.sum_le_sum (fun i _ => le_max_left _ _)
      _ = ∑ i ∈ G.neighborFinset v, ∑ n ∈ Finset.range N, ∑ r : V,
            gate mark n r i (Z i) :=
          Finset.sum_congr rfl (fun i hi => (hinner i hi).symm)
      _ = ∑ n ∈ Finset.range N, ∑ i ∈ G.neighborFinset v, ∑ r : V,
            gate mark n r i (Z i) :=
          Finset.sum_comm
      _ = ∑ n ∈ Finset.range N, ∑ r : V, ∑ i ∈ G.neighborFinset v,
            gate mark n r i (Z i) :=
          Finset.sum_congr rfl (fun n _ => Finset.sum_comm)
      _ = ∑ n ∈ Finset.range N, ∑ r : V, hit G v (cut mark Z n r) := rfl

theorem boundary (v : V) (t : V → ℤ) :
    (gram G w).toBilin' t (Pi.single v 1) = w v * t v - hit G v t := by
  rw [Matrix.toBilin'_apply', Matrix.mulVec_single_one, dotProduct]
  simp only [Matrix.col_apply]
  have hterm : ∀ i : V, t i * gram G w i v =
      (if i = v then w v * t v else 0) + (if G.Adj i v then -t i else 0) := by
    intro i
    simp only [gram, Matrix.of_apply]
    by_cases h : i = v
    · subst h
      simp [SimpleGraph.irrefl, mul_comm]
    · by_cases ha : G.Adj i v <;> simp [h, ha]
  have hhit : (∑ i : V, if G.Adj i v then -t i else 0) = -hit G v t := by
    rw [hit, SimpleGraph.neighborFinset_eq_filter, ← Finset.sum_neg_distrib, Finset.sum_filter]
    simp only [SimpleGraph.adj_comm]
  rw [Finset.sum_congr rfl (fun i _ => hterm i), Finset.sum_add_distrib, hhit, Finset.sum_ite_eq']
  simp only [Finset.mem_univ, ite_true, sub_eq_add_neg]

theorem symmetric (x y : V → ℤ) :
    (gram G w).toBilin' x y = (gram G w).toBilin' y x := by
  have hsym : (gram G w).IsSymm := by
    refine Matrix.IsSymm.ext fun i j => ?_
    by_cases h : i = j
    · subst h; simp [gram]
    · have h' : j ≠ i := Ne.symm h
      by_cases ha : G.Adj i j
      · have ha' : G.Adj j i := (SimpleGraph.adj_comm G i j).mp ha
        simp [gram, h, h', ha, ha']
      · have ha' : ¬ G.Adj j i := fun hh => ha ((SimpleGraph.adj_comm G i j).mpr hh)
        simp [gram, h, h', ha, ha']
  rw [Matrix.toBilin'_apply', Matrix.toBilin'_apply']
  exact hsym.dotProduct_mulVec_comm

/-- Replace each edge difference by its absolute value and discard negative
diagonal corrections. The latter do not contribute for vectors vanishing at `v`. -/
def mass (x y : V → ℤ) : ℤ :=
  (∑ i : V, ∑ j : V, if G.Adj i j then |x i - x j| * |y i - y j| else 0) +
    2 * ∑ i : V, max (w i - (G.degree i : ℤ)) 0 * (|x i| * |y i|)

theorem sandwich (v : V) (hw : ∀ i, i ≠ v → (G.degree i : ℤ) ≤ w i)
    (x y : V → ℤ) (hx : x v = 0) (hy : y v = 0) :
    2 * |(gram G w).toBilin' x y| ≤ mass G w x y ∧
      mass G w x y ≤ (gram G w).toBilin' x x + (gram G w).toBilin' y y := by
  classical
  have hpt : ∀ a b : ℤ, 2 * (|a| * |b|) ≤ a * a + b * b := by
    intro a b
    nlinarith [sq_nonneg (|a| - |b|), sq_abs a, sq_abs b]
  have hpair : ∀ i j : V,
      2 * (if G.Adj i j then |x i - x j| * |y i - y j| else 0)
        ≤ (if G.Adj i j then (x i - x j) * (x i - x j) else 0)
          + (if G.Adj i j then (y i - y j) * (y i - y j) else 0) := by
    intro i j
    split_ifs with h
    · exact hpt (x i - x j) (y i - y j)
    · norm_num
  have hterm : ∀ i : V, |(w i - (G.degree i : ℤ)) * (x i * y i)|
      ≤ max (w i - (G.degree i : ℤ)) 0 * (|x i| * |y i|) := by
    intro i
    by_cases h : i = v
    · subst h
      rw [hx, hy]
      simp
    · have hge : 0 ≤ w i - (G.degree i : ℤ) := by have := hw i h; linarith
      rw [abs_mul, abs_mul, abs_of_nonneg hge, max_eq_left hge]
  have hterm2 : ∀ i : V,
      4 * (max (w i - (G.degree i : ℤ)) 0 * (|x i| * |y i|))
        ≤ 2 * ((w i - (G.degree i : ℤ)) * (x i * x i))
          + 2 * ((w i - (G.degree i : ℤ)) * (y i * y i)) := by
    intro i
    by_cases h : i = v
    · subst h
      rw [hx, hy]
      simp
    · have hge : 0 ≤ w i - (G.degree i : ℤ) := by have := hw i h; linarith
      have h2 : (w i - (G.degree i : ℤ)) * (2 * (|x i| * |y i|))
          ≤ (w i - (G.degree i : ℤ)) * (x i * x i + y i * y i) :=
        mul_le_mul_of_nonneg_left (hpt (x i) (y i)) hge
      rw [max_eq_left hge]
      nlinarith [h2]
  -- Triangle inequality for the edge part.
  have hA : abs (∑ i : V, ∑ j : V,
        (if G.Adj i j then (x i - x j) * (y i - y j) else 0))
      ≤ ∑ i : V, ∑ j : V, (if G.Adj i j then |x i - x j| * |y i - y j| else 0) := by
    calc abs (∑ i : V, ∑ j : V,
            (if G.Adj i j then (x i - x j) * (y i - y j) else 0))
        ≤ ∑ i : V, abs (∑ j : V,
            (if G.Adj i j then (x i - x j) * (y i - y j) else 0)) :=
          Finset.abs_sum_le_sum_abs _ _
      _ ≤ ∑ i : V, ∑ j : V,
            abs (if G.Adj i j then (x i - x j) * (y i - y j) else 0) :=
          Finset.sum_le_sum fun i _ => Finset.abs_sum_le_sum_abs _ _
      _ = ∑ i : V, ∑ j : V, (if G.Adj i j then |x i - x j| * |y i - y j| else 0) := by
          refine Finset.sum_congr rfl fun i _ => Finset.sum_congr rfl fun j _ => ?_
          by_cases h : G.Adj i j
          · simp only [ite_eq_left h, abs_mul]
          · simp only [ite_eq_right h, abs_zero]
  -- Triangle inequality for the weight part.
  have hB : abs (∑ i : V, (w i - (G.degree i : ℤ)) * (x i * y i))
      ≤ ∑ i : V, max (w i - (G.degree i : ℤ)) 0 * (|x i| * |y i|) := by
    calc abs (∑ i : V, (w i - (G.degree i : ℤ)) * (x i * y i))
        ≤ ∑ i : V, abs ((w i - (G.degree i : ℤ)) * (x i * y i)) :=
          Finset.abs_sum_le_sum_abs _ _
      _ ≤ ∑ i : V, max (w i - (G.degree i : ℤ)) 0 * (|x i| * |y i|) :=
          Finset.sum_le_sum fun i _ => hterm i
  have hlow : 2 * |(gram G w).toBilin' x y| ≤ mass G w x y := by
    calc 2 * |(gram G w).toBilin' x y|
        = |2 * (gram G w).toBilin' x y| := by rw [abs_mul]; norm_num
      _ = |(∑ i : V, ∑ j : V, (if G.Adj i j then (x i - x j) * (y i - y j) else 0))
            + 2 * ∑ i : V, (w i - (G.degree i : ℤ)) * (x i * y i)| := by
          rw [energy G w x y]
      _ ≤ |(∑ i : V, ∑ j : V, (if G.Adj i j then (x i - x j) * (y i - y j) else 0))|
            + |2 * ∑ i : V, (w i - (G.degree i : ℤ)) * (x i * y i)| := abs_add_le _ _
      _ ≤ (∑ i : V, ∑ j : V, (if G.Adj i j then |x i - x j| * |y i - y j| else 0))
            + 2 * (∑ i : V, max (w i - (G.degree i : ℤ)) 0 * (|x i| * |y i|)) := by
          rw [abs_mul, abs_two]
          gcongr
      _ = mass G w x y := rfl
  -- Edge estimate, summed over all ordered pairs.
  have hC : 2 * (∑ i : V, ∑ j : V, (if G.Adj i j then |x i - x j| * |y i - y j| else 0))
      ≤ (∑ i : V, ∑ j : V, (if G.Adj i j then (x i - x j) * (x i - x j) else 0))
        + (∑ i : V, ∑ j : V, (if G.Adj i j then (y i - y j) * (y i - y j) else 0)) := by
    simp only [Finset.mul_sum, ← Finset.sum_add_distrib]
    exact Finset.sum_le_sum fun i _ => Finset.sum_le_sum fun j _ => hpair i j
  -- Weight estimate, summed over all vertices.
  have hD : 4 * (∑ i : V, max (w i - (G.degree i : ℤ)) 0 * (|x i| * |y i|))
      ≤ 2 * (∑ i : V, (w i - (G.degree i : ℤ)) * (x i * x i))
        + 2 * (∑ i : V, (w i - (G.degree i : ℤ)) * (y i * y i)) := by
    simp only [Finset.mul_sum, ← Finset.sum_add_distrib]
    exact Finset.sum_le_sum fun i _ => hterm2 i
  have hup : mass G w x y
      ≤ (gram G w).toBilin' x x + (gram G w).toBilin' y y := by
    have hmain : 2 * mass G w x y
        ≤ 2 * ((gram G w).toBilin' x x + (gram G w).toBilin' y y) := by
      simp only [mass, mul_add, energy]
      linarith [hC, hD]
    omega
  exact ⟨hlow, hup⟩

/-! ## Summing over cuts -/

omit [DecidableEq V] in
private lemma sum_swap4 (s : Finset ℕ) (X : ℕ → V → V → V → ℤ) :
    (∑ n ∈ s, ∑ r : V, ∑ i : V, ∑ j : V, X n r i j)
      = ∑ i : V, ∑ j : V, ∑ n ∈ s, ∑ r : V, X n r i j := by
  have h1 : ∀ n ∈ s, (∑ r : V, ∑ i : V, ∑ j : V, X n r i j)
      = ∑ i : V, ∑ r : V, ∑ j : V, X n r i j := fun n _ => Finset.sum_comm
  rw [Finset.sum_congr rfl h1, Finset.sum_comm]
  refine Finset.sum_congr rfl (fun i _ => ?_)
  have h2 : ∀ n ∈ s, (∑ r : V, ∑ j : V, X n r i j) = ∑ j : V, ∑ r : V, X n r i j :=
    fun n _ => Finset.sum_comm
  rw [Finset.sum_congr rfl h2, Finset.sum_comm]

omit [DecidableEq V] in
private lemma sum_swap3 (s : Finset ℕ) (X : ℕ → V → V → ℤ) :
    (∑ n ∈ s, ∑ r : V, ∑ i : V, X n r i) = ∑ i : V, ∑ n ∈ s, ∑ r : V, X n r i := by
  have h1 : ∀ n ∈ s, (∑ r : V, ∑ i : V, X n r i) = ∑ i : V, ∑ r : V, X n r i :=
    fun n _ => Finset.sum_comm
  rw [Finset.sum_congr rfl h1, Finset.sum_comm]

theorem coarea (v : V) (mark : V → V)
    (hm : ∀ i j, i ≠ v → j ≠ v → G.Adj i j → mark i = mark j)
    (Y Z : V → ℤ) (hZ : Z v = 0) (N : ℕ) (hn : ∀ i, Z i ≤ (N : ℤ)) :
    (∑ n ∈ Finset.range N, ∑ r : V, mass G w Y (cut mark Z n r)) ≤ mass G w Y Z := by
  classical
  have hhyp : ∀ i j : V, G.Adj i j → (mark i = mark j ∨ Z i = 0 ∨ Z j = 0) := by
    intro i j hadj
    by_cases hi : i = v
    · subst hi
      exact Or.inr (Or.inl hZ)
    · by_cases hj : j = v
      · subst hj
        exact Or.inr (Or.inr hZ)
      · exact Or.inl (hm i j hi hj hadj)
  have hVert : ∀ i : V, (∑ n ∈ Finset.range N, ∑ r : V, |cut mark Z n r i|) ≤ |Z i| := by
    have hzv : ∀ n : ℕ, ∀ r : V, gate mark n r v 0 = 0 := by
      intro n r
      simp [gate]
    intro i
    have h := layers mark i v (Z i) (Z v) N (hn i) (hn v) (Or.inr (Or.inr hZ))
    simpa [cut, hZ, hzv] using h
  have hEdge : ∀ i j : V, (∑ n ∈ Finset.range N, ∑ r : V,
        (if G.Adj i j then |Y i - Y j| * |cut mark Z n r i - cut mark Z n r j| else 0))
      ≤ (if G.Adj i j then |Y i - Y j| * |Z i - Z j| else 0) := by
    intro i j
    by_cases hadj : G.Adj i j
    · rw [ite_eq_left hadj]
      have hcongr : (∑ n ∈ Finset.range N, ∑ r : V,
            (if G.Adj i j then |Y i - Y j| * |cut mark Z n r i - cut mark Z n r j| else 0))
          = |Y i - Y j| * (∑ n ∈ Finset.range N, ∑ r : V,
              |cut mark Z n r i - cut mark Z n r j|) := by
        simp only [ite_eq_left hadj, ← Finset.mul_sum]
      rw [hcongr]
      refine mul_le_mul_of_nonneg_left ?_ (abs_nonneg _)
      simpa only [cut] using layers mark i j (Z i) (Z j) N (hn i) (hn j) (hhyp i j hadj)
    · rw [ite_eq_right hadj]
      simp only [ite_eq_right hadj, Finset.sum_const_zero]
      exact le_refl 0
  have hA : (∑ n ∈ Finset.range N, ∑ r : V, ∑ i : V, ∑ j : V,
        (if G.Adj i j then |Y i - Y j| * |cut mark Z n r i - cut mark Z n r j| else 0))
      ≤ ∑ i : V, ∑ j : V, (if G.Adj i j then |Y i - Y j| * |Z i - Z j| else 0) := by
    rw [sum_swap4]
    exact Finset.sum_le_sum fun i _ => Finset.sum_le_sum fun j _ => hEdge i j
  have hB : (∑ n ∈ Finset.range N, ∑ r : V, ∑ i : V,
        max (w i - (G.degree i : ℤ)) 0 * (|Y i| * |cut mark Z n r i|))
      ≤ ∑ i : V, max (w i - (G.degree i : ℤ)) 0 * (|Y i| * |Z i|) := by
    rw [sum_swap3]
    refine Finset.sum_le_sum (fun i _ => ?_)
    have hstep : ∀ n ∈ Finset.range N,
        (∑ r : V, max (w i - (G.degree i : ℤ)) 0 * (|Y i| * |cut mark Z n r i|))
          = max (w i - (G.degree i : ℤ)) 0 * (|Y i| * (∑ r : V, |cut mark Z n r i|)) := by
      intro n _
      rw [← Finset.mul_sum, ← Finset.mul_sum]
    rw [Finset.sum_congr rfl hstep, ← Finset.mul_sum, ← Finset.mul_sum]
    exact mul_le_mul_of_nonneg_left
      (mul_le_mul_of_nonneg_left (hVert i) (abs_nonneg _)) (le_max_right _ _)
  -- decomposition of the left hand side
  have hdecomp : (∑ n ∈ Finset.range N, ∑ r : V, mass G w Y (cut mark Z n r))
      = (∑ n ∈ Finset.range N, ∑ r : V, ∑ i : V, ∑ j : V,
            (if G.Adj i j then |Y i - Y j| * |cut mark Z n r i - cut mark Z n r j| else 0))
        + 2 * (∑ n ∈ Finset.range N, ∑ r : V, ∑ i : V,
            max (w i - (G.degree i : ℤ)) 0 * (|Y i| * |cut mark Z n r i|)) := by
    simp only [mass, Finset.sum_add_distrib, Finset.mul_sum]
  rw [hdecomp]
  exact add_le_add hA (mul_le_mul_of_nonneg_left hB (by norm_num))

/-- Compare `Z` with the scaled difference `Y` using a cut at each positive
height on each branch. Neither vector has a component at `v`. -/
theorem minimal (ht : G.IsTree) (v : V)
    (hw : ∀ i, i ≠ v → (G.degree i : ℤ) ≤ w i)
    (a b z : V → ℤ) (D : ℤ) (hz : 0 < z v) (he : a + b = Pi.single v 1)
    (hp : ∀ t, (gram G w).toBilin' t z = D * t v) :
    let s := z v
    let u : V → ℤ := Pi.single v 1
    let Y := s • (a - b) - (a v - b v) • z
    let Z := z - s • u
    (gram G w).toBilin' Z Z ≤ (gram G w).toBilin' Y Y := by
  classical
  dsimp only
  set s : ℤ := z v with hs
  set Y : V → ℤ := s • (a - b) - (a v - b v) • z with hY
  set Z : V → ℤ := z - s • Pi.single v (1 : ℤ) with hZ
  have hsv : 0 < s := by rw [hs]; exact hz
  have hZv : Z v = 0 := by
    rw [hZ]
    simp [hs]
  have hYv : Y v = 0 := by
    rw [hY]
    simp [hs]
    ring
  have stepA : ∀ t : V → ℤ, t v = 0 →
      (gram G w).toBilin' t Z = s * hit G v t := by
    intro t ht0
    have hzz : (gram G w).toBilin' t z = 0 := by
      rw [hp t, ht0, mul_zero]
    have hbu : (gram G w).toBilin' t (Pi.single v 1) = - hit G v t := by
      rw [boundary G w v t, ht0, mul_zero, zero_sub]
    have hsplit : (gram G w).toBilin' t Z
        = (gram G w).toBilin' t z
          - s * (gram G w).toBilin' t (Pi.single v 1) := by
      rw [hZ, map_sub, map_smul]
      simp
    rw [hsplit, hzz, hbu]
    ring
  have stepB : ∀ t : V → ℤ, t v = 0 → (hit G v t = 0 ∨ hit G v t = 1) →
      (gram G w).toBilin' t Z ≤ |(gram G w).toBilin' t Y| := by
    intro t ht0 hhit
    have hzz : (gram G w).toBilin' t z = 0 := by
      rw [hp t, ht0, mul_zero]
    have hbu : (gram G w).toBilin' t (Pi.single v 1) = 0
        ∨ (gram G w).toBilin' t (Pi.single v 1) = -1 := by
      have hb := boundary G w v t
      rw [ht0, mul_zero] at hb
      rcases hhit with h | h
      · left; rw [hb, h]; ring
      · right; rw [hb, h]; ring
    have hpar := parity (gram G w).toBilin' v a b z t hz he hzz hbu
    simpa [hZ, hY, hs] using hpar
  have hcutv : ∀ (mark : V → V) (n : ℕ) (r : V), cut mark Z n r v = 0 := by
    intro mark n r
    simp [cut, gate, hZv]
  obtain ⟨mark, hm1, hm2⟩ := branches G ht v
  set N : ℕ := ∑ i : V, (Z i).natAbs with hN
  have hn : ∀ i : V, Z i ≤ (N : ℤ) := by
    intro i
    rw [hN, Nat.cast_sum]
    exact le_trans Int.le_natAbs
      (Finset.single_le_sum (f := fun j : V => (((Z j).natAbs : ℕ) : ℤ))
        (fun j _ => Nat.cast_nonneg _) (Finset.mem_univ i))
  have hinc := incidence G v mark hm1 Z N hn
  have hhit01 : ∀ n r, hit G v (cut mark Z n r) = 0 ∨ hit G v (cut mark Z n r) = 1 :=
    hinc.1
  have hhitsum : hit G v Z
      ≤ ∑ n ∈ Finset.range N, ∑ r : V, hit G v (cut mark Z n r) := hinc.2
  have hpoint : ∀ (n : ℕ) (r : V),
      2 * (s * hit G v (cut mark Z n r)) ≤ mass G w Y (cut mark Z n r) := by
    intro n r
    have htv : cut mark Z n r v = 0 := hcutv mark n r
    have hA := stepA (cut mark Z n r) htv
    have hB := stepB (cut mark Z n r) htv (hhit01 n r)
    have hsw := (sandwich G w v hw Y (cut mark Z n r) hYv htv).1
    have hsym := symmetric G w (cut mark Z n r) Y
    have h1 : 2 * (s * hit G v (cut mark Z n r))
        = 2 * (gram G w).toBilin' (cut mark Z n r) Z := by rw [hA]
    rw [h1]
    calc 2 * (gram G w).toBilin' (cut mark Z n r) Z
        ≤ 2 * |(gram G w).toBilin' (cut mark Z n r) Y| := by linarith
      _ = 2 * |(gram G w).toBilin' Y (cut mark Z n r)| := by rw [hsym]
      _ ≤ mass G w Y (cut mark Z n r) := hsw
  have hsum_le : 2 * s * (∑ n ∈ Finset.range N, ∑ r : V, hit G v (cut mark Z n r))
      ≤ ∑ n ∈ Finset.range N, ∑ r : V, mass G w Y (cut mark Z n r) := by
    simp only [Finset.mul_sum]
    refine Finset.sum_le_sum (fun n _ => ?_)
    exact Finset.sum_le_sum (fun r _ => by have := hpoint n r; linarith)
  have hcoarea := coarea G w v mark hm2 Y Z hZv N hn
  have hsw2 := (sandwich G w v hw Y Z hYv hZv).2
  have hZZ : (gram G w).toBilin' Z Z = s * hit G v Z := stepA Z hZv
  have hstep : 2 * (s * hit G v Z)
      ≤ 2 * s * (∑ n ∈ Finset.range N, ∑ r : V, hit G v (cut mark Z n r)) := by
    have hle : s * hit G v Z
        ≤ s * (∑ n ∈ Finset.range N, ∑ r : V, hit G v (cut mark Z n r)) :=
      mul_le_mul_of_nonneg_left hhitsum (le_of_lt hsv)
    linarith
  -- parity bounds each cut, coarea sums them, and sandwich closes the chain
  have hfinal : 2 * (gram G w).toBilin' Z Z
      ≤ (gram G w).toBilin' Y Y + (gram G w).toBilin' Z Z := by
    calc 2 * (gram G w).toBilin' Z Z
        = 2 * (s * hit G v Z) := by rw [hZZ]
      _ ≤ 2 * s * (∑ n ∈ Finset.range N, ∑ r : V, hit G v (cut mark Z n r)) := hstep
      _ ≤ ∑ n ∈ Finset.range N, ∑ r : V, mass G w Y (cut mark Z n r) := hsum_le
      _ ≤ mass G w Y Z := hcoarea
      _ ≤ (gram G w).toBilin' Y Y + (gram G w).toBilin' Z Z := hsw2
  linarith

/-! ## Irreducibility -/

/-- If a summand vanishes at `v`, the energy identity forces its support to be
a union of branches with weight equal to degree at every member. -/
theorem rigid (v : V) (hw : ∀ i, i ≠ v → (G.degree i : ℤ) ≤ w i)
    (a b : V → ℤ) (he : a + b = Pi.single v 1) (ha : a v = 0)
    (hab : 0 ≤ (gram G w).toBilin' a b) :
    (∀ i, a i ≠ 0 → w i = (G.degree i : ℤ)) ∧
      ∀ i, a i ≠ 0 → ∀ j, G.Adj i j → j ≠ v → a j ≠ 0 := by
  have hsum : ∀ i, a i + b i = if i = v then (1 : ℤ) else 0 := by
    intro i
    simpa [Pi.single_apply] using congrFun he i
  have hneg : ∀ i, i ≠ v → b i = -a i := by
    intro i hi
    have h := hsum i
    rw [ite_eq_right hi] at h
    omega
  -- Coordinatewise, `(a i - a j) + (b i - b j)` is a difference of two `0/1` values.
  have hdelta : ∀ i j : V, (a i - a j) + (b i - b j) =
      (if i = v then (1 : ℤ) else 0) - (if j = v then (1 : ℤ) else 0) := by
    intro i j
    have hi := hsum i
    have hj := hsum j
    linarith
  have hdelta_bnd : ∀ i j : V, -1 ≤ (a i - a j) + (b i - b j) ∧
      (a i - a j) + (b i - b j) ≤ 1 := by
    intro i j
    rw [hdelta i j]
    by_cases hi : i = v <;> by_cases hj : j = v <;> simp [hi, hj]
  -- Integral bound: factors summing to `-1`, `0` or `1` have nonpositive product.
  have hsign : ∀ p q : ℤ, -1 ≤ p + q → p + q ≤ 1 → p * q ≤ 0 := by
    intro p q h1 h2
    rw [Int.mul_nonpos_iff]
    omega
  -- Every edge term is nonpositive.
  have hedge_term_np : ∀ i j : V,
      (if G.Adj i j then (a i - a j) * (b i - b j) else 0) ≤ 0 := by
    intro i j
    by_cases h : G.Adj i j
    · rw [ite_eq_left h]
      exact hsign _ _ (hdelta_bnd i j).1 (hdelta_bnd i j).2
    · rw [ite_eq_right h]
  -- Every diagonal/weight term is nonpositive.
  have hdiag_term_np : ∀ i : V, (w i - (G.degree i : ℤ)) * (a i * b i) ≤ 0 := by
    intro i
    by_cases hi : i = v
    · subst hi
      rw [ha]
      simp
    · have hw' : (0 : ℤ) ≤ w i - (G.degree i : ℤ) := by linarith [hw i hi]
      have hb' : a i * b i ≤ 0 := by
        rw [hneg i hi, mul_neg]
        exact neg_nonpos.mpr (mul_self_nonneg (a i))
      exact mul_nonpos_of_nonneg_of_nonpos hw' hb'
  -- The energy identity is a sum of nonpositive terms, while `0 ≤ B`.
  have hedge_np : (∑ i : V, ∑ j : V,
      if G.Adj i j then (a i - a j) * (b i - b j) else 0) ≤ 0 :=
    Finset.sum_nonpos fun i _ => Finset.sum_nonpos fun j _ => hedge_term_np i j
  have hdiag_np : (∑ i : V, (w i - (G.degree i : ℤ)) * (a i * b i)) ≤ 0 :=
    Finset.sum_nonpos fun i _ => hdiag_term_np i
  have hE := energy G w a b
  have hedge_z : (∑ i : V, ∑ j : V,
      if G.Adj i j then (a i - a j) * (b i - b j) else 0) = 0 := by linarith
  have hdiag_z : (∑ i : V, (w i - (G.degree i : ℤ)) * (a i * b i)) = 0 := by linarith
  -- A vanishing sum of nonpositive terms vanishes termwise.
  have term_zero : ∀ (f : V → ℤ), (∀ i, f i ≤ 0) → (∑ i, f i) = 0 → ∀ i, f i = 0 := by
    intro f hf h i
    exact ((Finset.sum_eq_zero_iff_of_nonpos (s := Finset.univ) (f := f)
      fun i _ => hf i).mp h) i (Finset.mem_univ i)
  have hedge_z' : ∀ i j : V,
      (if G.Adj i j then (a i - a j) * (b i - b j) else 0) = 0 := by
    have hrow : ∀ i : V, (∑ j : V,
        if G.Adj i j then (a i - a j) * (b i - b j) else 0) = 0 :=
      term_zero _ (fun i => Finset.sum_nonpos fun j _ => hedge_term_np i j) hedge_z
    intro i j
    exact term_zero _ (fun j => hedge_term_np i j) (hrow i) j
  have hdiag_z' : ∀ i : V, (w i - (G.degree i : ℤ)) * (a i * b i) = 0 :=
    term_zero _ (fun i => hdiag_term_np i) hdiag_z
  have hne : ∀ i, a i ≠ 0 → i ≠ v := fun i hai h => hai (by rw [h]; exact ha)
  constructor
  · intro i hai
    have hprod : a i * b i ≠ 0 := by
      rw [hneg i (hne i hai)]
      exact mul_ne_zero hai (neg_ne_zero.mpr hai)
    exact sub_eq_zero.mp (Or.resolve_right (mul_eq_zero.mp (hdiag_z' i)) hprod)
  · intro i hai j hadj hjv
    have hstep : a i - a j = 0 := by
      have h := hedge_z' i j
      rw [ite_eq_left hadj, hneg i (hne i hai), hneg j hjv] at h
      rcases mul_eq_zero.mp h with h | h <;> omega
    intro hja
    exact hai (by omega)

theorem vertex (ht : G.IsTree) (hp : ∀ a, a ≠ 0 → 0 < (gram G w).toBilin' a a)
    (hsmall : ∃! v, w v < (G.degree v : ℤ)) :
    ∃ u : V, ∀ a b : V → ℤ, a ≠ 0 → b ≠ 0 →
      a + b = Pi.single u 1 → (gram G w).toBilin' a b < 0 := by
  classical
  -- The diagonal value of the form on a unit vector.
  have hdiag : ∀ u : V,
      (gram G w).toBilin' (Pi.single u 1) (Pi.single u 1) = w u := by
    intro u
    rw [Matrix.toBilin'_apply]
    simp only [Pi.single_apply]
    rw [Finset.sum_eq_single u]
    · rw [Finset.sum_eq_single u]
      · simp [gram]
      · intro j _ hj; simp [hj]
      · intro h; exact absurd (Finset.mem_univ u) h
    · intro i _ hi; simp [hi]
    · intro h; exact absurd (Finset.mem_univ u) h
  by_cases hcase : ∃ u, w u ≤ 1
  · obtain ⟨u, hu⟩ := hcase
    refine ⟨u, fun a b ha hb he => ?_⟩
    refine small ((gram G w).toBilin' : LinearMap.BilinForm ℤ (V → ℤ))
      (symmetric G w) hp u ?_ a b ha hb he
    rw [hdiag u]
    exact hu
  · push Not at hcase
    -- All weights are at least two.  Use the unique bad vertex `v`.
    obtain ⟨v, _, hvuniq⟩ := hsmall
    have hw : ∀ i, i ≠ v → (G.degree i : ℤ) ≤ w i := by
      intro i hi
      by_contra h
      push Not at h
      exact hi (hvuniq i h)
    -- Contradiction from a vector vanishing at `v`.
    have key : ∀ f g : V → ℤ, f ≠ 0 → f + g = Pi.single v 1 → f v = 0 →
        0 ≤ (gram G w).toBilin' f g → False := by
      intro f g hf he hfv hfg
      obtain ⟨hweight, hclosed⟩ := rigid G w v hw f g he hfv hfg
      have hne : ∃ i, f i ≠ 0 := by
        by_contra h
        simp only [not_exists, ne_eq, not_not] at h
        exact hf (funext h)
      obtain ⟨i0, hi0⟩ := hne
      obtain ⟨i, hi, hdeg⟩ :=
        leaf G ht v {i | f i ≠ 0} (by simp [hfv]) ⟨i0, hi0⟩ hclosed
      have hwi : w i = 1 := by rw [hweight i hi, hdeg]; norm_num
      have := hcase i
      omega
    refine ⟨v, fun a b ha hb he => ?_⟩
    by_contra hcon
    push Not at hcon
    obtain ⟨z, D, hD, hzv, hpz⟩ := potential (gram G w) v hp
    have hmin := minimal G w ht v hw a b z D hzv he hpz
    have hdisc := discriminant ((gram G w).toBilin' : LinearMap.BilinForm ℤ (V → ℤ))
      v a b z D hD hzv (symmetric G w) he hpz hcon hmin
    rcases hdisc with h | h
    · exact key a b ha he h hcon
    · exact key b a hb (by rw [add_comm]; exact he) h (by rw [symmetric G w b a]; exact hcon)

end TreeProof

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
  classical
  -- Identify `V →₀ ℤ` with `V → ℤ` through `Finsupp.equivFunOnFinite`.
  have hform : ∀ a b : V →₀ ℤ, wForm G w a b =
      (TreeProof.gram G w).toBilin' (Finsupp.equivFunOnFinite a)
        (Finsupp.equivFunOnFinite b) := by
    intro a b
    rw [wForm, Matrix.toBilin'_apply]
    refine Finset.sum_congr rfl fun i _ => Finset.sum_congr rfl fun j _ => ?_
    simp only [TreeProof.gram, Matrix.of_apply, formKernel, Finsupp.equivFunOnFinite_apply]
    ring
  -- Transfer positive definiteness to functions on `V`.
  have hzero : Finsupp.equivFunOnFinite (0 : V →₀ ℤ) = (0 : V → ℤ) := by
    ext i; simp
  have hpos' : ∀ a : V → ℤ, a ≠ 0 → 0 < (TreeProof.gram G w).toBilin' a a := by
    intro a ha
    have hne : Finsupp.equivFunOnFinite.symm a ≠ 0 := by
      intro h
      apply ha
      rw [← Equiv.apply_symm_apply Finsupp.equivFunOnFinite a, h, hzero]
    have h := hpos (Finsupp.equivFunOnFinite.symm a) hne
    rw [hform, Equiv.apply_symm_apply] at h
    exact h
  obtain ⟨u, hu⟩ := TreeProof.vertex G w htree hpos' hsmall
  refine ⟨u, ?_⟩
  rintro ⟨a, b, ha, hb, heq, hnn⟩
  have hne : ∀ f : V →₀ ℤ, f ≠ 0 → Finsupp.equivFunOnFinite f ≠ 0 :=
    fun f hf h => hf (Finsupp.equivFunOnFinite.injective (by rw [h, hzero]))
  have hsingle : Finsupp.equivFunOnFinite (Finsupp.single u (1 : ℤ)) = Pi.single u 1 := by
    ext i
    by_cases h : i = u <;> simp [h]
  have hadd : Finsupp.equivFunOnFinite (a + b) =
      Finsupp.equivFunOnFinite a + Finsupp.equivFunOnFinite b := by
    ext i; simp
  have he' : Finsupp.equivFunOnFinite a + Finsupp.equivFunOnFinite b =
      Pi.single u 1 := by
    rw [← hsingle, ← hadd, ← heq]
  have hlt := hu (Finsupp.equivFunOnFinite a) (Finsupp.equivFunOnFinite b) (hne a ha) (hne b hb) he'
  rw [← hform a b] at hlt
  linarith

/-- Existence and uniqueness single out different weighted trees, even among
positive definite integral lattices. -/
theorem separation :
    let G := SimpleGraph.pathGraph 5
    let w : Fin 5 → ℤ := ![3, 1, 5, 1, 3]
    G.IsTree ∧ (∀ a : Fin 5 →₀ ℤ, a ≠ 0 → 0 < wForm G w a a) ∧
      (∃ v, w v < (G.degree v : ℤ)) ∧ ¬ (∃! v, w v < (G.degree v : ℤ)) := by
  have hform : ∀ a : Fin 5 →₀ ℤ, wForm (SimpleGraph.pathGraph 5) ![3, 1, 5, 1, 3] a a
      = (a 1 - a 0 - a 2)^2 + (a 3 - a 2 - a 4)^2 + (a 0 - a 2)^2 + (a 4 - a 2)^2
        + (a 0)^2 + (a 2)^2 + (a 4)^2 := by
    intro a
    simp [wForm, Fin.sum_univ_succ, formKernel, SimpleGraph.pathGraph_adj]
    ring
  let G := SimpleGraph.pathGraph 5
  let w : Fin 5 → ℤ := ![3, 1, 5, 1, 3]
  have h₁ : w 1 < (G.degree 1 : ℤ) := by decide
  have h₃ : w 3 < (G.degree 3 : ℤ) := by decide
  refine ⟨SimpleGraph.isTree_pathGraph_add_one 4, ?_, ⟨1, h₁⟩, ?_⟩
  · intro a ha
    rw [hform]
    by_contra! h
    have s₁ := sq_nonneg (a 1 - a 0 - a 2)
    have s₂ := sq_nonneg (a 3 - a 2 - a 4)
    have s₃ := sq_nonneg (a 0 - a 2)
    have s₄ := sq_nonneg (a 4 - a 2)
    have s₅ := sq_nonneg (a 0)
    have s₆ := sq_nonneg (a 2)
    have s₇ := sq_nonneg (a 4)
    have h0 : a 0 = 0 := sq_eq_zero_iff.mp (by omega)
    have h2 : a 2 = 0 := sq_eq_zero_iff.mp (by omega)
    have h4 : a 4 = 0 := sq_eq_zero_iff.mp (by omega)
    have h1 : a 1 - a 0 - a 2 = 0 := sq_eq_zero_iff.mp (by omega)
    have h3 : a 3 - a 2 - a 4 = 0 := sq_eq_zero_iff.mp (by omega)
    apply ha
    ext i
    fin_cases i <;> simp <;> omega
  · rintro ⟨v, _, hu⟩
    exact absurd ((hu 1 h₁).trans (hu 3 h₃).symm) (by decide)

end Swarm
