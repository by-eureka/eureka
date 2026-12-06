import Std

namespace RK

/-- Every entry is an integer numerator over the same positive power of two.
The arrays come from TSRKGetTableau in a real, binary64 PETSc build. -/
structure Tableau where
  scale : Int
  stages : Nat
  a : List (List Int)
  b : List Int
  c : List Int
  embedded : Option (List Int)
  fsal : Bool

def dot (x y : List Int) : Int := (List.zipWith (· * ·) x y).sum

/-- Check all dimensions before interpreting a truncated zip as a dot product. -/
def explicitShape (t : Tableau) : Bool :=
  t.scale > 0 && t.stages > 0 && t.a.length == t.stages &&
  t.b.length == t.stages && t.c.length == t.stages &&
  t.embedded.all (fun w ↦ w.length == t.stages) &&
  t.a.zipIdx.all (fun (row, i) ↦ row.length == t.stages && (row.drop i).all (· == 0))

/-- Absolute error at most 2⁻⁴⁰ from 1/k for a moment with numerator n and denominator d. -/
def nearUnitFraction (n d k : Int) : Bool :=
  d > 0 && k > 0 && (k * n - d).natAbs * 2^40 ≤ (k * d).natAbs

/-- Classical RK order conditions through order three on the stored abscissae.
PETSc computes c with floating-point row sums; c is recorded directly as well. -/
def moments (t : Tableau) (w : List Int) (order : Nat) : Bool :=
  let d := t.scale
  nearUnitFraction w.sum d 1 &&
    (order < 2 || nearUnitFraction (dot w t.c) (d*d) 2) &&
    (order < 3 || (nearUnitFraction (dot w (t.c.map fun c ↦ c*c)) (d*d*d) 3 &&
                   nearUnitFraction (dot w (t.a.map fun row ↦ dot row t.c)) (d*d*d) 6))

/-- A constant derivative samples the same value at every stage. -/
theorem constantIncrement (w : List Int) (v : Int) :
    (w.map (· * v)).sum = w.sum * v := by
  induction w with
  | nil => simp
  | cons a rest ih =>
      simp only [List.map_cons, List.sum_cons, ih, Int.add_mul]

end RK
