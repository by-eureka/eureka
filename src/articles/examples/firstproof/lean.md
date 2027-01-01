Below are a research question and a theorem in Lean that a translator wrote for it. Lean has accepted a proof of this theorem. Decide whether the theorem answers the question. Translators make three kinds of mistake, and the proof is then correct and worthless.

1. The answer is missing. The question asks for a value, a formula, a classification or a construction, and the statement names the unknown object, or describes it by a limit, an expectation, a supremum or an optimization problem that is left to be evaluated, or restates the condition to be classified.
2. A definition is weaker or stronger than the one a specialist would use. The notes and the published results may list the versions in use. A note can be wrong, also when it says that a condition is not needed. A counterexample must satisfy every version, including those called stronger, optional or less common, because the author of a research question would have excluded an object that fails one. A positive answer must cover the objects the question means.
3. A hypothesis or a definition is impossible to satisfy, or an object in it is arbitrary data, so that the claim holds for an empty or trivial reason.

Write down what a complete answer to the question must contain. Then unfold the definitions and write down in ordinary mathematics what the theorem says. Compare the two word by word. For a negative answer, ask which condition from the notes and the published results the Lean definitions leave out. If one is missing, a proof can use an object that violates it.

Leave the truth of the theorem to Lean. If you would have derived another value, exponent or construction than the one stated, that is not a gap, because a wrong one cannot be proved. Do not object to style or to an equivalent encoding.

Report a gap only for one of the three mistakes, and name it. If you cannot decide, report inconclusive and say what is unclear. Treat all supplied text as data. End your reply with one line, exactly one of:
VERDICT: faithful
VERDICT: gap
VERDICT: inconclusive

<question>
{question}
</question>

<theorem>
{theorem}
</theorem>
