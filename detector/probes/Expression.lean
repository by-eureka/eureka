-- Serialize a term without expanding shared subexpressions at every use.
-- Children precede parents. The final node is the root.
private structure ExprTable where
  ids : ExprStructMap Nat := {}
  nodes : Array Json := #[]

private partial def recordNode (e : Expr) : StateM ExprTable Nat := do
  if let some i := (← get).ids[ExprStructEq.mk e]? then return i
  let node ← match e with
    | .app f a => pure <| toJson ("app", ← recordNode f, ← recordNode a)
    | .lam n t b bi => pure <| toJson ("lam", n, reprStr bi, ← recordNode t, ← recordNode b)
    | .forallE n t b bi => pure <| toJson ("forall", n, reprStr bi, ← recordNode t, ← recordNode b)
    | .letE n t v b nd => pure <| toJson ("let", n, nd, ← recordNode t, ← recordNode v, ← recordNode b)
    | .proj n i a => pure <| toJson ("proj", n, i, ← recordNode a)
    | .mdata _ a => pure <| toJson ("mdata", ← recordNode a)
    | atom => pure <| toJson (reprStr atom)
  let i := (← get).nodes.size
  modify fun s => { ids := s.ids.insert e i, nodes := s.nodes.push node }
  return i

private def expressionNodes (e : Expr) : Array Json :=
  ((recordNode e).run {}).2.nodes

-- Keep ordinary terms readable. A definition can recur in every target's
-- packet, all of which share the same capture limit.
private def maxTreeNodes : Nat := 64 * 1024

-- Like Expr.sizeWithoutSharing, but bound the count and visit each shared
-- subterm once. Computing the full tree just to size it can be exponential.
private partial def boundedTreeSize (e : Expr) : StateM (ExprStructMap Nat) Nat := do
  let key := ExprStructEq.mk e
  if let some n := (← get)[key]? then return n
  let size ← e.foldlM (fun n child => do
    if n > maxTreeNodes then return n
    return n + (← boundedTreeSize child)) 1
  modify (·.insert key size)
  return size

private def kernelText (e : Expr) : String := Id.run do
  if ((boundedTreeSize e).run {}).1 ≤ maxTreeNodes then return toString e
  let lines := (expressionNodes e).mapIdx fun i node => s!"#{i} {node.compress}"
  return "Expression DAG, root first. Child indices refer to numbered nodes.\n" ++
    String.intercalate "\n" lines.toList.reverse
