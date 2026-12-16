"""Per-problem prover/panel stats from a Eureka run's records/*.json (run in the output dir)."""
import json, glob, collections, sys
out = {}
for f in sorted(glob.glob("records/*.json")):
    d = json.load(open(f))
    p = d["problem"]
    rounds = d["rounds"]
    exits = collections.Counter(r.get("research_exit") for r in rounds)
    cands = [c for r in rounds for c in r.get("candidates", [])]
    claims = collections.Counter(c.get("claim") for c in cands)
    judged = [c for c in cands if c.get("verdicts")]
    models = next((c["referee_models"] for c in judged if c.get("referee_models")), [])
    per = collections.Counter()
    split = allacc = 0
    for c in judged:
        v = c["verdicts"]
        for m, x in zip(c.get("referee_models") or models, v):
            if x == "accept":
                per[m] += 1
        n = sum(x == "accept" for x in v)
        allacc += n == len(v) and n > 0
        split += 0 < n < len(v)
    out[p] = {"rounds": len(rounds), "research_exit": dict(exits), "candidates": len(cands), "claims": dict(claims),
              "to_panel": len(judged), "accepts": dict(per), "split": split, "all_accept": allacc,
              "chosen": d.get("chosen") if not isinstance(d.get("chosen"), (dict, list)) else bool(d.get("chosen")),
              "answer": (d.get("answer") or "")[:40] if isinstance(d.get("answer"), str) else d.get("answer")}
print(json.dumps({"models": models if out else [], "problems": out}))
