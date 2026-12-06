-- Extract only the statement and definitions it uses, in the separately imported environment.
open Lean Meta Elab Command

private def describe (env : Environment) (n : Name) (ci : ConstantInfo) : MetaM (Json × Array Name) := do
  let mut expressions := #[("type", ci.type)]
  match ci with
  | .defnInfo d => expressions := expressions.push ("definition", d.value)
  | .opaqueInfo d => expressions := expressions.push ("opaque", d.value)
  | .inductInfo d =>
    for ctor in d.ctors do
      let some info := env.find? ctor | throwError "missing constructor {ctor}"
      expressions := expressions.push (ctor.toString, info.type)
  | _ => pure ()
  let mut fields := [("name", toJson n.toString), ("universes", toJson (ci.levelParams.map Name.toString))]
  let mut uses := #[]
  for (label, e) in expressions do
    let pretty ← try pure (← ppExpr e).pretty catch _ => pure (toString e)
    fields := (label, Json.mkObj [("pretty", toJson pretty),
      ("kernel", toJson (toString e))]) :: fields
    uses := uses ++ e.getUsedConstants
  return (Json.mkObj fields, uses)

private def eurekaStatement (env : Environment) (targets : Array String) : MetaM Json := do
  let mut todo := targets.map String.toName
  for n in todo do
    unless (env.find? n).any (fun c ↦ c.isTheorem) do
      throwError "missing theorem {n}"
  let mut seen : NameSet := {}
  let mut declarations := #[]
  let mut boundary := #[]
  while !todo.isEmpty do
    let n := todo.back!
    todo := todo.pop
    if seen.contains n then continue
    seen := seen.insert n
    let localDecl := (env.getModuleIdxFor? n).any fun idx ↦
      (`Proofs).isPrefixOf env.header.moduleNames[idx]!
    if localDecl then
      let some info := env.find? n | throwError "missing declaration {n}"
      let (entry, uses) ← describe env n info
      declarations := declarations.push entry
      todo := todo ++ uses
    else
      boundary := boundary.push n.toString
  return Json.mkObj [("targets", toJson targets), ("declarations", Json.arr declarations),
    ("library_constants", toJson boundary)]
