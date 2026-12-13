import Mathlib

namespace TensorProof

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
  sorry

end TensorProof
