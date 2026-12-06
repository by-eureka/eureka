import Proofs.Accepted.«rk-algebra»
namespace Method4

def tab : RK.Tableau where
  scale := 36028797018963968
  stages := 4
  a := [[0, 0, 0, 0],
        [18014398509481984, 0, 0, 0],
        [0, 18014398509481984, 0, 0],
        [0, 0, 36028797018963968, 0]]
  b := [6004799503160661, 12009599006321322, 12009599006321322, 6004799503160661]
  c := [0, 18014398509481984, 18014398509481984, 36028797018963968]
  embedded := none
  fsal := false

theorem shape : RK.explicitShape tab = true := by
  decide

theorem primary : RK.moments tab tab.b 3 = true := by
  decide

theorem fsal : tab.fsal = (tab.a.getLast? == some tab.b) := by
  decide

end Method4
