import Proofs.Accepted.«rk-algebra»
namespace Method3

def tab : RK.Tableau where
  scale := 18014398509481984
  stages := 3
  a := [[0, 0, 0],
        [12009599006321322, 0, 0],
        [-6004799503160661, 18014398509481984, 0]]
  b := [4503599627370496, 9007199254740992, 4503599627370496]
  c := [0, 12009599006321322, 12009599006321324]
  embedded := none
  fsal := false

theorem shape : RK.explicitShape tab = true := by
  decide

theorem primary : RK.moments tab tab.b 3 = true := by
  decide

theorem fsal : tab.fsal = (tab.a.getLast? == some tab.b) := by
  decide

end Method3
