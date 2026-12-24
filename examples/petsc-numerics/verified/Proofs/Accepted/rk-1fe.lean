import Proofs.Accepted.«rk-algebra»
namespace Method1fe

def tab : RK.Tableau where
  scale := 4503599627370496
  stages := 1
  a := [[0]]
  b := [4503599627370496]
  c := [0]
  embedded := none
  fsal := false

theorem shape : RK.explicitShape tab = true := by
  decide

theorem primary : RK.moments tab tab.b 1 = true := by
  decide

theorem fsal : tab.fsal = (tab.a.getLast? == some tab.b) := by
  decide

end Method1fe
