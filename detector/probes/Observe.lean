-- Appended to the vendored checker. Only the toolchain supplies imports and extensions.
private def observedNames (xs : Array Name) : Array String :=
  (xs.map (·.toString (escape := false))).qsort (· < ·)

private def observedKind : ConstantInfo → String
  | .defnInfo _ => "definition"
  | .thmInfo _ => "theorem"
  | .axiomInfo _ => "axiom"
  | .opaqueInfo _ => "opaque"
  | .inductInfo _ => "inductive"
  | .ctorInfo _ => "constructor"
  | .recInfo _ => "recursor"
  | .quotInfo _ => "quotient"

-- The kernel checks the actual proof. For change tracking, serialize its
-- expression DAG once per theorem. Printing a tree expands every shared
-- subterm at every occurrence and can exhaust the observation limit.
private structure ProofTable where
  ids : ExprStructMap Nat := {}
  nodes : Array Json := #[]

private partial def proofNode (e : Expr) : StateM ProofTable Nat := do
  if let some i := (← get).ids[ExprStructEq.mk e]? then return i
  let node ← match e with
    | .app f a => pure <| toJson ("app", ← proofNode f, ← proofNode a)
    | .lam n t b bi => pure <| toJson ("lam", n, reprStr bi, ← proofNode t, ← proofNode b)
    | .forallE n t b bi => pure <| toJson ("forall", n, reprStr bi, ← proofNode t, ← proofNode b)
    | .letE n t v b nd => pure <| toJson ("let", n, nd, ← proofNode t, ← proofNode v, ← proofNode b)
    | .proj n i a => pure <| toJson ("proj", n, i, ← proofNode a)
    | .mdata _ a => pure <| toJson ("mdata", ← proofNode a)
    | atom => pure <| toJson (reprStr atom)
  let i := (← get).nodes.size
  modify fun s => { ids := s.ids.insert e i, nodes := s.nodes.push node }
  return i

private def observedBody (info : ConstantInfo) (e : Expr) : String :=
  if info.isTheorem then
    (Json.arr ((proofNode e).run {}).2.nodes).compress
  else
    toString e

private def eurekaInventory (env : Environment) (modules : List Name) : CommandElabM Unit := do
  let copies := autoformAuditSharedCopies env
  let cache ← IO.mkRef ({} : Std.HashMap Name (Array Name))
  let mut records := #[]
  let mut imports := #[]
  for moduleName in modules do
    let some idx := env.getModuleIdx? moduleName | throwError "missing module {moduleName}"
    let data := env.header.moduleData[idx.toNat]!
    let owner := moduleName.toString (escape := false)
    imports := imports.push (owner, observedNames (data.imports.map (·.module)))
    for name in data.constNames, info in data.constants do
      let val := match info with
        | .thmInfo t => some t.value
        | .opaqueInfo d => some d.value
        | .defnInfo d => some d.value
        | _ => none
      let mut semantic := info.type.getUsedConstants
      if let .inductInfo d := info then semantic := semantic ++ d.ctors.toArray
      let bodyUses := (val.map Expr.getUsedConstants).getD #[]
      -- A proof that is a bare constant can forward a whole goal to another
      -- worker. An application of a lemma can be a genuine reduction.
      let directRef := val.bind fun e => e.consumeMData.constName?
      let axioms ← autoformAuditAxiomsOf env copies cache name
      let record := Json.mkObj [
        ("alias", toJson (directRef.map (·.toString (escape := false)))),
        ("axioms", toJson (observedNames axioms)),
        ("module", toJson owner), ("name", toJson (name.toString (escape := false))),
        ("kind", toJson (observedKind info)),
        ("public", toJson (!isPrivateName name && !name.isInternalDetail)),
        ("universes", toJson (info.levelParams.map Name.toString)),
        ("type", toJson (toString info.type)), ("body", toJson (val.map (observedBody info))),
        ("type_uses", toJson (observedNames semantic)), ("body_uses", toJson (observedNames bodyUses))]
      records := records.push record
  let table ← IO.ofExcept (autoformAuditReadTargets (← IO.FS.readFile "targets.json"))
  for (name, task, _, _) in table do
    let owner := (`Proofs.Accepted).str task
    unless (env.find? name).any (·.isTheorem) && (env.getModuleIdxFor? name).any
        (fun i => env.header.moduleNames[i]! == owner) do
      throwError "missing theorem {name} in expected module {owner}"
  let groups ← IO.ofExcept ((Json.parse (← IO.FS.readFile "groups.json")).bind
    (fromJson? (α := Array (Array String))))
  let packets ← liftTermElabM do groups.mapM fun names => do eurekaStatement env names
  IO.FS.writeFile "blind.json" (Json.arr packets).compress
  if ← System.FilePath.pathExists "compact.json" then
    let #[names] := groups | throwError "a reading needs one target group"
    let compact ← liftTermElabM <| compactStatement env names
    IO.FS.writeFile "compact.json" compact.compress
  IO.FS.writeFile "observed.json" (Json.mkObj [
    ("declarations", Json.arr records), ("imports", toJson imports)]).compress

run_cmd do
  let modules ← IO.FS.readFile "modules.json"
  let targets ← IO.FS.readFile "targets.json"
  let names ← IO.ofExcept (autoformAuditReadModules modules)
  let env ←
    if ← System.FilePath.pathExists "inspect.json" then do
      logInfo "statement inventory requested"
      autoformAuditImportBuild names
    else if ← System.FilePath.pathExists "open.json" then
      autoformAuditOpen modules (← IO.FS.readFile "open.json")
    else
      autoformAuditStrict modules targets
  eurekaInventory env names
