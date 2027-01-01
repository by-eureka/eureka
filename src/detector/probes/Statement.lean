-- Extract only the statement and definitions it uses, in the separately imported environment.
open Lean Meta Elab Command

private def printExpr (e : Expr) : MetaM String := do
  try pure (← ppExpr e).pretty catch _ => pure (kernelText e)

private def fullExpr (e : Expr) : MetaM Json := do
  return Json.mkObj [("pretty", toJson (← printExpr e)), ("kernel", toJson (kernelText e))]

private def describe (env : Environment) (n : Name) (ci : ConstantInfo)
    (render : Expr → MetaM Json) : MetaM (Json × Array Name) := do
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
    fields := (label, ← render e) :: fields
    uses := uses ++ e.getUsedConstants
  return (Json.mkObj fields, uses)

private def eurekaStatement (env : Environment) (targets : Array String)
    (render : Expr → MetaM Json := fullExpr) (includePredicates := false) : MetaM Json := do
  let mut todo := targets.map String.toName
  for n in todo do
    unless (env.find? n).any (fun c ↦ c.isTheorem) do
      throwError "missing theorem {n}"
  let mut seen : NameSet := {}
  let mut declarations := #[]
  let mut boundary := #[]
  let mut predicates := #[]
  while !todo.isEmpty do
    let n := todo.back!
    todo := todo.pop
    if seen.contains n then continue
    seen := seen.insert n
    let localDecl := (env.getModuleIdxFor? n).any fun idx ↦
      (`Proofs).isPrefixOf env.header.moduleNames[idx]!
    if localDecl then
      let some info := env.find? n | throwError "missing declaration {n}"
      let (entry, uses) ← describe env n info render
      declarations := declarations.push entry
      todo := todo ++ uses
    else
      boundary := boundary.push n.toString
      -- A relation's name and type alone need not tell the reader which
      -- argument plays which role. Show the actual body, one step deep.
      if includePredicates then
        if let some (.defnInfo d) := env.find? n then
          if d.type.getForallBody.isProp then
            predicates := predicates.push <| Json.mkObj [
              ("name", toJson n.toString), ("definition", ← render d.value)]
  let fields := [("targets", toJson targets), ("declarations", Json.arr declarations),
    ("library_constants", toJson boundary)]
  return Json.mkObj (if includePredicates then ("predicates", Json.arr predicates) :: fields else fields)

-- The printer needs the constants' binder information to elide implicit
-- arguments. Use the same extension-free import as the kernel replay.
-- Keep lambda domains visible, including membership proofs in indexed
-- unions. No project notation, delaborators or initializers are loaded.
private def compactStatement (env : Environment) (targets : Array String) : MetaM Json :=
  withEnv env <| withOptions (fun o =>
    (o.setBool `pp.fieldNotation false).setBool `pp.funBinderTypes true) <|
    eurekaStatement env targets (fun e => do return toJson (← printExpr e)) true
