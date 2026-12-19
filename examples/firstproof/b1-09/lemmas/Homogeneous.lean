import Mathlib

namespace TensorProof

theorem homogeneous {I : Type} (k : Fin 3) (t : Trial I) (p : Pick) :
    (minor k t p).IsHomogeneous 5 := by
  sorry

end TensorProof
