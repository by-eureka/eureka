import Proofs.Accepted.«rk-algebra»
namespace Method3bs

def tab : RK.Tableau where
  scale := 36028797018963968
  stages := 4
  a := [[0, 0, 0, 0],
        [18014398509481984, 0, 0, 0],
        [0, 27021597764222976, 0, 0],
        [8006399337547548, 12009599006321322, 16012798675095096, 0]]
  b := [8006399337547548, 12009599006321322, 16012798675095096, 0]
  c := [0, 18014398509481984, 27021597764222976, 36028797018963968]
  embedded := some [10508399130531158, 9007199254740992, 12009599006321322, 4503599627370496]
  fsal := true

theorem shape : RK.explicitShape tab = true := by
  decide

theorem primary : RK.moments tab tab.b 3 = true := by
  decide

theorem embedded : tab.embedded.any (fun w => RK.moments tab w 2) = true := by
  decide

theorem fsal : tab.fsal = (tab.a.getLast? == some tab.b) := by
  decide

end Method3bs
