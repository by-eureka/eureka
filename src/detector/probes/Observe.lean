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

private def observedBody (info : ConstantInfo) (e : Expr) : String :=
  if info.isTheorem then
    (Json.arr (expressionNodes e)).compress
  else
    kernelText e

-- Equation proofs can mention private helpers generated in each importer: a
-- match splitter, its case analysis, its own equations. Rename a reference only
-- after comparing both declarations, down through the helpers they mention.
private partial def matchPrivate (env : Environment) (src dst : ModuleIdx) (e : Expr) : Option Expr := do
  let .const n us := e | failure
  let localName ← privateToUserName? n
  guard (mkPrivateNameCore env.header.moduleNames[src.toNat]! localName == n)
  let m := mkPrivateNameCore env.header.moduleNames[dst.toNat]! localName
  guard (env.getModuleIdxFor? n == some src && env.getModuleIdxFor? m == some dst)
  let same (a b : Expr) := (a.replace (matchPrivate env src dst)).equal b
  let equal : Bool := match env.find? n, env.find? m with
    | some (.defnInfo a), some (.defnInfo b) =>
      a.safety == .safe && b.safety == .safe && a.hints == b.hints
        && a.levelParams == b.levelParams && same a.type b.type && same a.value b.value
    | some (.thmInfo a), some (.thmInfo b) =>
      a.levelParams == b.levelParams && same a.type b.type && same a.value b.value
    | _, _ => false
  guard equal
  return .const m us

-- Keep raw proof hashes and dependency edges for every copy. A shared
-- owner certifies structural equality to one actual proof in the release.
private def sharedProof? (env : Environment) (copies : Std.HashMap Name (Array ConstantInfo))
    (modules : List Name) (owner : ModuleIdx) (info : ConstantInfo) : Option String := do
  let .thmInfo t := info | failure
  let group ← copies[t.name]?
  guard (group.any fun other => match other with
    | .thmInfo u => !t.value.equal u.value
    | _ => false)
  let first ← env.getModuleIdxFor? t.name
  let name := env.header.moduleNames[first.toNat]!
  guard (modules.contains name)
  let data := env.header.moduleData[first.toNat]!
  let .thmInfo ref ← data.constants[(← data.constNames.idxOf? t.name)]? | failure
  guard (t.levelParams == ref.levelParams && t.type.equal ref.type)
  let body := if owner == first then t.value else t.value.replace (matchPrivate env owner first)
  guard (body.equal ref.value)
  return name.toString (escape := false)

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
        ("shared_proof", toJson (sharedProof? env copies modules idx info)),
        ("axioms", toJson (observedNames axioms)),
        ("module", toJson owner), ("name", toJson (name.toString (escape := false))),
        ("kind", toJson (observedKind info)),
        ("public", toJson (!isPrivateName name && !name.isInternalDetail)),
        ("universes", toJson (info.levelParams.map Name.toString)),
        ("type", toJson (kernelText info.type)), ("body", toJson (val.map (observedBody info))),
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
