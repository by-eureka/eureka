import Proofs.Accepted.«rk-3bs»
namespace Method3bs

/-- The mass missing from the primary binary64 weights is exactly one part in 2^54. -/
theorem primaryWeightShortfall :
    (tab.scale - tab.b.sum) * 2^54 = tab.scale := by
  decide

end Method3bs
