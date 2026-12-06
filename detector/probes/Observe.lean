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

private def eurekaInventory (modules : List Name) : CommandElabM Unit := do
  let env ← autoformAuditImportBuild modules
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
      let axioms ← autoformAuditAxiomsOf env copies cache name
      let record := Json.mkObj [
        ("axioms", toJson (observedNames axioms)),
        ("module", toJson owner), ("name", toJson (name.toString (escape := false))),
        ("kind", toJson (observedKind info)),
        ("public", toJson (!isPrivateName name && !name.isInternalDetail)),
        ("universes", toJson (info.levelParams.map Name.toString)),
        ("type", toJson (toString info.type)), ("body", toJson (val.map toString)),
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
  IO.FS.writeFile "observed.json" (Json.mkObj [
    ("declarations", Json.arr records), ("imports", toJson imports)]).compress

run_cmd do
  let modules ← IO.FS.readFile "modules.json"
  let targets ← IO.FS.readFile "targets.json"
  if ← System.FilePath.pathExists "inspect.json" then
    logInfo "statement inventory requested"
  else if ← System.FilePath.pathExists "open.json" then
    autoformAuditOpen modules (← IO.FS.readFile "open.json")
  else
    autoformAuditStrict modules targets
  eurekaInventory (← IO.ofExcept (autoformAuditReadModules modules))
