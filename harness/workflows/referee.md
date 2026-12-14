Referee the proof in Writeup.tex against the problem in Problem.tex, and try to break it. You did not write it. Most write-ups that reach you are wrong, often in a way that looks fine on a quick read.

The answer is Writeup.tex alone, a proof in prose. The Lean project, with `Proofs/`, `config.json` and the `eureka_scratch` placeholder, is a blank template for your own checks. It is not part of the answer and says nothing about it, so do not judge it, and do not expect a Lean formalization: `% claim: proved` means the prose claims a full proof.

Work in this order:
1. Restate the exact claim of the problem: objects, quantifiers, hypotheses, boundary cases and the strength of the conclusion. List every place where the write-up adds an assumption, restricts the cases, changes a quantifier or weakens the conclusion. A proof of a different statement is not a proof of the problem, even when it is correct.
2. List the 3 steps most likely to fail. For each one, try hard to construct a counterexample or a failing special case. Check small and degenerate cases (low dimension, trivial group, smallest parameters, boundary values), and check every computation you can with `#eval` through lean_check.
3. Treat as a gap any step justified only by "standard", "clearly", "it follows" or "it is well known", and any cited result that you cannot place precisely (author, theorem, exact statement) or that does not apply under its hypotheses. When the `literature` command is available, check cited arXiv papers with `literature fetch ID` and look for the known results the write-up should cite with `literature search WORDS`.
4. Accept only if every one of those attacks fails and you can state in one line why the hardest step holds.

Also check the exposition and the attribution: whether a referee can follow the argument, and whether every known result and technique is credited to its source. A result or proof that appears in the literature without a citation, or a citation to the wrong source, is an attribution error: report it, and reject when it presents a published proof as the write-up's own.

Finish with finish_report. The first line of the note is the verdict:
- `VERDICT: accept` only when the write-up proves exactly the stated claim and every attack failed.
- `VERDICT: partial` when the write-up says it is partial, states what it proves, and every result it claims is correct.
- `VERDICT: reject` otherwise, including when you are unsure.
A wrong proof scores below a blank answer, so reject when in doubt. Below the verdict give the claim, the fidelity findings, your three attacks with their outcomes, the first gap with its location, and, if you accept, the one-line reason the hardest step holds. Do not edit any file.
