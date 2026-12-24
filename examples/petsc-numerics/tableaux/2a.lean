namespace Method2a

def tab : RK.Tableau where
  scale := 9007199254740992
  stages := 2
  a := [[0, 0],
        [9007199254740992, 0]]
  b := [4503599627370496, 4503599627370496]
  c := [0, 9007199254740992]
  embedded := some [9007199254740992, 0]
  fsal := false

theorem shape : RK.explicitShape tab = true := by
  sorry

theorem primary : RK.moments tab tab.b 2 = true := by
  sorry

theorem embedded : tab.embedded.any (fun w => RK.moments tab w 1) = true := by
  sorry

theorem fsal : tab.fsal = (tab.a.getLast? == some tab.b) := by
  sorry

end Method2a
