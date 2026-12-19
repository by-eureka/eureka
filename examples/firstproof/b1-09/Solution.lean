import Mathlib

/-!
# A degree-ten test for multiplicative tensor rescalings

First Proof, batch 1, problem 9. See `Swarm.proposal` below for the full statement.
The stronger `TensorProof.single` fixes both the degree and the output dimension, and
exhibits a point of the generic locus. It works for any finite index set of size at least two.

For each of three modes we test whether two slices of the scaling tensor have constant
ratio on nonconstant triples. A five-by-five minor of the observed tensor measures one
such equality up to a generically nonzero coefficient. A two-colour specialization proves
nonvanishing even when the labels overlap. Summing the squared minors yields one equation.
-/

namespace TensorProof

/-! ## Reindexing the three modes

Move the distinguished row into position, accounting for the sign of the permutation. -/

def turn {I : Type} (k : Fin 3) (a b c d : I) : I × I × I × I :=
  if k = 0 then (a, b, c, d) else if k = 1 then (b, a, c, d) else (b, c, a, d)

def orient {I R : Type} (k : Fin 3) (L : I → I → I → I → R) (a b c d : I) : R :=
  if k = 0 then L a b c d else if k = 1 then L b a c d else L b c a d

def signed {R : Type} [Neg R] (k : Fin 3) (x : R) : R := if k = 1 then -x else x

abbrev Coord (I : Type) := (I × I × I × I) × (Fin 3 × Fin 3 × Fin 3 × Fin 3)

noncomputable def samples {I : Type} (A : I → Matrix (Fin 3) (Fin 4) ℝ)
    (L : I → I → I → I → ℝ) (p : Coord I) : ℝ :=
  L p.1.1 p.1.2.1 p.1.2.2.1 p.1.2.2.2 *
    (Matrix.of ![A p.1.1 p.2.1, A p.1.2.1 p.2.2.1,
      A p.1.2.2.1 p.2.2.2.1, A p.1.2.2.2 p.2.2.2.2]).det

theorem axis {I : Type} (k : Fin 3) (A : I → Matrix (Fin 3) (Fin 4) ℝ)
    (L : I → I → I → I → ℝ) (a b c d : I) (i j l m : Fin 3) :
    signed k (samples A L (turn k a b c d, turn k i j l m)) =
      orient k L a b c d * (Matrix.of ![A a i, A b j, A c l, A d m]).det := by
  have hswap : ∀ (r0 r1 r2 r3 : Fin 4 → ℝ),
      (Matrix.of ![r1, r0, r2, r3]).det = - (Matrix.of ![r0, r1, r2, r3]).det := by
    intro r0 r1 r2 r3
    have h := Matrix.det_permute (Equiv.swap (0 : Fin 4) 1) (Matrix.of ![r0, r1, r2, r3])
    rw [show (Matrix.of ![r0, r1, r2, r3]).submatrix (⇑(Equiv.swap (0 : Fin 4) 1)) id
        = Matrix.of ![r1, r0, r2, r3] from by
          ext i j
          fin_cases i <;> simp [Matrix.submatrix_apply, Equiv.swap_apply_def]] at h
    rw [h, Equiv.Perm.sign_swap (by decide)]
    norm_num
  have hcyc : ∀ (r0 r1 r2 r3 : Fin 4 → ℝ),
      (Matrix.of ![r1, r2, r0, r3]).det = (Matrix.of ![r0, r1, r2, r3]).det := by
    intro r0 r1 r2 r3
    have h := Matrix.det_permute (Equiv.swap (0 : Fin 4) 1 * Equiv.swap (1 : Fin 4) 2)
      (Matrix.of ![r0, r1, r2, r3])
    rw [show (Matrix.of ![r0, r1, r2, r3]).submatrix
          (⇑(Equiv.swap (0 : Fin 4) 1 * Equiv.swap (1 : Fin 4) 2)) id
          = Matrix.of ![r1, r2, r0, r3] from by
          ext i j
          fin_cases i <;> simp [Matrix.submatrix_apply, Equiv.swap_apply_def]] at h
    rw [h, show Equiv.Perm.sign (Equiv.swap (0 : Fin 4) 1 * Equiv.swap (1 : Fin 4) 2)
        = 1 from by decide]
    norm_num
  fin_cases k
  · simp [signed, orient, turn, samples]
  · simp [signed, orient, turn, samples, hswap (A a i) (A b j) (A c l) (A d m)]
  · simp [signed, orient, turn, samples, hcyc (A a i) (A b j) (A c l) (A d m)]

/-! ## Recovering the factors

Compare every nonconstant triple with the reference triple `(a,b,b)`. -/

def Cross {I : Type} (L : I → I → I → I → ℝ) : Prop :=
  ∀ a b x y z, a ≠ b → ¬ (x = y ∧ y = z) →
    L a x y z * L b a b b = L b x y z * L a a b b

theorem ratios {I : Type} [Nonempty I] (L : I → I → I → I → ℝ)
    (hL : ∀ a b c d, L a b c d ≠ 0 ↔ ¬ (a = b ∧ b = c ∧ c = d)) (hc : Cross L) :
    ∃ u : I → ℝ, (∀ i, u i ≠ 0) ∧
      ∀ a e b c d, ¬ (b = c ∧ c = d) → L a b c d * u e = L e b c d * u a := by
  classical
  let o : I := Classical.arbitrary I
  let u : I → ℝ := fun a => if a = o then 1 else L a a o o / L o a o o
  have hu_ne : ∀ a, u a ≠ 0 := by
    intro a
    by_cases ha : a = o
    · simp only [u, ite_eq_left ha]; exact one_ne_zero
    · have h1 : L a a o o ≠ 0 :=
        (hL a a o o).mpr (by intro h; exact ha h.2.1)
      have h2 : L o a o o ≠ 0 :=
        (hL o a o o).mpr (by intro h; exact ha h.2.1)
      simp only [u, ite_eq_right ha]
      exact div_ne_zero h1 h2
  have key : ∀ a b c d, ¬ (b = c ∧ c = d) → L a b c d = L o b c d * u a := by
    intro a b c d htri
    by_cases ha : a = o
    · rw [ha]
      simp only [u, ite_eq_left rfl, mul_one]
    · have h1 : L o a o o ≠ 0 :=
        (hL o a o o).mpr (by intro h; exact ha h.2.1)
      have h2 : L a a o o ≠ 0 :=
        (hL a a o o).mpr (by intro h; exact ha h.2.1)
      have hcross : L a b c d * L o a o o = L o b c d * L a a o o :=
        hc a o b c d ha htri
      simp only [u, ite_eq_right ha]
      field_simp
      linarith [hcross]
  refine ⟨u, hu_ne, ?_⟩
  intro a e b c d htri
  rw [key a b c d htri, key e b c d htri]
  ring

/-- After dividing out three factors, change coordinates one at a time while keeping
at least one of the other labels different from the last label. -/
theorem glue {I : Type} [Nontrivial I] (L : I → I → I → I → ℝ)
    (hL : ∀ a b c d, L a b c d ≠ 0 ↔ ¬ (a = b ∧ b = c ∧ c = d))
    (u v w : I → ℝ) (hu : ∀ a, u a ≠ 0) (hv : ∀ b, v b ≠ 0) (hw : ∀ c, w c ≠ 0)
    (h₁ : ∀ a e b c d, ¬ (b = c ∧ c = d) → L a b c d * u e = L e b c d * u a)
    (h₂ : ∀ b e a c d, ¬ (a = c ∧ c = d) → L a b c d * v e = L a e c d * v b)
    (h₃ : ∀ c e a b d, ¬ (a = b ∧ b = d) → L a b c d * w e = L a b e d * w c) :
    ∃ x : I → ℝ, (∀ i, x i ≠ 0) ∧ ∀ a b c d, ¬ (a = b ∧ b = c ∧ c = d) →
      L a b c d = u a * v b * w c * x d := by
  classical
  have hden : ∀ a b c, u a * v b * w c ≠ 0 := fun a b c =>
    mul_ne_zero (mul_ne_zero (hu a) (hv b)) (hw c)
  -- The normalized value `L a b c d / (u a * v b * w c)` is invariant in `a` as long as
  -- the (b, c, d) part is not constant.
  have key1 : ∀ a e b c d, ¬ (b = c ∧ c = d) →
      L a b c d / (u a * v b * w c) = L e b c d / (u e * v b * w c) := by
    intro a e b c d h
    rw [div_eq_div_iff (hden a b c) (hden e b c)]
    linear_combination (v b * w c) * h₁ a e b c d h
  have key2 : ∀ b e a c d, ¬ (a = c ∧ c = d) →
      L a b c d / (u a * v b * w c) = L a e c d / (u a * v e * w c) := by
    intro b e a c d h
    rw [div_eq_div_iff (hden a b c) (hden a e c)]
    linear_combination (u a * w c) * h₂ b e a c d h
  have key3 : ∀ c e a b d, ¬ (a = b ∧ b = d) →
      L a b c d / (u a * v b * w c) = L a b e d / (u a * v b * w e) := by
    intro c e a b d h
    rw [div_eq_div_iff (hden a b c) (hden a b e)]
    linear_combination (u a * v b) * h₃ c e a b d h
  choose p hp using fun d : I => exists_ne d
  -- The candidate `x d` is the normalized value at the base point `(p d, p d, p d, d)`.
  let x : I → ℝ := fun d => L (p d) (p d) (p d) d / (u (p d) * v (p d) * w (p d))
  have hx : ∀ d, x d ≠ 0 := by
    intro d
    show L (p d) (p d) (p d) d / (u (p d) * v (p d) * w (p d)) ≠ 0
    refine div_ne_zero ((hL _ _ _ _).2 ?_) (hden _ _ _)
    intro h
    exact hp d h.2.2
  refine ⟨x, hx, ?_⟩
  intro a b c d h
  have main : L a b c d / (u a * v b * w c) = x d := by
    show L a b c d / (u a * v b * w c)
      = L (p d) (p d) (p d) d / (u (p d) * v (p d) * w (p d))
    have hpd : p d ≠ d := hp d
    -- Move the first two coordinates to the base point, when the first move is legal.
    have pre : ∀ x y z, ¬ (y = z ∧ z = d) →
        L x y z d / (u x * v y * w z)
          = L (p d) (p d) z d / (u (p d) * v (p d) * w z) := by
      intro x y z hyz
      calc L x y z d / (u x * v y * w z)
          = L (p d) y z d / (u (p d) * v y * w z) := key1 x (p d) y z d hyz
        _ = L (p d) (p d) z d / (u (p d) * v (p d) * w z) :=
            key2 y (p d) (p d) z d (fun hh => hpd (hh.1.trans hh.2))
    -- The third coordinate is still free, so its move only needs `p d ≠ d`.
    have last : ∀ z, L (p d) (p d) z d / (u (p d) * v (p d) * w z)
        = L (p d) (p d) (p d) d / (u (p d) * v (p d) * w (p d)) :=
      fun z => key3 z (p d) (p d) (p d) d (fun hh => hpd hh.2)
    by_cases hbcd : b = c ∧ c = d
    · -- `b = c = d` forces `a ≠ d`, so change `b` first, then `a`.
      rw [hbcd.1, hbcd.2] at h ⊢
      have ha : a ≠ d := fun hh => h ⟨hh, rfl, rfl⟩
      calc L a d d d / (u a * v d * w d)
          = L a (p d) d d / (u a * v (p d) * w d) :=
            key2 d (p d) a d d (fun hh => ha hh.1)
        _ = L (p d) (p d) d d / (u (p d) * v (p d) * w d) :=
            key1 a (p d) (p d) d d (fun hh => hpd hh.1)
        _ = L (p d) (p d) (p d) d / (u (p d) * v (p d) * w (p d)) := last d
    · calc L a b c d / (u a * v b * w c)
          = L (p d) (p d) c d / (u (p d) * v (p d) * w c) := pre a b c hbcd
        _ = L (p d) (p d) (p d) d / (u (p d) * v (p d) * w (p d)) := last c
  rw [div_eq_iff (hden a b c)] at main
  rw [main]
  ring

/-- The three families of ratio tests characterize the product on the required support. -/
theorem algebra {I : Type} [Nontrivial I] (L : I → I → I → I → ℝ)
    (hL : ∀ a b c d, L a b c d ≠ 0 ↔ ¬ (a = b ∧ b = c ∧ c = d)) :
    (∀ k : Fin 3, Cross (orient k L)) ↔
      ∃ u v w x : I → ℝ, (∀ i, u i ≠ 0) ∧ (∀ i, v i ≠ 0) ∧ (∀ i, w i ≠ 0) ∧
        (∀ i, x i ≠ 0) ∧ ∀ a b c d, ¬ (a = b ∧ b = c ∧ c = d) →
          L a b c d = u a * v b * w c * x d := by
  classical
  -- Permuting the indices preserves the "non-constant" side condition.
  have hL1 : ∀ a b c d : I,
      (fun b a c d => L a b c d) a b c d ≠ 0 ↔ ¬ (a = b ∧ b = c ∧ c = d) := by
    intro a b c d
    rw [hL b a c d]
    constructor <;> (intro h ⟨h1, h2, h3⟩; exact h ⟨h1.symm, h1.trans h2, h3⟩)
  have hL2 : ∀ a b c d : I,
      (fun c a b d => L a b c d) a b c d ≠ 0 ↔ ¬ (a = b ∧ b = c ∧ c = d) := by
    intro a b c d
    rw [hL b c a d]
    constructor
    · intro h ⟨h1, h2, h3⟩; exact h ⟨h2, h2.symm.trans h1.symm, h1.trans (h2.trans h3)⟩
    · intro h ⟨h1, h2, h3⟩; exact h ⟨h2.symm.trans h1.symm, h1, h2.trans h3⟩
  constructor
  · intro hc
    have hc0 : Cross L := by simpa [Cross, orient] using hc 0
    have hc1 : Cross (fun b a c d => L a b c d) := by simpa [Cross, orient] using hc 1
    have hc2 : Cross (fun c a b d => L a b c d) := by simpa [Cross, orient] using hc 2
    obtain ⟨u, hu, h1⟩ := ratios L hL hc0
    obtain ⟨v, hv, h2⟩ := ratios (fun b a c d => L a b c d) hL1 hc1
    obtain ⟨w, hw, h3⟩ := ratios (fun c a b d => L a b c d) hL2 hc2
    obtain ⟨X, hX, hfac⟩ := glue L hL u v w hu hv hw h1 h2 h3
    exact ⟨u, v, w, X, hu, hv, hw, hX, hfac⟩
  · rintro ⟨u, v, w, X, hu, hv, hw, hX, hfac⟩
    have key0 : Cross L := by
      intro a b p q r hab htri
      have e1 := hfac a p q r (by rintro ⟨h1, h2, h3⟩; exact htri ⟨h2, h3⟩)
      have e2 := hfac b a b b (by rintro ⟨h1, h2, h3⟩; exact hab h1.symm)
      have e3 := hfac b p q r (by rintro ⟨h1, h2, h3⟩; exact htri ⟨h2, h3⟩)
      have e4 := hfac a a b b (by rintro ⟨h1, h2, h3⟩; exact hab h2)
      rw [e1, e2, e3, e4]
      ring
    have key1 : Cross (fun a b c d => L b a c d) := by
      intro a b p q r hab htri
      have e1 := hfac p a q r (by rintro ⟨h1, h2, h3⟩; exact htri ⟨h1.trans h2, h3⟩)
      have e2 := hfac a b b b (by rintro ⟨h1, h2, h3⟩; exact hab h1)
      have e3 := hfac p b q r (by rintro ⟨h1, h2, h3⟩; exact htri ⟨h1.trans h2, h3⟩)
      have e4 := hfac a a b b (by rintro ⟨h1, h2, h3⟩; exact hab h2)
      dsimp only
      rw [e1, e2, e3, e4]
      ring
    have key2 : Cross (fun a b c d => L b c a d) := by
      intro a b p q r hab htri
      have e1 := hfac p q a r (by rintro ⟨h1, h2, h3⟩; exact htri ⟨h1, h2.trans h3⟩)
      have e2 := hfac a b b b (by rintro ⟨h1, h2, h3⟩; exact hab h1)
      have e3 := hfac p q b r (by rintro ⟨h1, h2, h3⟩; exact htri ⟨h1, h2.trans h3⟩)
      have e4 := hfac a b a b (by rintro ⟨h1, h2, h3⟩; exact hab h1)
      dsimp only
      rw [e1, e2, e3, e4]
      ring
    intro k
    fin_cases k
    · simpa [Cross, orient] using key0
    · simpa [Cross, orient] using key1
    · simpa [Cross, orient] using key2

/-- A supported scaling which fails a ratio test will certify the final degree is exact. -/
theorem separates (I : Type) [Nontrivial I] :
    ∃ L : I → I → I → I → ℝ, (∀ a b c d, L a b c d ≠ 0 ↔ ¬ (a = b ∧ b = c ∧ c = d)) ∧
      ¬ (∀ k : Fin 3, Cross (orient k L)) := by
  classical
  obtain ⟨a, b, hab⟩ := exists_pair_ne I
  let L : I → I → I → I → ℝ := fun i j k l =>
    if i = j ∧ j = k ∧ k = l then 0 else if i = a ∧ j = b then 2 else 1
  refine ⟨L, ?_, ?_⟩
  · intro p q r s
    simp only [L]
    constructor
    · intro hne htri
      rw [ite_eq_left htri] at hne
      exact hne rfl
    · intro htri
      rw [ite_eq_right htri]
      split_ifs with h2
      · norm_num
      · norm_num
  · intro hcross
    have hspec := hcross 0 a b b a a hab (by simp [Ne.symm hab])
    simp only [orient, L] at hspec
    simp [hab, Ne.symm hab] at hspec

/-! ## A minor that detects a ratio

Before scaling, all five rows lie in the image of a four-dimensional space. -/

theorem rank (r u v w : Fin 5 → Fin 4 → ℝ) :
    (Matrix.of fun i j ↦ (Matrix.of ![r i, u j, v j, w j]).det).det = 0 := by
  classical
  -- The map sending a row `x` to the five determinants `j ↦ det [x; u j; v j; w j]`
  -- is linear, because the determinant is linear in its first row.
  let L : (Fin 4 → ℝ) →ₗ[ℝ] (Fin 5 → ℝ) :=
    { toFun := fun x j ↦
        (Matrix.of ![0, u j, v j, w j] : Matrix (Fin 4) (Fin 4) ℝ).updateRow 0 x |>.det
      map_add' := by
        intro x y
        ext j
        exact Matrix.det_updateRow_add _ _ _ _
      map_smul' := by
        intro c x
        ext j
        simpa using
          Matrix.det_updateRow_smul
            (Matrix.of ![0, u j, v j, w j] : Matrix (Fin 4) (Fin 4) ℝ) 0 c x }
  -- Replacing the first row of `![0, u j, v j, w j]` recovers `![r i, u j, v j, w j]`.
  have hrow : ∀ (i j : Fin 5),
      (Matrix.of ![r i, u j, v j, w j] : Matrix (Fin 4) (Fin 4) ℝ)
        = (Matrix.of ![0, u j, v j, w j] : Matrix (Fin 4) (Fin 4) ℝ).updateRow 0 (r i) := by
    intro i j
    have h : (![r i, u j, v j, w j] : Fin 4 → Fin 4 → ℝ)
        = Function.update ![0, u j, v j, w j] 0 (r i) := by
      funext a
      fin_cases a <;> simp
    rw [h]
    rfl
  -- Hence the rows of the matrix are the images `L (r i)` of the five vectors `r i`.
  have hM : (Matrix.of fun i j ↦ (Matrix.of ![r i, u j, v j, w j]).det)
      = Matrix.of fun i j ↦ L (r i) j := by
    ext i j
    rw [Matrix.of_apply, Matrix.of_apply]
    exact congrArg Matrix.det (hrow i j)
  rw [hM]
  refine Matrix.det_eq_zero_of_not_linearIndependent_rows ?_
  intro h
  have hr : LinearIndependent ℝ r := LinearIndependent.of_comp L h
  have hc := hr.fintype_card_le_finrank
  simp at hc

/-- Divide out the common row scales. Only the last column changes. Its contribution
is the difference of the two relative scales times the marked determinant. -/
theorem scale (M : Matrix (Fin 5) (Fin 5) ℝ) (r s q t : ℝ) (hr : r ≠ 0) (hs : s ≠ 0)
    (hM : M.det = 0)
    (hc : (Matrix.of fun i j ↦
      if j = (4 : Fin 5) then (if i.val < 3 then M i j else 0) else M i j).det ≠ 0) :
    (Matrix.of fun i j ↦
      (if j = (4 : Fin 5) then (if i.val < 3 then q else t)
        else (if i.val < 3 then r else s)) * M i j).det = 0 ↔ r * t = s * q := by
  set d : Fin 5 → ℝ := fun i => if i.val < 3 then r else s with hd
  set p : Fin 5 → ℝ := fun i => if i.val < 3 then M i 4 else 0 with hp
  set C : Matrix (Fin 5) (Fin 5) ℝ := M.updateCol 4 p with hC
  set B : Matrix (Fin 5) (Fin 5) ℝ :=
    M.updateCol 4 ((t / s) • (fun i => M i 4) + (q / r - t / s) • p) with hB
  have hCc : (Matrix.of fun i j =>
      if j = (4 : Fin 5) then (if i.val < 3 then M i j else 0) else M i j) = C := by
    ext i j
    by_cases hj : j = (4 : Fin 5) <;> simp [hC, hp, hj]
  have hCdet : C.det ≠ 0 := by rw [← hCc]; exact hc
  have hself : M.updateCol 4 (fun i => M i 4) = M := Matrix.updateCol_eq_self M 4
  have hBdet : B.det = (q / r - t / s) * C.det := by
    rw [hB, Matrix.det_updateCol_add, Matrix.det_updateCol_smul, Matrix.det_updateCol_smul,
      hself, ← hC, hM]
    ring
  have hprod : (∏ i : Fin 5, d i) ≠ 0 := by
    rw [Finset.prod_ne_zero_iff]
    intro i _
    simp only [hd]
    split_ifs
    exacts [hr, hs]
  have hN : (Matrix.of fun i j =>
      (if j = (4 : Fin 5) then (if i.val < 3 then q else t)
        else (if i.val < 3 then r else s)) * M i j)
      = Matrix.of fun i j => d i * B i j := by
    ext i j
    simp only [Matrix.of_apply, hd, hB, Matrix.updateCol_apply, Pi.add_apply,
      Pi.smul_apply, smul_eq_mul, hp]
    by_cases hj : j = (4 : Fin 5) <;> by_cases hi : i.val < 3 <;> simp [hj, hi]
    all_goals field_simp
    all_goals ring
  have hNdet : (Matrix.of fun i j =>
      (if j = (4 : Fin 5) then (if i.val < 3 then q else t)
        else (if i.val < 3 then r else s)) * M i j).det
      = (∏ i : Fin 5, d i) * B.det := by
    rw [hN, Matrix.det_mul_column]
  rw [hNdet, hBdet]
  simp [hprod, hCdet, sub_eq_zero, div_eq_div_iff hr hs, mul_comm, eq_comm]

/-! ## Nonvanishing of the coefficient

A trial selects two moving labels and a triple of fixed labels. For its first four columns
we can choose the rows of the fixed labels. The fifth column always uses the reference
triple. The marker zeros the bottom two entries of that column. -/

section

structure Trial (I : Type) where
  a : I
  b : I
  x : I
  y : I
  z : I
  deriving Fintype

variable {I R : Type}

def Trial.valid (t : Trial I) : Prop := t.a ≠ t.b ∧ ¬ (t.x = t.y ∧ t.y = t.z)

abbrev Pick := Fin 4 → Fin 3 × Fin 3 × Fin 3

def mover (t : Trial I) (i : Fin 5) : I := if i.val < 3 then t.a else t.b

def row (i : Fin 5) : Fin 3 := ![0, 1, 2, 0, 2] i

def others (t : Trial I) (j : Fin 5) : I × I × I :=
  if j = 4 then (t.a, t.b, t.b) else (t.x, t.y, t.z)

def chooseRows (p : Pick) (j : Fin 5) : Fin 3 × Fin 3 × Fin 3 :=
  if h : j.val < 4 then p ⟨j.val, h⟩ else (2, 2, 1)

def block [CommRing R] (t : Trial I) (p : Pick) (A : I → Matrix (Fin 3) (Fin 4) R) :
    Matrix (Fin 5) (Fin 5) R :=
  Matrix.of fun i j ↦
    (Matrix.of ![A (mover t i) (row i), A (others t j).1 (chooseRows p j).1,
      A (others t j).2.1 (chooseRows p j).2.1,
      A (others t j).2.2 (chooseRows p j).2.2]).det

def marker [Zero R] (M : Matrix (Fin 5) (Fin 5) R) : Matrix (Fin 5) (Fin 5) R :=
  Matrix.of fun i j ↦ if j = 4 then (if i.val < 3 then M i j else 0) else M i j

def coeff [CommRing R] (t : Trial I) (p : Pick) (A : I → Matrix (Fin 3) (Fin 4) R) : R :=
  (marker (block t p A)).det

theorem specialize [CommRing R] (t : Trial I) (p : Pick) (A : I → Matrix (Fin 3) (Fin 4) R)
    (f : R →+* ℝ) :
    f (coeff t p A) = coeff t p (fun i ↦ (A i).map f) := by
  have hblock : ∀ i j, f (block t p A i j) = block t p (fun i ↦ (A i).map f) i j := by
    intro i j
    simp only [block, Matrix.of_apply]
    rw [f.map_det, RingHom.mapMatrix_apply]
    congr 1
    ext a b
    fin_cases a <;> simp [Matrix.map_apply]
  unfold coeff
  rw [f.map_det, RingHom.mapMatrix_apply]
  congr 1
  ext i j
  simp only [marker, Matrix.of_apply, Matrix.map_apply]
  by_cases hj : j = 4
  · subst hj
    by_cases hi : i.val < 3
    · simp [hi, hblock]
    · simp [hi]
  · simp [hj, hblock]

end

/-- Colour `a` by `true` and `b` by `false` so that `x, y, z` is not monochromatic.
The colouring is chosen by a case split on how `a` and `b` meet the triple `x, y, z`. -/
theorem color {I : Type} (a b x y z : I) (hab : a ≠ b) (hs : ¬ (x = y ∧ y = z)) :
    ∃ f : I → Bool, f a = true ∧ f b = false ∧ ¬ (f x = f y ∧ f y = f z) := by
  classical
  by_cases hb : b = x ∨ b = y ∨ b = z
  · -- `b` lies in the triple: colour by "is not `b`", so only `b` gets `false`
    refine ⟨fun i => decide (i ≠ b), by simp [hab], by simp, ?_⟩
    rintro ⟨h1, h2⟩
    rcases hb with h | h | h <;> subst h <;> simp_all
  · by_cases ha : a = x ∨ a = y ∨ a = z
    · -- `a` lies in the triple: colour by "is `a`", so only `a` gets `true`
      refine ⟨fun i => decide (i = a), by simp, by simp [hab.symm], ?_⟩
      rintro ⟨h1, h2⟩
      rcases ha with h | h | h <;> subst h <;> simp_all
    · -- neither `a` nor `b` lies in the triple: colour by "is `a` or is `x`"
      have hbx : b ≠ x := fun h => hb (Or.inl h)
      refine ⟨fun i => decide (i = a ∨ i = x), by simp, by simp [hab.symm, hbx], ?_⟩
      rintro ⟨h1, h2⟩
      simp_all [eq_comm]

/-! The two frames share their first two rows. For each nonconstant colour triple,
the table selects three rows whose determinant with a variable first row gives the
indicated coordinate. The signs are checked in `dual`. -/

abbrev Slot := Fin 3 × Fin 3 × Fin 3

noncomputable def frame (b : Bool) : Matrix (Fin 3) (Fin 4) ℝ :=
  Matrix.of ![![1, 0, 0, 0], ![0, 1, 0, 0], if b then ![0, 0, 1, 0] else ![0, 0, 0, 1]]

def slots : Bool → Bool → Bool → Fin 4 → Slot
  | false, false, true => ![(2, 1, 2), (0, 2, 2), (1, 2, 0), (1, 0, 2)]
  | false, true, false => ![(1, 2, 2), (2, 2, 0), (0, 1, 2), (0, 2, 1)]
  | false, true, true => ![(2, 1, 2), (2, 2, 0), (2, 0, 1), (0, 2, 1)]
  | true, false, false => ![(2, 2, 1), (2, 0, 2), (0, 1, 2), (2, 1, 0)]
  | true, false, true => ![(2, 2, 1), (0, 2, 2), (1, 2, 0), (1, 0, 2)]
  | true, true, false => ![(1, 2, 2), (2, 0, 2), (0, 1, 2), (0, 2, 1)]
  | _, _, _ => fun _ ↦ (0, 0, 0)

lemma det_fin_four (A : Matrix (Fin 4) (Fin 4) ℝ) :
    A.det =
      A 0 0 * (A 1 1 * A 2 2 * A 3 3 - A 1 1 * A 2 3 * A 3 2 - A 1 2 * A 2 1 * A 3 3 +
          A 1 2 * A 2 3 * A 3 1 + A 1 3 * A 2 1 * A 3 2 - A 1 3 * A 2 2 * A 3 1) -
        A 0 1 * (A 1 0 * A 2 2 * A 3 3 - A 1 0 * A 2 3 * A 3 2 - A 1 2 * A 2 0 * A 3 3 +
          A 1 2 * A 2 3 * A 3 0 + A 1 3 * A 2 0 * A 3 2 - A 1 3 * A 2 2 * A 3 0) +
        A 0 2 * (A 1 0 * A 2 1 * A 3 3 - A 1 0 * A 2 3 * A 3 1 - A 1 1 * A 2 0 * A 3 3 +
          A 1 1 * A 2 3 * A 3 0 + A 1 3 * A 2 0 * A 3 1 - A 1 3 * A 2 1 * A 3 0) -
        A 0 3 * (A 1 0 * A 2 1 * A 3 2 - A 1 0 * A 2 2 * A 3 1 - A 1 1 * A 2 0 * A 3 2 +
          A 1 1 * A 2 2 * A 3 0 + A 1 2 * A 2 0 * A 3 1 - A 1 2 * A 2 1 * A 3 0) := by
  rw [Matrix.det_succ_row_zero, Fin.sum_univ_four]
  simp only [Matrix.det_fin_three, Matrix.submatrix_apply]
  simp
  have h1 : ((1 : Fin 4).succAbove (2 : Fin 3)) = 3 := by decide
  have h2 : ((2 : Fin 4).succAbove (1 : Fin 3)) = 1 := by decide
  have h3 : ((2 : Fin 4).succAbove (2 : Fin 3)) = 3 := by decide
  have h4 : ((3 : Fin 4).succAbove (1 : Fin 3)) = 1 := by decide
  have h5 : ((3 : Fin 4).succAbove (2 : Fin 3)) = 2 := by decide
  simp only [h1, h2, h3, h4, h5]
  ring

theorem dual (x y z : Bool) (h : ¬ (x = y ∧ y = z)) (j : Fin 4) (r : Fin 4 → ℝ) :
    let s := slots x y z j
    (Matrix.of ![r, frame x s.1, frame y s.2.1, frame z s.2.2]).det = r j := by
  cases x <;> cases y <;> cases z <;> first
    | exact absurd ⟨rfl, rfl⟩ h
    | (fin_cases j <;> simp only [slots] <;> rw [det_fin_four] <;> simp [frame])

/-! The specialized block has repeated first and fourth rows. Marking its last column
breaks the repetition, leaving an invertible matrix. -/

set_option maxHeartbeats 1000000 in
theorem witness {I : Type} (t : Trial I) (ht : t.valid) :
    ∃ p : Pick, ∃ A : I → Matrix (Fin 3) (Fin 4) ℝ, coeff t p A ≠ 0 := by
  classical
  obtain ⟨f, hfa, hfb, hf⟩ := color t.a t.b t.x t.y t.z ht.1 ht.2
  refine ⟨slots (f t.x) (f t.y) (f t.z), fun i => frame (f i), ?_⟩
  let M : Matrix (Fin 5) (Fin 5) ℝ :=
    !![1, 0, 0, 0, 1; 0, 1, 0, 0, 0; 0, 0, 1, 0, 0; 1, 0, 0, 0, 0; 0, 0, 0, 1, 0]
  -- The first four columns of the block are the rows of the frames.
  have hrow : ∀ (i : Fin 5) (j : Fin 4),
      block t (slots (f t.x) (f t.y) (f t.z)) (fun i => frame (f i)) i j.castSucc =
        frame (f (mover t i)) (row i) j := by
    intro i j
    have hne : (j.castSucc : Fin 5) ≠ 4 := by
      intro h; simp [Fin.ext_iff] at h; omega
    have hd := dual (f t.x) (f t.y) (f t.z) hf j
      (fun k => frame (f (mover t i)) (row i) k)
    simp only [block, Matrix.of_apply, others, chooseRows, Fin.val_castSucc,
      dite_eq_left j.isLt, ite_eq_right hne] at hd ⊢
    exact hd
  -- The last column is the zeroth column of the frame rows (given the colors).
  have hcol : ∀ i : Fin 5,
      block t (slots (f t.x) (f t.y) (f t.z)) (fun i => frame (f i)) i 4 =
        frame (f (mover t i)) (row i) (0 : Fin 4) := by
    intro i
    have hd := dual true false false (by decide) (0 : Fin 4)
      (fun k => frame (f (mover t i)) (row i) k)
    simp only [block, Matrix.of_apply, others, chooseRows, ite_true,
      dite_eq_right (by decide : ¬ ((4 : Fin 5).val < 4))] at hd ⊢
    simp only [hfa, hfb] at hd ⊢
    exact hd
  -- Hence the marked block is the explicit matrix `M`.
  have hmat : marker (block t (slots (f t.x) (f t.y) (f t.z)) (fun i => frame (f i))) = M := by
    ext i j
    simp only [marker, Matrix.of_apply]
    refine Fin.lastCases ?_ ?_ j
    · rw [show (Fin.last 4 : Fin 5) = 4 from rfl, hcol i]
      fin_cases i <;> simp [M, frame, mover, row, hfa]
    · intro k
      have hne : (k.castSucc : Fin 5) ≠ 4 := by
        intro h; simp [Fin.ext_iff] at h; omega
      simp only [ite_eq_right hne]
      rw [hrow i k]
      fin_cases i <;> fin_cases k <;> simp [M, frame, mover, row, hfa, hfb]
  have hdet : M.det = 1 := by
    let N : Matrix (Fin 4) (Fin 4) ℝ := !![1, 0, 0, 1; 0, 1, 0, 0; 0, 0, 1, 0; 1, 0, 0, 0]
    have hE' : N.det = -1 := by
      rw [det_fin_four]
      norm_num [N]
    have hsub : M.submatrix (4 : Fin 5).succAbove (3 : Fin 5).succAbove = N := by
      ext i j
      fin_cases i <;> fin_cases j <;> simp [M, N, Matrix.submatrix_apply, Fin.succAbove]
    rw [Matrix.det_succ_row _ (4 : Fin 5), Fin.sum_univ_five, hsub, hE']
    norm_num [M]
  have hcoe : coeff t (slots (f t.x) (f t.y) (f t.z)) (fun i => frame (f i)) = M.det := by
    unfold coeff
    rw [hmat]
  rw [hcoe, hdet]
  exact one_ne_zero

/-- Each factor can use a different witness. Their product defines one open set. -/
theorem combine {σ J : Type} [Fintype J] (p : J → MvPolynomial σ ℝ)
    (witness : ∀ j, ∃ a : σ → ℝ, MvPolynomial.eval a (p j) ≠ 0) :
    ∃ q : MvPolynomial σ ℝ, q ≠ 0 ∧
      ∀ a : σ → ℝ, MvPolynomial.eval a q ≠ 0 →
        ∀ j, MvPolynomial.eval a (p j) ≠ 0 := by
  classical
  refine ⟨∏ j, p j, ?_, ?_⟩
  · rw [Finset.prod_ne_zero_iff]
    intro j _ h
    obtain ⟨a, ha⟩ := witness j
    exact ha (by rw [h, map_zero])
  · intro a ha j
    rw [map_prod] at ha
    exact (Finset.prod_ne_zero_iff.mp ha) j (Finset.mem_univ j)

abbrev Var (I : Type) := I × Fin 3 × Fin 4

noncomputable def matrices {I : Type} (v : Var I → ℝ) (a : I) : Matrix (Fin 3) (Fin 4) ℝ :=
  Matrix.of fun i j ↦ v (a, i, j)

theorem generic (I : Type) [Fintype I] :
    ∃ p : {t : Trial I // t.valid} → Pick,
    ∃ q : MvPolynomial (Var I) ℝ, q ≠ 0 ∧ ∀ v : Var I → ℝ,
      MvPolynomial.eval v q ≠ 0 → ∀ t : {t : Trial I // t.valid},
        coeff t.val (p t) (matrices v) ≠ 0 := by
  classical
  -- For every valid trial, pick a matrix witness realizing a nonzero coefficient.
  choose p A hA using fun t : {t : Trial I // t.valid} => witness t.val t.property
  -- The universal matrix of indeterminates.
  let B : I → Matrix (Fin 3) (Fin 4) (MvPolynomial (Var I) ℝ) :=
    fun a => Matrix.of fun i j => MvPolynomial.X (a, i, j)
  -- Evaluation of the polynomial coefficient is the coefficient of the specialized matrix.
  have hB : ∀ (t : {t : Trial I // t.valid}) (v : Var I → ℝ),
      MvPolynomial.eval v (coeff t.val (p t) B) = coeff t.val (p t) (matrices v) := by
    intro t v
    rw [specialize t.val (p t) B (MvPolynomial.eval v)]
    have hAB : (fun i => (B i).map (MvPolynomial.eval v)) = matrices v := by
      funext i
      ext a b
      simp [B, matrices, Matrix.map_apply]
    rw [hAB]
  obtain ⟨q, hq0, hq⟩ := combine (fun j : {t : Trial I // t.valid} => coeff j.val (p j) B)
    (by
      intro j
      refine ⟨fun x => A j x.1 x.2.1 x.2.2, ?_⟩
      rw [hB j]
      have hmat : matrices (fun x => A j x.1 x.2.1 x.2.2) = A j := by
        ext a b
        simp [matrices]
      rw [hmat]
      exact hA j)
  refine ⟨p, q, hq0, ?_⟩
  intro v hv t
  rw [← hB t v]
  exact hq v hv t

/-! ## Polynomial equations in the observed tensor -/

section

variable {I : Type}

def coordAt (k : Fin 3) (t : Trial I) (p : Pick) (i j : Fin 5) : Coord I :=
  (turn k (mover t i) (others t j).1 (others t j).2.1 (others t j).2.2,
    turn k (row i) (chooseRows p j).1 (chooseRows p j).2.1 (chooseRows p j).2.2)

noncomputable def minor (k : Fin 3) (t : Trial I) (p : Pick) : MvPolynomial (Coord I) ℝ :=
  (Matrix.of fun i j ↦ signed k (MvPolynomial.X (coordAt k t p i j) :
    MvPolynomial (Coord I) ℝ)).det

theorem minor_eval (k : Fin 3) (t : Trial I) (p : Pick) (A : I → Matrix (Fin 3) (Fin 4) ℝ)
    (L : I → I → I → I → ℝ) :
    MvPolynomial.eval (samples A L) (minor k t p) =
      (Matrix.of fun i j ↦
        orient k L (mover t i) (others t j).1 (others t j).2.1 (others t j).2.2 *
          block t p A i j).det := by
  unfold minor
  rw [RingHom.map_det]
  congr 1
  ext i j
  simp only [RingHom.mapMatrix_apply, Matrix.map_apply, Matrix.of_apply]
  have hsign : MvPolynomial.eval (samples A L)
      (signed k (MvPolynomial.X (coordAt k t p i j) : MvPolynomial (Coord I) ℝ)) =
      signed k (samples A L (coordAt k t p i j)) := by
    unfold signed
    split_ifs
    · simp
    · simp
  rw [hsign]
  simp only [coordAt]
  have h := axis k A L (mover t i) (others t j).1 (others t j).2.1 (others t j).2.2
    (row i) (chooseRows p j).1 (chooseRows p j).2.1 (chooseRows p j).2.2
  simp only [block, Matrix.of_apply]
  exact h

end

theorem homogeneous {I : Type} (k : Fin 3) (t : Trial I) (p : Pick) :
    (minor k t p).IsHomogeneous 5 := by
  unfold minor
  rw [Matrix.det_apply']
  refine MvPolynomial.IsHomogeneous.sum _ _ _ fun σ _ => ?_
  have hsign : (((Equiv.Perm.sign σ : ℤ) : MvPolynomial (Coord I) ℝ)).IsHomogeneous 0 := by
    rw [← map_intCast (MvPolynomial.C : ℝ →+* MvPolynomial (Coord I) ℝ) (Equiv.Perm.sign σ)]
    exact MvPolynomial.isHomogeneous_C _ _
  have hprod : (∏ i, (Matrix.of fun i j =>
      signed k (MvPolynomial.X (coordAt k t p i j) : MvPolynomial (Coord I) ℝ)) (σ i) i).IsHomogeneous
        5 := by
    have := MvPolynomial.IsHomogeneous.prod (Finset.univ : Finset (Fin 5))
      (fun i => (Matrix.of fun i j =>
        signed k (MvPolynomial.X (coordAt k t p i j) : MvPolynomial (Coord I) ℝ)) (σ i) i)
      (fun _ => 1) ?_
    · simpa using this
    · intro i _
      simp only [Matrix.of_apply]
      unfold signed
      split_ifs with h
      · exact (MvPolynomial.isHomogeneous_X _ _).neg
      · exact MvPolynomial.isHomogeneous_X _ _
  exact hsign.mul hprod

/-- On the generic locus a minor vanishes exactly when its ratio test holds. -/
theorem vanishes {I : Type} (k : Fin 3) (t : Trial I) (ht : t.valid) (p : Pick)
    (A : I → Matrix (Fin 3) (Fin 4) ℝ) (hc : coeff t p A ≠ 0) (L : I → I → I → I → ℝ)
    (hL : ∀ a b c d, L a b c d ≠ 0 ↔ ¬ (a = b ∧ b = c ∧ c = d)) :
    MvPolynomial.eval (samples A L) (minor k t p) = 0 ↔
      orient k L t.a t.x t.y t.z * orient k L t.b t.a t.b t.b =
      orient k L t.b t.x t.y t.z * orient k L t.a t.a t.b t.b := by
  rw [minor_eval]
  have hM : (block t p A).det = 0 := by
    simpa [block] using rank (fun i : Fin 5 => A (mover t i) (row i))
      (fun j : Fin 5 => A (others t j).1 (chooseRows p j).1)
      (fun j : Fin 5 => A (others t j).2.1 (chooseRows p j).2.1)
      (fun j : Fin 5 => A (others t j).2.2 (chooseRows p j).2.2)
  have hc' : (marker (block t p A)).det ≠ 0 := by
    simpa [coeff] using hc
  -- Both movers see a nonconstant triple, so neither row scale can vanish.
  have hne : ∀ q : I, orient k L q t.x t.y t.z ≠ 0 := by
    intro q
    fin_cases k
    · refine (hL _ _ _ _).mpr ?_
      rintro ⟨-, h2, h3⟩
      exact ht.2 ⟨h2, h3⟩
    · refine (hL _ _ _ _).mpr ?_
      rintro ⟨h1, h2, h3⟩
      exact ht.2 ⟨h1.trans h2, h3⟩
    · refine (hL _ _ _ _).mpr ?_
      rintro ⟨h1, h2, h3⟩
      exact ht.2 ⟨h1, h2.trans h3⟩
  -- The scaling coefficient is piecewise the expected one.
  have hmat : (Matrix.of fun i j =>
      orient k L (mover t i) (others t j).1 (others t j).2.1 (others t j).2.2 *
        block t p A i j)
      = (Matrix.of fun i j =>
        (if j = (4 : Fin 5) then
            (if i.val < 3 then orient k L t.a t.a t.b t.b else orient k L t.b t.a t.b t.b)
          else (if i.val < 3 then orient k L t.a t.x t.y t.z
            else orient k L t.b t.x t.y t.z)) * block t p A i j) := by
    ext i j
    simp only [Matrix.of_apply]
    congr 1
    by_cases hj : j = (4 : Fin 5) <;> by_cases hi : i.val < 3 <;>
      simp [others, mover, hj, hi]
  rw [hmat]
  exact scale (block t p A) _ _ _ _ (hne t.a) (hne t.b) hM hc'

/-- Select finitely many homogeneous equations, all valid on the same open set. -/
theorem basis (I : Type) [Fintype I] [Nontrivial I] :
    ∃ P : Finset (MvPolynomial (Coord I) ℝ), (∀ p ∈ P, p.IsHomogeneous 5) ∧
      ∃ q : MvPolynomial (Var I) ℝ, q ≠ 0 ∧ (∃ v : Var I → ℝ, MvPolynomial.eval v q ≠ 0) ∧
        ∀ v : Var I → ℝ, MvPolynomial.eval v q ≠ 0 →
        ∀ L : I → I → I → I → ℝ, (∀ a b c d, L a b c d ≠ 0 ↔ ¬ (a = b ∧ b = c ∧ c = d)) →
          ((∀ p ∈ P, MvPolynomial.eval (samples (matrices v) L) p = 0) ↔
            ∀ k : Fin 3, Cross (orient k L)) := by
  classical
  obtain ⟨pick, q, hq, hgen⟩ := generic (I := I)
  let f : (Fin 3 × { t : Trial I // t.valid }) → MvPolynomial (Coord I) ℝ :=
    fun j => minor j.1 j.2.val (pick j.2)
  let P : Finset (MvPolynomial (Coord I) ℝ) := Finset.univ.image f
  refine ⟨P, ?_, q, hq, ?_, ?_⟩
  · intro p hp
    simp only [P, Finset.mem_image] at hp
    obtain ⟨j, -, rfl⟩ := hp
    exact homogeneous j.1 j.2.val (pick j.2)
  · by_contra h
    push Not at h
    exact hq (MvPolynomial.funext (fun v => by rw [h v]; simp))
  · intro v hv L hL
    constructor
    · intro hP k a b x y z hab hxyz
      have ht : (⟨a, b, x, y, z⟩ : Trial I).valid := ⟨hab, hxyz⟩
      have hmem : f (k, ⟨⟨a, b, x, y, z⟩, ht⟩) ∈ P := by
        simp only [P]; exact Finset.mem_image_of_mem f (Finset.mem_univ _)
      have hzero := hP (f (k, ⟨⟨a, b, x, y, z⟩, ht⟩)) hmem
      have hvanish := vanishes k ⟨a, b, x, y, z⟩ ht
        (pick ⟨⟨a, b, x, y, z⟩, ht⟩) (matrices v)
        (hgen v hv ⟨⟨a, b, x, y, z⟩, ht⟩) L hL
      exact hvanish.mp hzero
    · intro hC p hp
      simp only [P, Finset.mem_image] at hp
      obtain ⟨j, -, rfl⟩ := hp
      have hvanish := vanishes j.1 j.2.val j.2.property (pick j.2) (matrices v)
        (hgen v hv j.2) L hL
      exact hvanish.mpr
        (hC j.1 j.2.val.a j.2.val.b j.2.val.x j.2.val.y j.2.val.z
          j.2.property.1 j.2.property.2)

/-! ## One equation over the reals -/

theorem squares {σ : Type} (P : Finset (MvPolynomial σ ℝ))
    (hP : ∀ p ∈ P, p.IsHomogeneous 5) :
    ∃ f : MvPolynomial σ ℝ, f.IsHomogeneous 10 ∧
      ∀ v : σ → ℝ, MvPolynomial.eval v f = 0 ↔ ∀ p ∈ P, MvPolynomial.eval v p = 0 := by
  refine ⟨∑ p ∈ P, p ^ 2, ?_, ?_⟩
  · refine MvPolynomial.IsHomogeneous.sum _ _ 10 fun p hp => ?_
    simpa using (hP p hp).pow 2
  · intro v
    rw [MvPolynomial.eval_sum]
    simp only [MvPolynomial.eval_pow]
    rw [Finset.sum_eq_zero_iff_of_nonneg (fun p _ => sq_nonneg (MvPolynomial.eval v p))]
    constructor
    · intro h p hp
      exact (pow_eq_zero_iff (by norm_num : (2:ℕ) ≠ 0)).mp (h p hp)
    · intro h p hp
      rw [h p hp]
      norm_num

/-- A single polynomial of exact degree ten suffices, and the generic locus is inhabited. -/
theorem single (I : Type) [Fintype I] [Nontrivial I] :
    ∃ f : MvPolynomial (Coord I) ℝ, f.totalDegree = 10 ∧
      ∃ q : MvPolynomial (Var I) ℝ, q ≠ 0 ∧ (∃ v : Var I → ℝ, MvPolynomial.eval v q ≠ 0) ∧
        ∀ v : Var I → ℝ, MvPolynomial.eval v q ≠ 0 →
        ∀ L : I → I → I → I → ℝ, (∀ a b c d, L a b c d ≠ 0 ↔ ¬ (a = b ∧ b = c ∧ c = d)) →
          (MvPolynomial.eval (samples (matrices v) L) f = 0 ↔
            ∃ u₁ u₂ u₃ u₄ : I → ℝ, (∀ i, u₁ i ≠ 0) ∧ (∀ i, u₂ i ≠ 0) ∧
              (∀ i, u₃ i ≠ 0) ∧ (∀ i, u₄ i ≠ 0) ∧ ∀ a b c d, ¬ (a = b ∧ b = c ∧ c = d) →
                L a b c d = u₁ a * u₂ b * u₃ c * u₄ d) := by
  classical
  obtain ⟨P, hP, q, hq, hqgen, hgen⟩ := basis (I := I)
  obtain ⟨f, hf, hfiff⟩ := squares P hP
  obtain ⟨L₀, hL₀, hL₀nc⟩ := separates (I := I)
  have hfne : f ≠ 0 := by
    intro hf0
    obtain ⟨v, hv⟩ := hqgen
    have hzero : MvPolynomial.eval (samples (matrices v) L₀) f = 0 := by
      rw [hf0]; simp
    exact hL₀nc ((hgen v hv L₀ hL₀).mp ((hfiff _).mp hzero))
  exact ⟨f, hf.totalDegree hfne, q, hq, hqgen, fun v hv L hL =>
    (hfiff (samples (matrices v) L)).trans ((hgen v hv L hL).trans (algebra L hL))⟩

end TensorProof

/-! ## The source question -/

open MvPolynomial

namespace Swarm

/-- Index type of the `81 n^4` coordinates of the tensor
`(λ_{αβγδ} Q^{(αβγδ)}_{ijkℓ})`: a quadruple of indices in `[n]` and a quadruple of
indices in `[3]` (source lines 3 and 7). -/
abbrev TIdx (n : ℕ) : Type := (Fin n × Fin n × Fin n × Fin n) × (Fin 3 × Fin 3 × Fin 3 × Fin 3)

/-- Index type of the `12 n` entries of the family of matrices `A^(1), …, A^(n)`
(source line 2): `(α, i, c)` is the entry `A^(α)(i,c)`. -/
abbrev MIdx (n : ℕ) : Type := Fin n × Fin 3 × Fin 4

/-- The `4 × 4` matrix obtained by vertically concatenating the four rows
`A^(α)(i,:)`, `A^(β)(j,:)`, `A^(γ)(k,:)`, `A^(δ)(ℓ,:)` (source lines 3-4). -/
noncomputable def fourRow (A : Fin n → Matrix (Fin 3) (Fin 4) ℝ) (α β γ δ : Fin n)
    (i j k l : Fin 3) : Matrix (Fin 4) (Fin 4) ℝ :=
  Matrix.of ![A α i, A β j, A γ k, A δ l]

/-- The `(i,j,k,ℓ)` entry of `Q^(αβγδ)`, i.e.
`det [A^(α)(i,:); A^(β)(j,:); A^(γ)(k,:); A^(δ)(ℓ,:)]` (source line 3). -/
noncomputable def Qentry (A : Fin n → Matrix (Fin 3) (Fin 4) ℝ) (α β γ δ : Fin n)
    (i j k l : Fin 3) : ℝ :=
  (fourRow A α β γ δ i j k l).det

/-- The tensor `T = (λ_{αβγδ} Q^{(αβγδ)})_{αβγδijkℓ}` which is the argument of `F`
(source lines 7 and 13). -/
noncomputable def tensorOf (A : Fin n → Matrix (Fin 3) (Fin 4) ℝ)
    (lam : Fin n → Fin n → Fin n → Fin n → ℝ) : TIdx n → ℝ :=
  fun p => lam p.1.1 p.1.2.1 p.1.2.2.1 p.1.2.2.2 * Qentry A p.1.1 p.1.2.1 p.1.2.2.1 p.1.2.2.2
    p.2.1 p.2.2.1 p.2.2.2.1 p.2.2.2.2

/-- `(α,β,γ,δ)` "are not identical", i.e. the tuple is not constant (source lines 12-13). -/
def notIdentical (α β γ δ : Fin n) : Prop := ¬(α = β ∧ β = γ ∧ γ = δ)

/-- The product condition: `λ` agrees with `u_α v_β w_γ x_δ` on all non-identical
tuples, for some four vectors with nonzero entries in `ℝ*` (source line 13). -/
def IsProduct (lam : Fin n → Fin n → Fin n → Fin n → ℝ) : Prop :=
  ∃ u v w x : Fin n → ℝ, (∀ i, u i ≠ 0) ∧ (∀ i, v i ≠ 0) ∧ (∀ i, w i ≠ 0) ∧
    (∀ i, x i ≠ 0) ∧ ∀ α β γ δ, notIdentical α β γ δ →
      lam α β γ δ = u α * v β * w γ * x δ

/-- The hypothesis on `λ`: it is nonzero precisely on the non-identical tuples
(source line 12). -/
def NonzeroOffDiagonal (lam : Fin n → Fin n → Fin n → Fin n → ℝ) : Prop :=
  ∀ α β γ δ, lam α β γ δ ≠ 0 ↔ notIdentical α β γ δ

/-- First Proof, batch 1, problem 9. A single polynomial of degree ten works. -/
theorem proposal :
    ∃ d : ℕ, ∀ n : ℕ, 5 ≤ n → ∃ P : Finset (MvPolynomial (TIdx n) ℝ),
      (∀ p ∈ P, p.totalDegree ≤ d) ∧
      ∃ q : MvPolynomial (MIdx n) ℝ, q ≠ 0 ∧
        ∀ A : Fin n → Matrix (Fin 3) (Fin 4) ℝ,
          MvPolynomial.eval (fun p : MIdx n => A p.1 p.2.1 p.2.2) q ≠ 0 →
          ∀ lam : Fin n → Fin n → Fin n → Fin n → ℝ,
            NonzeroOffDiagonal lam →
            ((∀ p ∈ P, MvPolynomial.eval (tensorOf A lam) p = 0) ↔ IsProduct lam) := by
  refine ⟨10, fun n hn => ?_⟩
  have : Nontrivial (Fin n) := ⟨⟨⟨0, by omega⟩, ⟨1, by omega⟩, by simp [Fin.ext_iff]⟩⟩
  obtain ⟨f, hf, q, hq, _, H⟩ := TensorProof.single (Fin n)
  refine ⟨{f}, ?_, q, hq, ?_⟩
  · simp [hf]
  · intro A hA lam hlam
    simp only [Finset.mem_singleton, forall_eq]
    exact H (fun p => A p.1 p.2.1 p.2.2) hA lam hlam

end Swarm
