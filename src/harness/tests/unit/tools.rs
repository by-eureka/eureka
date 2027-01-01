use super::*;
use crate::{
    tool_fixture,
    workflow::{Guides, Workflow},
};
use std::{fs, path::Path};
use tempfile::TempDir;

struct Attempt {
    dir: TempDir,
    ctx: Ctx,
}
impl Attempt {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let ctx = tool_fixture::context(dir.path()).await;
        Self { dir, ctx }
    }
    fn replies(&self, replies: Value) {
        fs::write(self.dir.path().join("replies.json"), replies.to_string()).unwrap();
    }
    fn log(&self, name: &str) -> Vec<Value> {
        let path = self.dir.path().join(name);
        if !path.exists() {
            return Vec::new();
        }
        fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
    async fn call(&self, tool: &dyn Tool, args: Value) -> Result<String> {
        tool.call(args, &self.ctx).await
    }
}
fn reply(name: &str, matching: Value, value: Value) -> Value {
    json!({"name": name, "match": matching, "reply": {"structuredContent": value, "content": []}})
}
fn run_at(text: &str, success: bool, message: &str) -> Value {
    reply(
        "lean_run_at",
        json!({"text":text}),
        json!({"messages":[message],"success":success}),
    )
}
fn spec_for(name: &str) -> ToolSpec {
    spec(name, "fixture", json!({"type":"object"}), true)
}

#[tokio::test]
async fn tools_advertise_their_argument_names_and_mutability() {
    let a = Attempt::new().await;
    fs::write(a.dir.path().join("SKILL.md"), "workflow instructions").unwrap();
    let guides = Arc::new(Guides::load(a.dir.path()).unwrap());
    let shell = Shell {
        timeout: Duration::from_secs(5),
    };
    let guide = ReadGuide(guides);
    let report = FinishReport(Workflow::Review);
    let probe = BeamTool(spec_for("lean_probe"));
    let extra = ExtraTool {
        spec: spec_for("mcp_other_probe"),
        original_name: "probe".into(),
        server: a.ctx.beam.clone(),
    };
    for (tool, name, read_only, required) in [
        (&ReadFile as &dyn Tool, "read_file", true, json!(["path"])),
        (&guide, "read_guide", true, json!(["name"])),
        (&WriteFile, "write_file", false, json!(["path", "content"])),
        (&ApplyPatch, "apply_patch", false, json!(["patch"])),
        (&shell, "shell", false, json!(["command"])),
        (&LeanCheck, "lean_check", true, Value::Null),
        (&Submit, "submit", false, Value::Null),
        (&Finish, "finish", false, json!(["note"])),
        (&report, "finish_report", false, json!(["note"])),
        (&probe, "lean_probe", true, Value::Null),
        (&extra, "mcp_other_probe", true, Value::Null),
    ] {
        let s = tool.spec();
        assert_eq!((s.name.as_str(), s.read_only), (name, read_only));
        let model = definition(&s);
        assert_eq!(model["type"], "function");
        assert_eq!(model["parameters"]["required"], required, "{name}");
        assert_eq!(model["parameters"], s.input_schema);
    }
    assert_eq!(
        a.call(&guide, json!({"name":"review"})).await.unwrap(),
        Workflow::Review.guide()
    );
    assert!(a.call(&guide, json!({"name":"unknown"})).await.is_err());
}

#[tokio::test]
async fn symbol_search_pages_every_match_in_order_and_keeps_paging_local() {
    let a = Attempt::new().await;
    let tool = BeamTool(spec_for(SYMBOLS));
    let schema = tool.spec().input_schema;
    assert_eq!(schema["properties"]["offset"]["minimum"], 0);
    assert_eq!(schema["properties"]["locations"]["type"], "boolean");
    let rows: Vec<_> = (0..500)
        .map(|i| {
            json!({"name":format!("Mathlib.λ_{i}.«with \\ and \"»"),
                         "location":{"uri":"file:///work/λ.lean","range":{"start":{"line":i}}}})
        })
        .collect();
    let query = json!({"query":"λ"});
    a.replies(json!([reply(
        SYMBOLS,
        query.clone(),
        json!({"value":rows})
    )]));
    for locations in [false, true] {
        let mut args = query.clone();
        if locations {
            args["locations"] = json!(true);
        }
        let mut seen = 0;
        loop {
            let out = a.call(&tool, args.clone()).await.unwrap();
            assert!(out.len() < 8192 + 128);
            let page: Value = serde_json::from_str(&out).unwrap();
            assert_eq!(page["offset"], seen);
            assert_eq!(page["total"], rows.len());
            let entries = page["matches"].as_array().unwrap();
            assert!(!entries.is_empty());
            for entry in entries {
                let row = &rows[seen];
                assert_eq!(entry, if locations { row } else { &row["name"] });
                seen += 1;
            }
            if page.get("next_offset").is_none() {
                break;
            }
            assert_eq!(page["next_offset"], seen);
            args["offset"] = json!(seen);
        }
        assert_eq!(seen, rows.len());
    }
    for call in a.log("mcp.jsonl") {
        assert_eq!(
            call["arguments"],
            json!({"query":"λ","workspace":{"root":a.ctx.root}})
        );
    }
    for offset in [json!(-1), json!("bad"), json!(rows.len() + 1)] {
        assert!(
            a.call(&tool, json!({"query":"λ","offset":offset}))
                .await
                .is_err()
        );
    }
}

#[test]
fn symbol_pages_handle_empty_results_and_single_large_names() {
    let search = SymbolSearch {
        query: String::new(),
        offset: 0,
        locations: false,
    };
    let empty = search.page(r#"{"value":[]}"#).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&empty).unwrap(),
        json!({"matches":[], "total":0, "offset":0})
    );
    let name = "🧮".repeat(5000);
    let result = json!({"value":[{"name":name},{"name":"x"}]});
    let page = search.page(&result.to_string()).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&page).unwrap(),
        json!({"matches":[name],"total":2,"offset":0,"next_offset":1})
    );
    for invalid in [
        json!({}),
        json!({"value":[{}]}),
        json!({"value":[{"name":"\n".repeat(MAX_OUTPUT)}]}),
    ] {
        assert!(search.page(&invalid.to_string()).is_err());
    }
}

#[tokio::test]
async fn file_context_uses_beams_zero_based_lines() -> Result<()> {
    let a = Attempt::new().await;
    let text = (0..40).map(|i| format!("lemma λ{i}\n")).collect::<String>();
    fs::write(a.ctx.root.join("Main.lean"), text)?;
    let at = |line| json!({"path":"Main.lean","line":line});
    for (n, start, end) in [(0, 0, 15), (18, 3, 33), (39, 24, 39)] {
        let view = a.call(&ReadFile, at(n)).await?;
        let page = view.strip_prefix("File \"Main.lean\"\n").unwrap();
        assert_eq!(page.lines().count(), end - start + 1);
        assert!(page.starts_with(&format!("{start:4}| lemma λ{start}\n")));
        assert!(page.ends_with(&format!("{end:4}| lemma λ{end}")));
    }
    for invalid in [
        at(-1),
        at(40),
        json!({"path":"Main.lean","line":0,"start_byte":0}),
    ] {
        assert!(a.call(&ReadFile, invalid).await.is_err());
    }
    Ok(())
}

#[tokio::test]
async fn file_reads_preserve_utf8_across_pages_and_writes_report_bytes() {
    let a = Attempt::new().await;
    let text = format!("{}λ🧮\r\nlast line", "a".repeat(MAX_OUTPUT - 129));
    let write = a
        .call(&WriteFile, json!({"path":"Main.lean","content":text}))
        .await
        .unwrap();
    assert_eq!(write, format!("wrote {} bytes to Main.lean", text.len()));
    let path = json!({"path":"Main.lean"});
    let page = |offset| json!({"path":"Main.lean","start_byte":offset});
    let first = a.call(&ReadFile, page(0)).await.unwrap();
    let (marker, head) = first.split_once('\n').unwrap();
    assert_eq!(marker, format!("[next start_byte={}]", head.len()));
    let next = a.call(&ReadFile, page(head.len())).await.unwrap();
    assert_eq!(
        format!("{head}{}", next.strip_prefix("[end of file]\n").unwrap()),
        text
    );
    assert_eq!(
        a.call(&ReadFile, page(text.len())).await.unwrap(),
        "[end of file]\n"
    );
    for offset in [json!(-1), json!(head.len() + 1), json!(text.len() + 1)] {
        assert!(
            a.call(&ReadFile, json!({"path":"Main.lean","start_byte":offset}))
                .await
                .is_err()
        );
    }
    a.call(
        &WriteFile,
        json!({"path":"Main.lean","content":"first\r\nsecond\n"}),
    )
    .await
    .unwrap();
    assert_eq!(
        a.call(&ReadFile, path).await.unwrap(),
        "File \"Main.lean\"\n   0| first\n   1| second"
    );
    for bad in [
        json!({"path":"Missing.lean","content":"x"}),
        json!({"path":"Main.lean"}),
        json!({"path":"Main.lean","content":"x".repeat(MAX_READ as usize+1)}),
    ] {
        assert!(a.call(&WriteFile, bad).await.is_err());
    }
    fs::write(a.ctx.root.join("Main.lean"), [0xff]).unwrap();
    assert!(
        a.call(&ReadFile, json!({"path":"Main.lean"}))
            .await
            .is_err()
    );
}

fn update(file: &str, from: &str, to: &str) -> String {
    format!("*** Update File: {file}\n@@\n-{from}\n+{to}")
}
fn patch(sections: &[String]) -> Value {
    json!({"patch":format!("*** Begin Patch\n{}\n*** End Patch",sections.join("\n"))})
}
fn original_sources(root: &Path) {
    fs::write(root.join("Main.lean"), "original main\n").unwrap();
    fs::write(root.join("Helper.lean"), "original helper\n").unwrap();
}

#[tokio::test]
async fn a_patch_in_input_has_the_same_file_boundaries_and_cannot_override_patch() -> Result<()> {
    let a = Attempt::new().await;
    original_sources(&a.ctx.root);
    let edit = patch(&[update("Main.lean", "original main", "first")]);
    let other = patch(&[update("Helper.lean", "original helper", "second")]);
    let outside = patch(&[update("Other.lean", "x", "y")]);
    for bad in [
        json!({"input":edit["patch"],"patch":other["patch"]}),
        json!({"input":outside["patch"]}),
        json!({"input":123}),
    ] {
        assert!(a.call(&ApplyPatch, bad).await.is_err());
    }
    a.call(&ApplyPatch, json!({"input":edit["patch"]})).await?;
    a.call(&ApplyPatch, json!({"input":"","patch":other["patch"]}))
        .await?;
    assert_eq!(fs::read_to_string(a.ctx.root.join("Main.lean"))?, "first\n");
    assert_eq!(
        fs::read_to_string(a.ctx.root.join("Helper.lean"))?,
        "second\n"
    );
    Ok(())
}

#[tokio::test]
async fn patches_match_all_sections_before_writing_and_apply_repeated_sections_in_order() {
    let a = Attempt::new().await;
    original_sources(&a.ctx.root);
    let edit = update("Main.lean", "original main", "intermediate");
    for second in [
        update("Helper.lean", "outdated helper", "updated"),
        update("Unassigned.lean", "x", "y"),
    ] {
        assert!(
            a.call(&ApplyPatch, patch(&[edit.clone(), second]))
                .await
                .is_err()
        );
        assert_eq!(
            fs::read_to_string(a.ctx.root.join("Main.lean")).unwrap(),
            "original main\n"
        );
    }
    let reply = a
        .call(
            &ApplyPatch,
            patch(&[
                edit,
                update("Main.lean", "intermediate", "final"),
                update("Helper.lean", "original helper", "other"),
            ]),
        )
        .await
        .unwrap();
    assert_eq!(reply, "Updated Helper.lean, Main.lean");
    assert_eq!(
        fs::read_to_string(a.ctx.root.join("Main.lean")).unwrap(),
        "final\n"
    );
    assert_eq!(
        fs::read_to_string(a.ctx.root.join("Helper.lean")).unwrap(),
        "other\n"
    );
    assert!(
        a.call(
            &ApplyPatch,
            json!({"patch":"x".repeat(MAX_READ as usize+1)})
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn only_committed_single_file_lead_edits_leave_a_retry_draft() -> Result<()> {
    let mut a = Attempt::new().await;
    original_sources(&a.ctx.root);
    let saved = a.ctx.artifacts.join("progress.lean");
    let write = |text: &str| json!({"path":"Main.lean","content":text});
    a.call(&WriteFile, write("multiple")).await?;
    a.ctx.proof_files.truncate(1);
    a.ctx.role = Role::Subagent;
    a.call(&WriteFile, write("child")).await?;
    assert!(!saved.exists());
    a.ctx.role = Role::Lead;
    a.call(&WriteFile, write("first\n")).await?;
    assert_eq!(fs::read_to_string(&saved)?, "first\n");
    let next = patch(&[update("Main.lean", "first", "second")]);
    a.call(&ApplyPatch, next.clone()).await?;
    assert!(a.call(&ApplyPatch, next).await.is_err());
    assert_eq!(fs::read_to_string(&saved)?, "second\n");
    Ok(())
}

#[tokio::test]
async fn a_failed_retry_draft_is_recorded_without_losing_the_edit() -> Result<()> {
    let mut a = Attempt::new().await;
    original_sources(&a.ctx.root);
    a.ctx.proof_files.truncate(1);
    fs::create_dir_all(a.ctx.artifacts.join("progress.lean"))?;
    let edit = json!({"path":"Main.lean","content":"kept\n"});
    a.call(&WriteFile, edit).await?;
    assert_eq!(fs::read_to_string(a.ctx.root.join("Main.lean"))?, "kept\n");
    let errors = a.log("trace.jsonl");
    let errors: Vec<_> = errors
        .iter()
        .filter(|e| e["event"] == "checkpoint_error")
        .collect();
    assert_eq!(errors.len(), 1);
    assert!(
        errors[0]["error"]
            .as_str()
            .unwrap()
            .contains("progress.lean")
    );
    Ok(())
}

#[test]
fn a_document_edit_names_one_article_and_stays_within_the_size_limit() -> Result<()> {
    let edit = |sections: &[String]| {
        let edit = patch(sections);
        ApplyPatch::document("article.tex", &article(), edit["patch"].as_str().unwrap())
    };
    let end = |to: &str| update("article.tex", "end", to);
    assert_eq!(edit(&[end("END")])?.len(), MAX_READ as usize);
    for (sections, expected) in [
        (vec![end("longer")], "article.tex exceeds size limit"),
        (
            vec![end("END"), end("END")],
            "use one Update File section for article.tex",
        ),
        (
            vec![update("Main.lean", "end", "END")],
            "edit only article.tex",
        ),
    ] {
        assert_eq!(edit(&sections).unwrap_err().to_string(), expected);
    }
    Ok(())
}
/// Exactly at the size limit.
fn article() -> String {
    format!("{}\nend\n", "x".repeat(MAX_READ as usize - 5))
}

#[tokio::test]
async fn a_patch_restores_every_reachable_file_after_a_lost_write_acknowledgement() {
    for restore_fails in [false, true] {
        let a = Attempt::new().await;
        original_sources(&a.ctx.root);
        let state = a.dir.path().join("pods/lead/tapis");
        fs::write(state.join("lose-ack"), "Main.lean").unwrap();
        if restore_fails {
            fs::write(state.join("reject-restore"), "Main.lean").unwrap();
        }
        let e = a
            .call(
                &ApplyPatch,
                patch(&[
                    update("Main.lean", "original main", "new main"),
                    update("Helper.lean", "original helper", "new helper"),
                ]),
            )
            .await
            .unwrap_err();
        assert_eq!(a.ctx.stop.is_cancelled(), restore_fails);
        assert_eq!(
            fs::read_to_string(a.ctx.root.join("Helper.lean")).unwrap(),
            "original helper\n"
        );
        let main = fs::read_to_string(a.ctx.root.join("Main.lean")).unwrap();
        if restore_fails {
            assert!(e.to_string().contains("cannot restore Main.lean"), "{e}");
            assert_eq!(main, "new main\n");
        } else {
            assert!(e.to_string().contains("patch reverted"), "{e}");
            assert_eq!(main, "original main\n");
        }
    }
}

#[tokio::test]
async fn invalid_lean_batches_fail_before_contacting_beam() {
    let a = Attempt::new().await;
    for args in [
        json!({}),
        json!({"commands":["#check Nat",7]}),
        json!({"text":"#check Nat","commands":"other"}),
        json!({"text":false,"commands":["#check Bool"]}),
        json!({"commands":vec!["x";33]}),
        json!({"text":"#check Nat","path":"Other.lean"}),
    ] {
        assert!(a.call(&LeanCheck, args).await.is_err());
    }
    assert!(a.log("mcp.jsonl").is_empty());
}

#[tokio::test]
async fn lean_checks_use_the_selected_file_version_and_return_every_verdict_in_order() {
    let a = Attempt::new().await;
    fs::write(
        a.ctx.root.join("Helper.lean"),
        "import Init\ndef n := 1\n\ntheorem last : True := trivial\n",
    )
    .unwrap();
    a.replies(json!([
        reply("lean_update",json!({"path":"Helper.lean"}),json!({"version":4})),
        run_at("#check n",true,"n : Nat"),run_at("#check missing",false,"unknown identifier"),
        {"name":"lean_run_at","match":{"text":"#check raw"},"reply":{"content":[{"type":"text","text":"plain output"}]}}
    ]));
    let out=a.call(&LeanCheck,json!({"path":"Helper.lean","text":"#check n","commands":["#check missing","#check raw"]})).await.unwrap();
    let records: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        records,
        json!([{"command":"#check n","success":true,"messages":["n : Nat"]},
                              {"command":"#check missing","success":false,"messages":["unknown identifier"]},
                              {"command":"#check raw","raw":"plain output"}])
    );
    let calls = a.log("mcp.jsonl");
    assert_eq!(calls.len(), 4);
    assert_eq!(calls[0]["name"], "lean_update");
    for probe in &calls[1..] {
        let args = &probe["arguments"];
        assert_eq!(args["version"], 4);
        assert_eq!(args["line"], 3);
        assert_eq!(args["character"], 0);
        assert_eq!(args["path"], "Helper.lean");
        assert_eq!(args["workspace"]["root"], json!(a.ctx.root));
    }
    a.replies(json!([reply("lean_update", json!({}), json!({"wrong":4}))]));
    assert!(
        a.call(&LeanCheck, json!({"text":"bad version"}))
            .await
            .unwrap_err()
            .to_string()
            .contains("lean_update failed")
    );
    a.replies(json!([
        reply("lean_update", json!({}), json!({"version":5})),
        run_at("#check good", true, "okay")
    ]));
    let err = a
        .call(
            &LeanCheck,
            json!({"commands":["#check failure","#check good"]}),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("#check failure"));
    assert_eq!(a.log("mcp.jsonl").len(), 8);
}

#[tokio::test]
async fn a_probe_timeout_discards_stale_handles_but_keeps_completed_replies() -> Result<()> {
    let a = Attempt::new().await;
    for timeout in [json!(0), json!("30"), json!(1801)] {
        assert!(
            a.call(
                &LeanCheck,
                json!({"text":"#eval 0","timeout_seconds":timeout})
            )
            .await
            .is_err()
        );
    }
    let batch = || {
        vec![
            ("slow", Ok(Probe::TimedOut)),
            ("fast", Ok(Probe::Output("done".into()))),
            ("slower", Ok(Probe::TimedOut)),
        ]
    };
    a.replies(json!([reply(
        "lean_drop_workspace",
        json!({}),
        json!({"dropped":true})
    )]));
    let out = finish_probes(&a.ctx, batch()).await?;
    let results: Vec<Value> = serde_json::from_str(&out)?;
    assert_eq!(results[0]["timed_out"], true);
    assert_eq!(results[1], json!({"command":"fast","raw":"done"}));
    assert_eq!(results[2]["timed_out"], true);
    assert_eq!(a.log("mcp.jsonl").len(), 1);
    let single: Value = serde_json::from_str(&finish_probe(&a.ctx, Probe::TimedOut).await?)?;
    assert_eq!(single["timed_out"], true);
    assert_eq!(a.log("mcp.jsonl").len(), 2);
    assert!(!a.ctx.stop.is_cancelled());
    a.replies(json!([]));
    assert!(finish_probes(&a.ctx, batch()).await.is_err());
    assert!(a.ctx.stop.is_cancelled());
    Ok(())
}

#[tokio::test]
async fn whole_file_checks_take_a_longer_deadline_than_probes() {
    let a = Attempt::new().await;
    for (name, seconds) in [("lean_sync", 600), ("lean_save", 600), ("lean_run_at", 180)] {
        let tool = BeamTool(spec_for(name));
        let schema = tool.spec().input_schema;
        let text = schema["properties"]["timeout_seconds"]["description"].to_string();
        assert!(text.contains(&format!("Defaults to {seconds}.")), "{text}");
        a.replies(json!([reply(name, json!({}), json!({"ok":true}))]));
        let args = json!({"path":"Main.lean", "timeout_seconds":1200});
        a.call(&tool, args).await.unwrap();
        assert!(a.call(&tool, json!({"timeout_seconds":0})).await.is_err());
    }
    let calls = a.log("mcp.jsonl");
    assert_eq!(calls.len(), 3);
    for call in calls {
        assert_eq!(call["arguments"]["path"], "Main.lean");
        assert!(call["arguments"].get("timeout_seconds").is_none());
    }
}

#[tokio::test]
async fn large_lean_diagnostics_retain_parseable_ordered_results_in_the_model_budget() {
    let a = Attempt::new().await;
    let diagnostic = "long diagnostic 🧮\n\t\"\\".repeat(4000);
    let long_command = format!("#check Nat -- {}", "λ".repeat(MAX_OUTPUT));
    a.replies(json!([
        reply("lean_update", json!({}), json!({"version":7})),
        run_at("#check missing", false, &diagnostic),
        run_at(&long_command, true, "Nat"),
        run_at("#check Bool", true, "Bool : Type")
    ]));
    let out = a
        .call(
            &LeanCheck,
            json!({"commands":["#check missing",long_command,"#check Bool"]}),
        )
        .await
        .unwrap();
    assert!(out.len() <= MAX_OUTPUT, "reply uses {} bytes", out.len());
    let records: Vec<Value> = serde_json::from_str(&out).unwrap();
    assert_eq!(records.len(), 3);
    assert_eq!(records[0]["command"], "#check missing");
    assert_eq!(records[0]["success"], false);
    assert_eq!(records[0]["truncated"], true);
    assert!(
        records[0]["preview"]
            .as_str()
            .unwrap()
            .contains("long diagnostic 🧮")
    );
    assert_eq!(records[1]["success"], true);
    assert_eq!(records[1]["truncated"], true);
    assert!(long_command.starts_with(records[1]["command"].as_str().unwrap()));
    assert_eq!(
        records[2],
        json!({"command":"#check Bool","success":true,"messages":["Bool : Type"]})
    );
}

#[tokio::test]
async fn only_tactic_probes_are_grouped_and_external_tools_keep_the_original_arguments() {
    let a = Attempt::new().await;
    let invalid = a
        .call(&BeamTool(spec_for("lean_run_at")), json!(["rfl"]))
        .await
        .unwrap_err();
    assert!(invalid.to_string().contains("must be an object"));
    let commands = [
        "lean_run_at",
        "lean_run_at_handle",
        "lean_run_with",
        "lean_run_with_linear",
        "another",
    ];
    let mut replies: Vec<_> = commands
        .iter()
        .map(|name| reply(name, json!({}), json!({"ok":true})))
        .collect();
    let large = "🧮".repeat(MAX_OUTPUT);
    replies.push(json!({"name":"lookup","reply":{"content":[{"type":"text","text":large}]}}));
    a.replies(json!(replies));
    let pasted = " intro h\n\u{2003}exact h";
    for name in commands {
        let tool = BeamTool(spec_for(name));
        let schema = tool.spec().input_schema;
        assert_eq!(
            schema["properties"]["timeout_seconds"].is_object(),
            name != "another",
        );
        let result = a
            .call(&tool, json!({"text":pasted, "timeout_seconds":20}))
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&result).unwrap(),
            json!({"ok":true})
        );
    }
    a.call(&BeamTool(spec_for("lean_run_at")), json!({"text":"rfl"}))
        .await
        .unwrap();
    a.call(&BeamTool(spec_for("lean_run_at")), json!({}))
        .await
        .unwrap();
    let mut child = tokio::process::Command::new("python3");
    child
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agent_mcp.py"))
        .arg(a.dir.path());
    let external = ExtraTool {
        spec: spec_for("mcp_index_lookup"),
        original_name: "lookup".into(),
        server: Arc::new(Beam::connect(child, None).await.unwrap()),
    };
    let clipped = a
        .call(&external, json!({"workspace":"catalog"}))
        .await
        .unwrap();
    assert!(
        clipped.starts_with('🧮') && clipped.ends_with('🧮') && clipped.contains("bytes omitted")
    );
    let calls = a.log("mcp.jsonl");
    assert_eq!(calls[7]["arguments"], json!({"workspace":"catalog"}));
    assert_eq!(calls[7]["name"], "lookup");
    assert_eq!(calls[4]["arguments"]["text"], pasted);
    assert_eq!(calls[4]["arguments"]["timeout_seconds"], 20);
    let events = a.log("trace.jsonl");
    assert_eq!(events.len(), 4);
    for (call, event) in calls.iter().zip(&events) {
        assert!(call["arguments"].get("timeout_seconds").is_none());
        assert_eq!(event["event"], "normalized");
        assert_eq!(event["from"], pasted);
        assert_eq!(event["to"], call["arguments"]["text"]);
        assert_eq!(event["to"], "(intro h\n exact h)");
    }
}

#[tokio::test]
async fn a_draft_cannot_import_the_workspace_challenge() -> Result<()> {
    let a = Attempt::new().await;
    let draft = FinishReport(Workflow::Formalize);
    let ready = json!({"readiness":{"save_ready":true}});
    a.replies(json!([reply("lean_sync", json!({}), ready)]));
    let note = json!({"note":"draft ready"});
    let main = a.ctx.root.join("Main.lean");
    for import in [
        "import Proofs.Challenge",
        "  import  Proofs.Challenge -- reuse",
        "public import Proofs.Challenge",
        "public meta import all Proofs.Challenge",
    ] {
        fs::write(&main, format!("import Mathlib\n{import}\n"))?;
        let error = a.call(&draft, note.clone()).await.unwrap_err().to_string();
        assert!(
            error.contains("Main.lean imports Proofs.Challenge"),
            "{error}"
        );
        assert!(a.ctx.ending.lock().unwrap().is_none());
    }
    fs::write(
        &main,
        "import Proofs.Accepted.«lemma»\n-- Proofs.Challenge\n",
    )?;
    assert_eq!(a.call(&draft, note).await?, "reported");
    Ok(())
}

#[tokio::test]
async fn a_draft_names_smooth_or_analytic_instead_of_top() -> Result<()> {
    let a = Attempt::new().await;
    let draft = FinishReport(Workflow::Autoformalize);
    let ready = json!({"readiness":{"save_ready":true}});
    a.replies(json!([reply("lean_sync", json!({}), ready)]));
    let note = json!({"note":"draft ready"});
    let main = a.ctx.root.join("Main.lean");
    for (bad, name) in [
        ("(hu : ContDiffOn ℝ ⊤ u Ω)", "ContDiffOn"),
        ("(hu : ContDiff ℝ (⊤ : WithTop ℕ∞) u)", "ContDiff"),
        ("ContDiffAt ℝ\n  ⊤ f x", "ContDiffAt"),
        (
            "ContMDiff (model n) (modelWithCornersSelf ℝ ℝ) (⊤) f",
            "ContMDiff",
        ),
        ("[IsManifold 𝓘(ℝ, Model n) ⊤ M]", "IsManifold"),
        ("[IsManifold I ⊤]", "IsManifold"),
    ] {
        fs::write(&main, format!("import Mathlib\n\ntheorem t {bad}\n"))?;
        let error = a.call(&draft, note.clone()).await.unwrap_err().to_string();
        assert!(
            error.contains(&format!("Main.lean:3 gives {name} the smoothness ⊤")),
            "{error}"
        );
        assert!(a.ctx.ending.lock().unwrap().is_none());
    }
    fs::write(
        &main,
        "ContDiff ℝ ∞ f ∧ ContDiffOn ℝ ω f ⊤ ∧ ContDiff ℝ (⊤ : ℕ∞) f ∧ ContDiff ℝ ((⊤ : ℕ∞) : \
         WithTop ℕ∞) f\nMyContDiff ℝ ⊤ ∧ (ContDiff ℝ) ⊤ ∧ ContDiffOn ℝ 2 f s ∧ g < ⊤\n",
    )?;
    a.call(&draft, note).await.map(drop)
}

#[tokio::test]
async fn drafts_require_all_declared_files_to_be_ready_and_reviews_can_report_findings() {
    let a = Attempt::new().await;
    let draft = FinishReport(Workflow::Formalize);
    for (bad, expected) in [
        (
            json!({"readiness":{"save_ready":false}}),
            "repair the draft in Helper.lean",
        ),
        (json!({}), "repair the draft in Helper.lean"),
    ] {
        a.replies(json!([
            reply(
                "lean_sync",
                json!({"path":"Main.lean"}),
                json!({"readiness":{"save_ready":true}})
            ),
            reply("lean_sync", json!({"path":"Helper.lean"}), bad)
        ]));
        let error = a
            .call(&draft, json!({"note":"draft ready"}))
            .await
            .unwrap_err();
        assert!(format!("{error:#}").contains(expected), "{error:#}");
        assert!(a.ctx.ending.lock().unwrap().is_none());
    }
    for invalid in [json!({}), json!({"note":"  "})] {
        assert!(a.call(&draft, invalid).await.is_err());
    }
    a.replies(json!([reply(
        "lean_sync",
        json!({}),
        json!({"readiness":{"save_ready":true}})
    )]));
    assert_eq!(
        a.call(&draft, json!({"note":"two drafts"})).await.unwrap(),
        "reported"
    );
    assert_eq!(
        a.ctx
            .ending
            .lock()
            .unwrap()
            .take()
            .unwrap()
            .note()
            .as_deref(),
        Some("two drafts")
    );
    a.replies(json!([]));
    assert_eq!(
        a.call(
            &FinishReport(Workflow::Review),
            json!({"note":"obligation reviewed"})
        )
        .await
        .unwrap(),
        "reported"
    );
    assert!(matches!(
        a.ctx.ending.lock().unwrap().take(),
        Some(Ending::Report(_))
    ));
    assert_eq!(
        a.call(&Finish, json!({"note":"partial lemma"}))
            .await
            .unwrap(),
        "finished"
    );
    assert_eq!(
        a.ctx
            .ending
            .lock()
            .unwrap()
            .take()
            .unwrap()
            .note()
            .as_deref(),
        Some("partial lemma")
    );
    for note in [Value::Null, json!("ready")] {
        assert_eq!(
            a.call(&Submit, json!({"note":note})).await.unwrap(),
            "submitted"
        );
        assert_eq!(
            a.ctx
                .ending
                .lock()
                .unwrap()
                .take()
                .unwrap()
                .note()
                .as_deref(),
            note.as_str()
        );
    }
    let events = a.log("trace.jsonl");
    let names: Vec<_> = events
        .iter()
        .map(|e| e["event"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "finish_report",
            "finish_report",
            "finish",
            "submit",
            "submit"
        ]
    );
}

#[tokio::test]
async fn a_command_exit_is_returned_to_the_model_and_a_missing_backend_stops_the_attempt() {
    let a = Attempt::new().await;
    let shell = Shell {
        timeout: Duration::from_secs(3),
    };
    for timeout in [json!(-1), json!(0), json!(1801), json!("5")] {
        let error = a
            .call(
                &shell,
                json!({"command":"lake build","timeout_seconds":timeout}),
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("timeout_seconds"));
        assert!(!a.ctx.stop.is_cancelled());
    }
    let output = a
        .call(&shell, json!({"command":"lake build","timeout_seconds":30}))
        .await
        .unwrap();
    assert!(
        output.contains("fixture command output")
            && output.contains("fixture command diagnostic")
            && output.contains("exit status: 9")
    );
    assert!(!a.ctx.stop.is_cancelled());
    fs::remove_file(a.dir.path().join("backend.sh")).unwrap();
    assert!(
        a.call(&shell, json!({"command":"lake build"}))
            .await
            .is_err()
    );
    assert!(a.ctx.stop.is_cancelled());
}

#[test]
fn a_full_batch_fits_even_when_commands_and_raw_output_expand_under_json_escaping() {
    let command = "\n\t\\\"🧮".repeat(400);
    let raw = "\u{001f}".repeat(MAX_OUTPUT);
    let full = probe_results(
        (0..32)
            .map(|_| json!({"command":command,"raw":raw}))
            .collect(),
    );
    assert!(full.len() <= MAX_OUTPUT);
    let rows: Vec<Value> = serde_json::from_str(&full).unwrap();
    assert_eq!(rows.len(), 32);
    for row in rows {
        let prefix = row["command"].as_str().unwrap();
        assert!(!prefix.is_empty() && command.starts_with(prefix));
        let preview = row["preview"].as_str().unwrap();
        assert!(!preview.is_empty() && raw.starts_with(preview));
        assert_eq!(row["truncated"], true);
        assert!(row.get("success").is_none());
    }
}

#[tokio::test]
async fn an_unreadable_or_oversized_patch_result_keeps_the_proof_unchanged() {
    let a = Attempt::new().await;
    let file = a.ctx.root.join("Main.lean");
    let args = patch(&[update("Main.lean", "before", "a longer first line")]);
    fs::remove_file(&file).unwrap();
    assert!(a.call(&ApplyPatch, args.clone()).await.is_err());
    assert!(!file.exists());
    fs::write(&file, [0xff]).unwrap();
    assert!(a.call(&ApplyPatch, args.clone()).await.is_err());
    assert_eq!(fs::read(&file).unwrap(), [0xff]);
    let text = format!("before\n{}\n", "a".repeat(MAX_READ as usize - 8));
    fs::write(&file, &text).unwrap();
    let error = a.call(&ApplyPatch, args).await.unwrap_err();
    assert!(error.to_string().contains("exceeds size limit"), "{error}");
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
}
