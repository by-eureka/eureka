-- The controller supplies imports before this file. Extract statement dependencies only.
open Lean Meta Elab Command

private def describe (n : Name) (ci : ConstantInfo) : MetaM (Json × Array Name) := do
  let mut expressions := #[("type", ci.type)]
  match ci with
  | .defnInfo d => expressions := expressions.push ("definition", d.value)
  | .opaqueInfo d => expressions := expressions.push ("opaque", d.value)
  | .inductInfo d =>
    for ctor in d.ctors do
      expressions := expressions.push (ctor.toString, (← getConstInfo ctor).type)
  | _ => pure ()
  let mut fields := [("name", toJson n.toString), ("universes", toJson (ci.levelParams.map Name.toString))]
  let mut uses := #[]
  for (label, e) in expressions do
    fields := (label, Json.mkObj [("pretty", toJson (← ppExpr e).pretty),
      ("kernel", toJson (toString e))]) :: fields
    uses := uses ++ e.getUsedConstants
  return (Json.mkObj fields, uses)

run_cmd liftTermElabM do
  let env ← getEnv
  let input ← IO.FS.readFile "targets.json"
  let targets ← IO.ofExcept ((Json.parse input).bind (fromJson? (α := Array String)))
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
      let (entry, uses) ← describe n (← getConstInfo n)
      declarations := declarations.push entry
      todo := todo ++ uses
    else
      boundary := boundary.push n.toString
  let data := Json.mkObj [("targets", toJson targets), ("declarations", Json.arr declarations),
    ("library_constants", toJson boundary)]
  IO.FS.writeFile "statement.json" data.compress
