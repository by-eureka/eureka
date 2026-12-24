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
  sorry

theorem primary : RK.moments tab tab.b 2 = true := by
  sorry

theorem fsal : tab.fsal = (tab.a.getLast? == some tab.b) := by
  sorry

end Method2b
