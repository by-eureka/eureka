use super::*;

// Compare direct evidence and propagate the change along actual type and proof dependencies.
// Both old and new graphs matter when an edge or a declaration has disappeared.
pub(super) fn compare(previous: &Path, current: &Observed, receipt: &Value) -> Result<Value> {
    let old: Value = serde_json::from_slice(&read_beneath(
        previous,
        &RelPath::new("audit.json")?,
        MAX_OBJECT,
    )?)?;
    ensure!(
        old["kernel"]
            .as_str()
            .is_some_and(|s| s.starts_with("kernel trust clean (")),
        "expected a previous strict package audit"
    );
    let bytes = read_beneath(previous, &RelPath::new("observed.json")?, MAX_OBJECT)?;
    ensure!(
        old["observed_sha256"] == digest(&bytes),
        "previous observation digest mismatch"
    );
    let before: Observed = serde_json::from_slice(&bytes)?;
    let old_idx = before.index()?;
    let new_idx = current.index()?;
    let mut reread = BTreeSet::new();
    let mut replay = BTreeSet::new();
    let mut todo = Vec::new();
    let mut reverse = BTreeMap::<&str, BTreeSet<(&str, bool)>>::new();
    for d in before.declarations.iter().chain(&current.declarations) {
        for n in &d.type_uses {
            reverse.entry(n).or_default().insert((&d.name, true));
        }
        for n in &d.body_uses {
            reverse
                .entry(n)
                .or_default()
                .insert((&d.name, d.kind != "theorem"));
        }
    }
    let context_changed = [
        "toolchain",
        "image_id",
        "library_manifest_sha256",
        "checker_sha256",
    ]
    .iter()
    .any(|&k| old[k] != receipt[k]);
    let mut changed_modules = BTreeSet::new();
    let mut importing = BTreeMap::<&str, BTreeSet<&str>>::new();
    let mut scope: Vec<_> = before
        .imports
        .keys()
        .chain(current.imports.keys())
        .filter(|m| before.imports.get(*m) != current.imports.get(*m))
        .map(String::as_str)
        .collect();
    for (m, imports) in before.imports.iter().chain(&current.imports) {
        for dependency in imports {
            importing.entry(dependency).or_default().insert(m);
        }
    }
    while let Some(m) = scope.pop() {
        if changed_modules.insert(m)
            && let Some(users) = importing.get(m)
        {
            scope.extend(users.iter().copied());
        }
    }
    for &n in old_idx.keys().chain(new_idx.keys()) {
        let (Some(a), Some(b)) = (old_idx.get(n), new_idx.get(n)) else {
            todo.push((n, true));
            continue;
        };
        let imports_changed = changed_modules.contains(a.module.as_str())
            || changed_modules.contains(b.module.as_str());
        if context_changed
            || imports_changed
            || a.module != b.module
            || a.kind != b.kind
            || a.signature != b.signature
            || a.type_uses != b.type_uses
            || a.axioms != b.axioms
        {
            todo.push((n, true));
        } else if a.body != b.body {
            todo.push((n, b.kind != "theorem"));
        }
    }
    while let Some((n, semantic)) = todo.pop() {
        let fresh = if semantic {
            reread.insert(n)
        } else {
            replay.insert(n)
        };
        if fresh && let Some(users) = reverse.get(n) {
            todo.extend(
                users
                    .iter()
                    .map(|&(user, meaning)| (user, semantic && meaning)),
            );
        }
    }
    replay.retain(|n| !reread.contains(n));
    let source_changes: Vec<_> = receipt["claim_source_sha256"]
        .as_object()
        .context("missing source digests")?
        .iter()
        .filter(|(name, hash)| old["claim_source_sha256"][name] != **hash)
        .map(|(name, _)| name)
        .collect();
    Ok(
        json!({"previous_artifact_sha256":old["artifact_sha256"],"reread_statement":reread,
        "recheck_proof":replay,"reassess_source":source_changes,
        "changed_import_scope":changed_modules,"environment_changed":context_changed}),
    )
}
