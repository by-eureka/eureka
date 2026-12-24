//! Operator-authored tasks. Source bytes come from Git objects, never the working tree.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::Path,
    process::Command,
};
use worktrees::RelPath;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub revision: String,
    pub tasks: Vec<Task>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coverage: Vec<Coverage>,
    #[serde(default, skip_serializing_if = "Profile::is_default")]
    pub profile: Profile,
}

/// The same mathematical workflow accepts manuscripts, specifications and programs.
#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    #[serde(default)]
    pub context: String,
    #[serde(default)]
    pub library: Library,
}
#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Library {
    #[default]
    Core,
    Mathlib,
    #[value(name = "tauceti")]
    #[serde(rename = "tauceti")]
    TauCeti,
}
impl Profile {
    fn is_default(&self) -> bool {
        self == &Self::default()
    }
    pub fn lakefile(&self) -> &'static str {
        match self.library {
            Library::Core => include_str!("../../../examples/core/lakefile.toml"),
            Library::Mathlib => include_str!("../../../examples/simple/lakefile.toml"),
            Library::TauCeti => include_str!("../../../examples/tauceti/lakefile.toml"),
        }
    }
    pub fn manifest(&self) -> &'static str {
        match self.library {
            Library::Core => include_str!("../../../examples/core/lake-manifest.json"),
            Library::Mathlib => include_str!("../../../examples/simple/lake-manifest.json"),
            Library::TauCeti => include_str!("../../../examples/tauceti/lake-manifest.json"),
        }
    }
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Coverage {
    pub area: String,
    pub disposition: Disposition,
    pub rationale: String,
    #[serde(default)]
    pub obligations: Vec<String>,
}
#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    Mapped,
    Decomposed,
    Deferred,
    Excluded,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub id: String,
    pub goal: String,
    /// Advertised results of a draft, or source context for a contracted target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub claims: Vec<Claim>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supporting: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub statement: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumptions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclusions: Vec<String>,
    /// Read an operator's statement before its proof is finished.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub statements: Vec<String>,
    /// Advisory references, including cyclic relationships, never block proof work.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<String>,
    /// Pinned background material, such as a definition or measurement.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub observations: Vec<Source>,
    pub sources: Vec<Source>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imports: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract: Option<Contract>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    pub name: String,
    pub statement: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Source>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumptions: Vec<String>,
}

// Lean.Elab.Import rejects these module components on every OS. The
// general task ID check already excludes non-ASCII names.
fn reserved_module_name(id: &str) -> bool {
    matches!(
        id.to_ascii_uppercase().as_bytes(),
        b"CON"
            | b"PRN"
            | b"AUX"
            | b"NUL"
            | [b'C', b'O', b'M', b'1'..=b'9']
            | [b'L', b'P', b'T', b'1'..=b'9']
    )
}

impl Task {
    pub fn draft(id: String, path: String, goal: String) -> Self {
        Self {
            id,
            goal,
            sources: vec![Source { path, lines: None }],
            statement: String::new(),
            assumptions: vec![],
            exclusions: vec![],
            related: vec![],
            observations: vec![],
            claims: vec![],
            supporting: vec![],
            statements: vec![],
            depends_on: vec![],
            imports: vec![],
            contract: None,
        }
    }

    /// Freeze the draft's advertised targets along with its Lean source.
    pub fn with_contract(self, text: String) -> Self {
        let names = self.targets();
        self.with_targets(text, names)
    }

    pub fn with_targets(mut self, text: String, theorems: Vec<String>) -> Self {
        self.contract = Some(Contract {
            file: format!("{}.lean", self.id),
            theorems,
            text,
        });
        self
    }

    /// Exact Lean file shared by workers, retry checks and offline verification.
    pub fn contract_source(&self) -> Option<String> {
        let contract = self.contract.as_ref()?;
        Some(super::import_header(&self.imports) + &contract.text)
    }

    pub fn claim_context(&self, repo: &Path, revision: &str) -> Result<String> {
        let mut text = String::new();
        for claim in &self.claims {
            text.push_str(&serde_json::to_string(claim)?);
            text.push('\n');
            for s in &claim.sources {
                text.push_str(&s.excerpt(repo, revision)?.0);
            }
        }
        Ok(text)
    }

    pub fn observation_context(&self, repo: &Path, revision: &str) -> Result<String> {
        let mut text = String::new();
        for source in &self.observations {
            text.push_str(&source.excerpt(repo, revision)?.0);
        }
        Ok(text)
    }

    pub fn targets(&self) -> Vec<String> {
        if let Some(contract) = &self.contract {
            contract.theorems.clone()
        } else if self.claims.is_empty() {
            vec!["Swarm.proposal".into()]
        } else {
            self.claims.iter().map(|c| c.name.clone()).collect()
        }
    }
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub file: String,
    pub theorems: Vec<String>,
    #[serde(skip)]
    pub text: String,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub path: String,
    /// Inclusive one-based lines. Omit to supply the complete file.
    pub lines: Option<[usize; 2]>,
}

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl Plan {
    pub fn load(file: &Path, repo: &Path) -> Result<(Self, String)> {
        let parent = file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let bytes = std::fs::read(file)?;
        let mut fingerprint = Sha256::new();
        fingerprint.update(digest(&bytes));
        let mut plan: Self = serde_json::from_slice(&bytes).context("parse swarm plan")?;
        ensure!(
            plan.revision.len() == 40 && plan.revision.bytes().all(|b| b.is_ascii_hexdigit()),
            "expected full Git commit SHA"
        );
        ensure!(
            git(repo, &["cat-file", "-t", &plan.revision])? == b"commit\n",
            "revision must be a commit"
        );
        plan.validate()?;
        for t in &mut plan.tasks {
            if let Some(c) = &mut t.contract {
                let rel = RelPath::new(&c.file)?;
                c.text = String::from_utf8(worktrees::read_beneath(
                    parent,
                    &rel,
                    crate::proof_files::MAX_FILE,
                )?)?;
                ensure!(
                    !c.theorems.is_empty() && c.theorems.iter().all(|s| !s.trim().is_empty()),
                    "contract must name its theorems"
                );
                fingerprint.update(digest(c.text.as_bytes()));
            }
        }
        Ok((plan, format!("{:x}", fingerprint.finalize())))
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(!self.tasks.is_empty(), "empty task list");
        let ids: BTreeSet<_> = self.tasks.iter().map(|t| t.id.as_str()).collect();
        ensure!(ids.len() == self.tasks.len(), "duplicate task id");
        for t in &self.tasks {
            ensure!(
                !t.id.is_empty()
                    && t.id.len() <= 80
                    && t.id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
                "invalid task id {:?}",
                t.id
            );
            ensure!(
                t.contract.is_none() || !reserved_module_name(&t.id),
                "Lean reserves the module name {:?}. Rename the task and its imports.",
                t.id
            );
            ensure!(
                !t.goal.trim().is_empty() && !t.sources.is_empty(),
                "empty assignment {}",
                t.id
            );
            let targets = t.targets();
            let mut names = BTreeSet::new();
            for name in targets.iter().chain(&t.supporting) {
                crate::verify::quoted_name(name)?;
                ensure!(
                    names.insert(name),
                    "duplicate claim or supporting declaration {name}"
                );
            }
            let mut described = BTreeSet::new();
            for c in &t.claims {
                ensure!(
                    targets.contains(&c.name)
                        && described.insert(&c.name)
                        && !c.statement.trim().is_empty(),
                    "invalid claim {} in {}",
                    c.name,
                    t.id
                );
            }
            for s in t
                .sources
                .iter()
                .chain(&t.observations)
                .chain(t.claims.iter().flat_map(|c| &c.sources))
            {
                RelPath::new(&s.path)?;
                if let Some([lo, hi]) = s.lines {
                    ensure!(lo > 0 && lo <= hi, "invalid line range in {}", t.id);
                }
            }
            let mut unique = BTreeSet::new();
            for d in &t.depends_on {
                ensure!(unique.insert(d), "duplicate prerequisite {d}");
                ensure!(ids.contains(d.as_str()), "unknown prerequisite {d}");
            }
        }
        let contracted: BTreeSet<_> = self
            .tasks
            .iter()
            .filter(|t| t.contract.is_some())
            .map(|t| &t.id)
            .collect();
        for t in &self.tasks {
            for (edges, statement) in [(&t.statements, true), (&t.related, false)] {
                let mut distinct = BTreeSet::new();
                for id in edges {
                    ensure!(
                        *id != t.id && ids.contains(id.as_str()) && distinct.insert(id),
                        "unknown, repeated or self reference {id} in {}",
                        t.id
                    );
                    ensure!(
                        !statement || contracted.contains(id),
                        "statement reference {id} needs a contract"
                    );
                }
            }
            let mut seen = BTreeSet::new();
            for parent in &t.imports {
                ensure!(
                    seen.insert(parent)
                        && t.depends_on.contains(parent)
                        && contracted.contains(parent),
                    "{} must import a distinct, contracted prerequisite: {parent}",
                    t.id
                );
            }
        }
        let mut areas = BTreeSet::new();
        for item in &self.coverage {
            ensure!(
                !item.area.trim().is_empty()
                    && areas.insert(&item.area)
                    && !item.rationale.trim().is_empty(),
                "coverage needs a unique area and a rationale"
            );
            let mut distinct = BTreeSet::new();
            ensure!(
                item.obligations
                    .iter()
                    .all(|id| ids.contains(id.as_str()) && distinct.insert(id)),
                "unknown or repeated coverage obligation"
            );
            ensure!(
                item.disposition != Disposition::Decomposed || !item.obligations.is_empty(),
                "decomposed coverage needs obligations"
            );
        }
        let mut queue = Ready::new(self, |_| false);
        let mut count = 0;
        while let Some(task) = queue.pop() {
            count += 1;
            queue.complete(&task.id);
        }
        ensure!(count == self.tasks.len(), "task dependency cycle");
        Ok(())
    }
}

/// Release each edge once, including on resume. Failed parents never release children.
pub struct Ready<'a> {
    tasks: BTreeMap<&'a str, &'a Task>,
    pending: BTreeMap<&'a str, usize>,
    children: BTreeMap<&'a str, Vec<&'a str>>,
    ready: VecDeque<&'a str>,
}

impl<'a> Ready<'a> {
    pub fn new(plan: &'a Plan, done: impl Fn(&str) -> bool) -> Self {
        let tasks = plan.tasks.iter().map(|t| (t.id.as_str(), t)).collect();
        let mut q = Self {
            tasks,
            pending: BTreeMap::new(),
            children: BTreeMap::new(),
            ready: VecDeque::new(),
        };
        for t in &plan.tasks {
            if done(&t.id) {
                continue;
            }
            let mut waiting = 0;
            for d in t.depends_on.iter().filter(|d| !done(d)) {
                q.children.entry(d).or_default().push(&t.id);
                waiting += 1;
            }
            q.pending.insert(&t.id, waiting);
            if waiting == 0 {
                q.ready.push_back(&t.id);
            }
        }
        q
    }

    /// Prefer saved work and shared prerequisites in the initial dispatch wave.
    pub fn prioritize(&mut self, repair: impl Fn(&str) -> bool) {
        use std::cmp::Reverse;
        self.ready.make_contiguous().sort_by_key(|id| {
            (
                !repair(id),
                Reverse(self.children.get(id).map_or(0, Vec::len)),
            )
        });
    }

    pub fn pop(&mut self) -> Option<&'a Task> {
        self.ready.pop_front().map(|id| self.tasks[id])
    }

    pub fn complete(&mut self, id: &str) {
        for child in self.children.remove(id).unwrap_or_default() {
            let remaining = self.pending.get_mut(child).unwrap();
            *remaining -= 1;
            if *remaining == 0 {
                self.ready.push_back(child);
            }
        }
    }
}

pub fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("git")
        .args(["--no-replace-objects", "--literal-pathspecs"])
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()?;
    ensure!(
        out.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(out.stdout)
}

impl Source {
    pub fn excerpt(&self, repo: &Path, revision: &str) -> Result<(String, [usize; 2])> {
        let object = format!("{revision}:{}", self.path);
        let bytes = git(repo, &["cat-file", "-s", &object])?;
        let size: u64 = std::str::from_utf8(&bytes)?.trim().parse()?;
        ensure!(
            size <= crate::proof_files::MAX_FILE,
            "oversized source blob {}",
            self.path
        );
        let source = String::from_utf8(git(repo, &["cat-file", "blob", &object])?)?;
        let n = source.lines().count();
        let [lo, hi] = self.lines.unwrap_or([1, n]);
        ensure!(
            lo >= 1 && lo <= hi && hi <= n,
            "empty or out-of-range excerpt {object}:{lo}-{hi} ({n} lines)"
        );
        let mut out = format!("## {object} lines {lo}-{hi}\n");
        use std::fmt::Write;
        for (i, line) in source.lines().enumerate().take(hi).skip(lo - 1) {
            writeln!(out, "{:>5}  {line}", i + 1)?;
        }
        Ok((out, [lo, hi]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reject_invalid_graphs_paths_and_unverified_imports() {
        let first = json!({"id":"first","goal":"read","sources":[{"path":"a.c"}]});
        let second = json!({"id":"second","goal":"use","sources":[{"path":"b.c","lines":[1,2]}],"depends_on":["first"]});
        let validate = |tasks| {
            serde_json::from_value::<Plan>(json!({"revision":"unused","tasks":tasks}))
                .unwrap()
                .validate()
        };
        assert!(validate(json!([second, first])).is_ok());
        assert!(validate(json!([first, first])).is_err());
        assert!(validate(json!([second])).is_err());
        let mut module = first.clone();
        module["contract"] = json!({"file":"A.lean","theorems":["aux"]});
        for id in ["aux", "Con", "NUL", "prn", "com1", "LpT9"] {
            module["id"] = id.into();
            assert!(validate(json!([module])).is_err(), "{id}");
        }
        for id in ["aux_defs", "com0", "lpt10"] {
            module["id"] = id.into();
            assert!(validate(json!([module])).is_ok(), "{id}");
        }
        for (field, value) in [
            ("id", json!("../x")),
            ("depends_on", json!(["second"])),
            ("imports", json!(["first"])),
            ("sources", json!([{"path":"../x"}])),
            ("sources", json!([{"path":"x","lines":[0,3]}])),
        ] {
            let mut changed = second.clone();
            changed[field] = value;
            assert!(validate(json!([first, changed])).is_err());
        }
        let mut cycle = first.clone();
        cycle["depends_on"] = json!(["second"]);
        assert!(validate(json!([second, cycle])).is_err());
    }
}
