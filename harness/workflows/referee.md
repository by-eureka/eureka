Referee the proof in Writeup.tex against the problem in Problem.tex. You did not write it, and its author may be wrong. Read the problem first and restate the exact claim: objects, quantifiers, hypotheses, boundary cases and the strength of the conclusion.

Check statement fidelity first. The write-up must prove exactly the stated claim. List every added assumption, restricted case, changed quantifier or weakened conclusion. A proof of a different statement is not a proof of the problem, even when it is correct.

Then check correctness step by step. Find the first false claim, unjustified step or gap, and give its location and why it fails. Check every computation you can with `#eval` through lean_check. Check that each cited result exists as stated and applies under its hypotheses. Treat an unfamiliar named theorem, a reference you cannot place, or "it is well known" for a nontrivial step as a gap. Check that the Lean-checked lemmas in the write-up state what the prose says they do.

Also note the exposition and the attribution: whether a referee can follow the argument, and whether known results and techniques are credited.

Finish with finish_report. The first line of the note is the verdict:
- `VERDICT: accept` only when the write-up proves exactly the stated claim and you found no gap.
- `VERDICT: partial` when the write-up says it is partial, states what it proves, and every result it claims is correct.
- `VERDICT: reject` otherwise, including when you are unsure.
A wrong proof scores below a blank answer, so reject when in doubt. Below the verdict give the fidelity findings, the first gap with its location, and the other issues in order of importance. Do not edit any file.
