import Mathlib

/-!
# Autoformalization of `b1-09.tex` (lines 1-14)

The informal problem (source lines 1-14):

Let `n ≥ 5` and let `A^(1), …, A^(n) ∈ ℝ^{3×4}` be Zariski-generic (line 1-2).
For `α β γ δ ∈ [n]` define the `3×3×3×3` tensor `Q^(αβγδ)` by
`Q^(αβγδ)_{ijkℓ} = det [A^(α)(i,:); A^(β)(j,:); A^(γ)(k,:); A^(δ)(ℓ,:)]` (line 3),
semicolon being vertical concatenation of rows (line 4).
The question (lines 7-13): does there exist a polynomial map
`F : ℝ^{81n^4} → ℝ^N` such that

* `F` does not depend on `A^(1), …, A^(n)` (line 10),
* the degrees of the coordinate functions of `F` do not depend on `n` (line 11),
* for every `λ ∈ ℝ^{n×n×n×n}` with `λ_{αβγδ} ≠ 0` precisely for the tuples that are
  **not** identical,
  `F(λ_{αβγδ} Q^(αβγδ)) = 0` iff there are `u, v, w, x ∈ (ℝ*)^n` with
  `λ_{αβγδ} = u_α v_β w_γ x_δ` for all non-identical `(α,β,γ,δ)` (lines 12-13).

The answer formalized below is **yes**: there is a degree bound `d` (independent of `n`)
and, for each `n ≥ 5`, a *finite* list `P` of real polynomials in the `81 n^4` tensor
entries, each of total degree `≤ d`, together with a Zariski-genericity condition `q ≠ 0`
on the matrices (a single nonzero polynomial in the `12 n` matrix entries), such that
whenever `A` satisfies the genericity condition, the simultaneous vanishing of `P`
on the tensor `T_{αβγδijkℓ} = λ_{αβγδ} Q^{(αβγδ)}_{ijkℓ}` is equivalent to the
existence of the four nonzero vectors.

Design choices (all flagged in the report):

* `F : ℝ^{81n^4} → ℝ^N` is represented dually by its finite set `P` of coordinates;
  `F(T) = 0` means every `p ∈ P` vanishes at `T`.
* "Zariski-generic" is rendered as the nonvanishing of one nonzero polynomial `q` in the
  entries of `A` (i.e. `A` avoids a proper algebraic subset); this is the standard
  "generic point / nonempty Zariski-open" reading.
* The tensor coordinates are indexed by
  `((α,β,γ,δ),(i,j,k,ℓ))`, i.e. `81 n^4` entries (line 7).
-/

open Matrix MvPolynomial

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

/-- **The answer to the question of `b1-09.tex` is yes.**

There is a degree bound `d`, independent of `n`, such that for every `n ≥ 5` there is a
finite family `P` of polynomials of total degree `≤ d` in the `81 n^4` tensor entries
(the coordinates of `F`) and a nonzero polynomial `q` in the `12 n` entries of `A` such
that: whenever `q(A) ≠ 0` (Zariski-generic `A`) and `λ` is nonzero exactly on the
non-identical tuples, the tensor vanishes on `P` iff `λ` is a product
`u_α v_β w_γ x_δ` with `u, v, w, x ∈ (ℝ*)^n` on the non-identical tuples. -/
theorem proposal :
    ∃ d : ℕ, ∀ n : ℕ, 5 ≤ n → ∃ P : Finset (MvPolynomial (TIdx n) ℝ),
      (∀ p ∈ P, p.totalDegree ≤ d) ∧
      ∃ q : MvPolynomial (MIdx n) ℝ, q ≠ 0 ∧
        ∀ A : Fin n → Matrix (Fin 3) (Fin 4) ℝ,
          MvPolynomial.eval (fun p : MIdx n => A p.1 p.2.1 p.2.2) q ≠ 0 →
          ∀ lam : Fin n → Fin n → Fin n → Fin n → ℝ,
            NonzeroOffDiagonal lam →
            ((∀ p ∈ P, MvPolynomial.eval (tensorOf A lam) p = 0) ↔ IsProduct lam) := by
  sorry

end Swarm
