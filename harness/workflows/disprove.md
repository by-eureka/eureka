Identify the exact quantified proposition and negate the whole claim. Read the generated refutation goal and its imported original declaration. For a universal property, look for a small input satisfying every hypothesis but violating the conclusion. For an implication prove its antecedent and refute its consequent. For an existential claim a single failed candidate is insufficient.

Check the universe of a proposed witness early. If a type parameter in the generated goal is fixed at an arbitrary universe, try `ULift (Fin n)` and transport the data along `Equiv.ulift`.

Use lean_check to evaluate concrete cases or test a closed example. Classify these as potential witnesses until you have a term of the entire negation. Build the refutation with an explicit witness, specialize the assumed universal statement, and derive False using an exact contradiction, decide or arithmetic as appropriate. Never use the unfinished source theorem as evidence. Save and sync the generated proof, then submit. Only the independent verifier certifies a refutation.

If the search is inconclusive, use finish_report. Give the actual bounds of any finite search and any hypotheses left unchecked. An empty search does not establish the original claim. A short report is enough.
