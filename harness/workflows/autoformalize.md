Extract a queue of claims from the supplied informal source. Map them to Lean declarations and order them by dependency. For each claim, identify types and quantifiers, search for existing formulations, and probe a proposed signature with lean_check. Preserve the mathematical strength, including boundary cases. State any interpretation you have to choose.

Check what the prose asks for beyond the displayed formulas. Keep independent parameters independent. For each named quantity, fix the source inputs and ask whether the Lean statement still lets you choose its value. Connect it to the defining object or identity in the source.

If a method is requested, formalize the computation and its guarantees. Derive any cost bound from the operations performed. For example, a step can return its result and the cost incurred, accumulating the costs of any subroutines it calls. State the bound in the problem's parameters without inventing cutoffs.

Test a delicate definition on inputs that distinguish plausible readings. Check both orders of unequal arguments as well as ties. Preserve the order of operations, including when a parameter becomes fixed. For a single witness, try two. Two roots violate “there exists a single root”. Two bounds can satisfy “there exists a single bound for all terms”. Identify what varies while that bound stays fixed.

Check whether an existence or uniqueness assumption could make the theorem vacuous and whether a default value changes its domain. When the question restricts what a construction may use, give a rule whose dependencies can be inspected. A property of the result alone can miss that restriction.

For a whole paper, read its text in order with read_file, starting at start_byte 0 and following the returned offsets. Use the paper's own numbering to report coverage. Count a result that assumes an intermediate estimate as conditional until that estimate follows from the original hypotheses.

For an open question, distinguish the given data from a proposed answer. Test your choice on a small instance when possible. If you find a counterexample to your own answer, replace that answer or flag the unresolved issue explicitly. A missing library definition can be built from more basic objects.

Draft related declarations in their assigned modules and sync. For a statement-only assignment, stop once the complete statement elaborates. Call finish_report with a concise source mapping and any material interpretation choices. Leave the requested theorem body open for review.

For assignments that include proofs, apply the autoprove cycle to close each proof. If the statement itself is wrong, return to the informal claim before redrafting a newly proposed header. A failed proof alone does not justify weakening the claim. Save dependencies and refresh importers before relying on downstream checks. Report each claim, declaration, evidence, and remaining obligation. The files are proposals until a human accepts the translation as a trusted challenge.
