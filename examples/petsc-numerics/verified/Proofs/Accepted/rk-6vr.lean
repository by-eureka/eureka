import Proofs.Accepted.«rk-algebra»
namespace Method6vr

/-- Fixed-point image (scale 2^57) of the TSRK6VR tableau registered at
`src/ts/impls/explicit/rk/rk.c` lines 290-303 (`A`, `b`, `bembed`).
`c` is the recorded abscissa array; PETSc derives it as a float row sum. -/
def tab : RK.Tableau where
  scale := 144115188075855872
  stages := 9
  a := [[0, 0, 0, 0, 0, 0, 0, 0, 0],
        [25940733853654056, 0, 0, 0, 0, 0, 0, 0, 0],
        [12899198932715494, 11119999079927150, 0, 0, 0, 0, 0, 0, 0],
        [9007199254740992, 0, 27021597764222976, 0, 0, 0, 0, 0, 0],
        [45614762869017600, 0, -150592877549489440, 181359164360675456, 0, 0, 0, 0, 0],
        [39246331063155744, 0, -118914284418477872, 151045942248961408, 15091123951874246, 0, 0, 0, 0],
        [-24066398522555912, 0, 91038789578347952, 25164017197239060, -153703985199723264, 176859727407376864, 0, 0, 0],
        [52492158247872472, 0, -29406499915073424, -50272764361515784, 470093987378726464, -397052048780419264, 98260355506265360, 0, 0],
        [11008799089127880, 0, 0, 53237356634082400, 0, 35742854185480128, 34118178995231032, 10007999171934436, 0]]
  b := [11008799089127880, 0, 0, 53237356634082400, 0, 35742854185480128, 34118178995231032, 10007999171934436, 0]
  c := [0, 25940733853654056, 24019198012642644, 36028797018963968, 76381049680203616, 86469112845513520, 115292150460684704, 144115188075855824, 144115188075855872]
  embedded := some [8459591752880429, 0, 0, 69279863655513480, -122989691525423392, 173608148900903488, 0, -8537725737354402, 24295001029336280]
  fsal := true

/-- Dimensions and strict lower-triangularity of the registered tableau
(rk.c:290-299: nine `A` rows, each with zeros from the diagonal on). -/
theorem shape : RK.explicitShape tab = true := by
  decide

/-- The main weights `b` (rk.c:301-302) satisfy the classical order
conditions through order three: sum b = 1, b·c = 1/2, b·c² = 1/3, b·(A c) = 1/6,
each to within 2^-40 in the 2^57 fixed-point representation. -/
theorem primary : RK.moments tab tab.b 3 = true := by
  decide

/-- The embedded weights `bembed` (rk.c:303) also form an order-three
(hence order-≥2) quadrature: a nonzero entry of `tab.embedded` passes. -/
theorem embedded : tab.embedded.any (fun w => RK.moments tab w 3) = true := by
  decide

/-- FSAL agrees with the registration code's own test
(rk.c:463-465: `A[s-1]` compared entrywise with `b`, lines 299/301 identical). -/
theorem fsal : tab.fsal = (tab.a.getLast? == some tab.b) := by
  decide

end Method6vr
