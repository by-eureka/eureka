//! Additional offline integration test requiring the TeX bundle and bubblewrap.
use anyhow::{Result, ensure};
use harness::{campaign::plan::digest, responses};
use serde_json::{Value, json};
use std::{fs, path::Path};

#[path = "fixtures/latex.rs"]
mod latex;
#[allow(dead_code)]
#[path = "unit/model_fixture.rs"]
mod model_fixture;
use model_fixture::{Model, Reply, call, message};

fn report(data: Value) -> Reply {
    Reply::Items(vec![call("finish_report", "report", data)])
}

fn read(path: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

#[tokio::test]
#[ignore = "requires Docker, detector, HARNESS_PACKAGES and a warm offline Tectonic installation"]
async fn a_rejected_article_survives_restart_separately_from_the_proof() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let work = root.join("work");
    let source = root.join("a question.tex");
    let question = "Show that zero equals zero in the natural numbers.";
    fs::write(&source, question)?;
    let run = |url: &str, edition: &str, attempts: &str| {
        let mut cmd = latex::batch(&work, url).unwrap();
        cmd.args(["--library", "core", "--input"])
            .arg(&source)
            .args(["--jobs", "1", "--attempts", attempts, "--writeups"])
            .arg(root.join(edition));
        cmd
    };
    let solution = "theorem Swarm.proposal : (0 : Nat) = 0 := by rfl\n";
    let write = |text: &str| {
        call(
            "write_file",
            "edit",
            json!({
                "path":"Proofs/Solution.lean","content":text
            }),
        )
    };
    let model = Model::new(vec![
        Reply::Items(vec![write(&solution.replace("rfl", "sorry")),
            call("finish_report", "draft", json!({"note":"Private draft."}))]),
        report(json!({"note":"The assertion is reflexivity."})),
        report(json!({"note":question})),
        report(json!({"findings":[{"lines":[1,1],"declaration":"Swarm.proposal","verdict":"faithful",
                "evidence":"Both specify equality of zero with itself in Nat."}]})),
        Reply::Items(vec![write(solution),call("submit","submit",json!({}))]),
        report(json!({"body":"The equation $0=1$ is immediate."})),
        report(json!({"verdict":"revise","reason":"The right side must be zero."})),
    ],false).await;
    let out = run(&model.client.config.base_url, "first", "1")
        .output()
        .await?;
    assert!(!out.status.success());
    let requests = model.finish().await;
    assert_eq!(
        requests.len(),
        7,
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for r in &requests[5..] {
        let packet = r["input"].to_string();
        assert!(packet.contains(question));
        assert!(!packet.contains("Private draft") && !packet.contains("Both specify"));
        assert_eq!(r["tools"].as_array().unwrap().len(), 1);
        assert_eq!(r["tools"][0]["name"], "finish_report");
    }
    assert!(requests[5]["input"].to_string().contains("by rfl"));
    assert!(!requests[6]["input"].to_string().contains("by rfl"));
    assert!(requests[6]["input"].to_string().contains("$0=1$"));
    let results = work.join("results.json");
    let first = read(&results)?;
    assert_eq!(first["a question.tex"]["status"], "verified");
    assert_eq!(first["a question.tex"]["writeup"]["status"], "abstained");
    let blank = root.join("first/tex/a question.tex");
    assert_eq!(
        fs::read_to_string(&blank)?,
        include_str!("../../examples/firstproof/blank.tex")
    );

    let body = "By reflexivity of equality, $0=0$.";
    let overstatement = format!(r"\section{{Every number is zero}} {body}");
    let objection = "The heading is false for one.";
    let model = Model::new(
        vec![
            Reply::Items(vec![message(&overstatement)]),
            report(json!({"verdict":"ready"})),
            report(json!({"verdict":"revise", "reason":objection})),
        ],
        false,
    )
    .await;
    let out = run(&model.client.config.base_url, "second", "2")
        .output()
        .await?;
    assert!(!out.status.success());
    let requests = model.finish().await;
    assert_eq!(requests.len(), 3);
    let reason = "The right side must be zero.";
    assert!(requests[0]["input"].to_string().contains(reason));
    for reader in &requests[1..] {
        let input = reader["input"].to_string();
        assert!(input.contains("Every number is zero"));
        assert!(!input.contains(reason) && !input.contains("by rfl"));
    }
    let second = read(&results)?["a question.tex"].clone();
    assert_eq!(second["sha256"], first["a question.tex"]["sha256"]);
    assert_eq!(second["writeup"]["status"], "abstained");

    // Only the new article needs fresh reviews. Both earlier rejections
    // are binding, including the one after a favourable first review.
    // A TeX error on the way costs none of the three rounds.
    let typo = format!(r"{body} \undefinedmacro");
    let model = Model::new(
        vec![
            Reply::Items(vec![message(&format!(
                "*** Begin Patch\n*** Update File: article.tex\n@@\n-{overstatement}\n+{typo}\n*** End Patch"
            ))]),
            Reply::Items(vec![message(body)]),
            report(json!({"verdict":"ready"})),
            report(json!({"verdict":"ready"})),
        ],
        false,
    )
    .await;
    let out = run(&model.client.config.base_url, "third", "3")
        .output()
        .await?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let requests = model.finish().await;
    assert_eq!(requests.len(), 4);
    for author in &requests[..2] {
        assert!(author["input"].to_string().contains(objection));
        assert!(author["input"].to_string().contains(reason));
    }
    assert!(
        requests[1]["input"]
            .to_string()
            .contains("Undefined control sequence")
    );
    for reader in &requests[2..] {
        let input = reader["input"].to_string();
        assert!(input.contains(body) && !input.contains("undefinedmacro"));
        assert!(!input.contains("Begin Patch") && !input.contains("Every number is zero"));
        assert!(!input.contains(reason) && !input.contains(objection) && !input.contains("by rfl"));
    }
    let result = read(&results)?["a question.tex"].clone();
    assert_eq!(result["writeup"]["status"], "draft");
    let writeup = &result["writeup"];
    assert_ne!(writeup["review"], writeup["claims_review"]);
    for key in ["review", "claims_review"] {
        let report = read(Path::new(writeup[key].as_str().unwrap()))?;
        assert_eq!(report["verdict"], "ready");
    }
    assert_eq!(result["sha256"], first["a question.tex"]["sha256"]);
    let tex = fs::read_to_string(root.join("third/tex/a question.tex"))?;
    let pdf = fs::read(root.join("third/pdf/a question.pdf"))?;
    assert!(tex.contains(body) && pdf.starts_with(b"%PDF"));
    let manifest = read(&root.join("third/manifest.json"))?["a question.tex"].clone();
    assert_eq!(manifest["status"], "draft");
    assert_eq!(manifest["tex_sha256"], digest(tex.as_bytes()));
    assert_eq!(manifest["pdf_sha256"], digest(&pdf));
    assert_eq!(manifest["pages"], 1);
    assert_eq!(
        manifest["audit_sha256"],
        digest(&fs::read(result["audit"].as_str().unwrap())?)
    );

    // The author and both referees are gone. Replay rechecks Lean and recompiles.
    let offline = "http://127.0.0.1:1";
    assert!(run(offline, "fourth", "3").status().await?.success());
    assert_eq!(
        fs::read_to_string(root.join("fourth/tex/a question.tex"))?,
        tex
    );
    assert!(!run(offline, "first", "3").status().await?.success());
    assert_eq!(
        fs::read_to_string(blank)?,
        include_str!("../../examples/firstproof/blank.tex")
    );
    Ok(())
}
