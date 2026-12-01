export const workflows = [
  ["autoprove", "Autonomous proof search, followed by independent verification"],
  ["prove", "Guided proof search with a verified result or handoff"],
  ["disprove", "Prove the negation of a configured theorem"],
  ["draft", "Draft Lean declarations with intended proof holes"],
  ["formalize", "Translate an informal claim into Lean"],
  ["autoformalize", "Work through a queue of informal claims"],
  ["refactor", "Improve a proof and independently verify it"],
  ["golf", "Shorten a proof and independently verify it"],
  ["review", "Review source with Lean evidence"],
  ["diagnose", "Diagnose Lean errors"],
  ["learn", "Explain the supplied source with Lean evidence"],
  ["checkpoint", "Verify a finished proof or report remaining obligations"],
] as const;
export type Workflow = typeof workflows[number][0];
export const isWorkflow = (v: unknown): v is Workflow => workflows.some(([name]) => name === v);
