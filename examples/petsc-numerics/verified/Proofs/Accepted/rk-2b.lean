import Proofs.Accepted.«rk-algebra»
namespace Method2b

def tab : RK.Tableau where
  scale := 9007199254740992
  stages := 2
  a := [[0, 0],
        [4503599627370496, 0]]
  b := [0, 9007199254740992]
  c := [0, 4503599627370496]
  embedded := none
  fsal := false

theorem shape : RK.explicitShape tab = true := by
  decide

theorem primary : RK.moments tab tab.b 2 = true := by
  decide

theorem fsal : tab.fsal = (tab.a.getLast? == some tab.b) := by
  decide

end Method2b
