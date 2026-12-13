//! Exercise live Lean with an offline, scripted model. Run after scripts/build.sh --detector.
use anyhow::{Context, Result, ensure};
use harness::{campaign::plan::digest, responses};
use serde_json::{Value, json};
use std::{env, fs, path::Path, process::Output};
use tokio::process::Command;

#[allow(dead_code)]
#[path = "unit/model_fixture.rs"]
mod model_fixture;
use model_fixture::{Model, Reply, call};

const SOURCE: &str = r"Show that $1+1=2$ in the natural numbers.";
const TARGET: &str = "theorem answer : (1 : Nat) + 1 = 2 := by sorry\n";
const SOLUTION: &str = "theorem answer : (1 : Nat) + 1 = 2 := by rfl\n";

fn setup(root: &Path) -> Result<()> {
    fs::write(root.join("p.tex"), SOURCE)?;
    fs::write(root.join("target.lean"), TARGET)?;
    let git = |args: &[&str]| -> Result<String> {
        let out = std::process::Command::new("git")
            .current_dir(root)
            .args([
                "-c",
                "user.name=Eureka",
                "-c",
                "user.email=test@localhost",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()?;
        ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8(out.stdout)?.trim().into())
    };
    git(&["init", "-q", "--template="])?;
    git(&["add", "p.tex"])?;
    git(&["commit", "-qm", "test input"])?;
    let plan = json!({
        "revision":git(&["rev-parse","HEAD"])?,
        "tasks":[{"id":"question","goal":"Prove the assertion","sources":[{"path":"p.tex"}],
                  "contract":{"file":"target.lean","theorems":["answer"]}}]
    });
    fs::write(root.join("plan.json"), serde_json::to_vec(&plan)?)?;
    Ok(())
}

fn reading(request: &Value) -> Vec<Value> {
    let input = request["input"].to_string();
    let text = if input.contains("numbered_question") {
        assert!(input.contains(SOURCE) && !input.contains("answer"));
        "The problem asks to show 1+1=2 for natural numbers."
    } else {
        assert!(input.contains("answer") && !input.contains(SOURCE));
        "The declaration asserts 1+1=2 in Nat."
    };
    vec![call("finish_report", "note", json!({"note":text}))]
}

fn reviews(verdict: &str) -> Vec<Reply> {
    vec![
        Reply::ForRequest(reading),
        Reply::ForRequest(reading),
        Reply::Items(vec![call(
            "finish_report",
            "review",
            json!({
                "findings":[{"lines":[1,1],"declaration":"answer","verdict":verdict,
                             "evidence":"The sum is over natural numbers."}]
            }),
        )]),
    ]
}

async fn run(repo: &Path, dir: &Path, url: &str) -> Result<Output> {
    run_with(repo, dir, url, &[]).await
}

async fn run_with(repo: &Path, dir: &Path, url: &str, opts: &[&str]) -> Result<Output> {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_harness"))
        .current_dir(repo_root)
        .args(["swarm", "latex", "--repo"])
        .arg(repo)
        .arg("--plan")
        .arg(repo.join("plan.json"))
        .args(["--task", "question", "--run"])
        .arg(dir)
        .args(opts)
        .args(["--no-bearer-auth", "--logprobs=false", "--base-url", url])
        .args(["--attempts", "1", "--max-turns", "3", "--packages"])
        .arg(env::var_os("HARNESS_PACKAGES").context("set HARNESS_PACKAGES")?)
        .arg("--image")
        .arg(env::var("HARNESS_IMAGE").unwrap_or_else(|_| "eureka-lean:dev".into()))
        .env_remove("DEEPSEEK_API_KEY")
        .env_remove("OPENAI_API_KEY")
        .output()
        .await?;
    eprint!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(out)
}

fn result(run: &Path) -> Result<Value> {
    let mut data: Value = serde_json::from_slice(&fs::read(run.join("results.json"))?)?;
    Ok(data["question"].take())
}

#[tokio::test]
#[ignore = "requires development Docker image, detector and HARNESS_PACKAGES"]
async fn review_precedes_proof_and_the_release_survives_only_an_unchanged_replay() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    setup(repo)?;
    let blocked = repo.join("blocked");
    // One reader exceeds its context window. Its peer can still finish and
    // checkpoint, but the reviewer and prover must not start.
    let interrupted =
        Model::new(vec![Reply::ContextLimit, Reply::ForRequest(reading)], false).await;
    let out = run(repo, &blocked, &interrupted.client.config.base_url).await?;
    assert!(!out.status.success());
    let first = interrupted.finish().await;
    assert_eq!(first.len(), 2);
    assert_eq!(result(&blocked)?["status"], "error");
    assert!(!blocked.join("review/decision.json").exists());
    assert!(!blocked.join("proof").exists());
    let mut remaining = reviews("inconclusive");
    remaining.remove(0);
    let model = Model::new(remaining, false).await;
    assert!(
        !run(repo, &blocked, &model.client.config.base_url)
            .await?
            .status
            .success()
    );
    let requests = model.finish().await;
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["input"], first[0]["input"]);
    assert_ne!(first[0]["input"], first[1]["input"]);
    for r in first.iter().chain(&requests) {
        assert_eq!(r["tools"].as_array().unwrap().len(), 1);
        assert_eq!(r["tools"][0]["name"], "finish_report");
    }
    let mut readers = 0;
    for entry in fs::read_dir(blocked.join("review"))? {
        let path = entry?.path();
        if path.join("trace.jsonl").exists() {
            readers += 1;
            assert!(path.join("routing.json").is_file());
            assert!(path.join("result.json").is_file());
            assert!(!path.join("store").exists());
            assert!(!path.join("template").exists());
        }
    }
    assert_eq!(readers, 4);
    let both = &requests[1];
    assert!(
        both["input"]
            .to_string()
            .contains("The declaration asserts")
    );
    assert!(both["input"].to_string().contains("The problem asks"));
    assert!(!blocked.join("proof").exists());
    assert_eq!(result(&blocked)?["verdict"], "inconclusive");
    let prior = blocked.join("review/decision.json");
    let mut review: Value = serde_json::from_slice(&fs::read(&prior)?)?;
    assert!(
        review["source_reading"]["statement"]
            .as_str()
            .unwrap()
            .contains("problem asks")
    );

    // A reviewed plan can be inspected without the model or its scratch directories.
    let offline = repo.join("checked");
    let opts = ["--decision", prior.to_str().unwrap(), "--review-only"];
    let url = "http://127.0.0.1:1";
    assert!(run_with(repo, &offline, url, &opts).await?.status.success());
    assert_eq!(result(&offline)?["verdict"], "inconclusive");
    assert!(!offline.join("proof").exists());
    review["card"]["statement_sha256"] = json!("wrong");
    fs::write(&prior, serde_json::to_vec(&review)?)?;
    let stale = repo.join("stale");
    assert!(!run_with(repo, &stale, url, &opts).await?.status.success());
    assert!(
        result(&stale)?["detail"]
            .as_str()
            .unwrap()
            .contains("stale statement")
    );

    let mut replies = reviews("faithful");
    replies.push(Reply::Items(vec![
        call(
            "write_file",
            "proof",
            json!({"path":"Proofs/Solution.lean","content":SOLUTION}),
        ),
        call("submit", "submit", json!({})),
    ]));
    let model = Model::new(replies, false).await;
    let url = model.client.config.base_url.clone();
    let work = repo.join("work");
    assert!(
        run_with(repo, &work, &url, &["--jobs", "1"])
            .await?
            .status
            .success()
    );
    let requests = model.finish().await;
    assert_eq!(requests.len(), 4);
    assert!(requests[0]["input"].to_string().contains("answer"));
    assert!(requests[1]["input"].to_string().contains(SOURCE));
    let release = result(&work)?;
    assert_eq!(release["status"], "verified");
    assert_eq!(release["sha256"], digest(SOLUTION.as_bytes()));
    let audit: Value = serde_json::from_slice(&fs::read(release["audit"].as_str().unwrap())?)?;
    let exported = Path::new(release["project"].as_str().unwrap());
    assert_eq!(
        fs::read_to_string(exported.join("Proofs/Accepted/question.lean"))?,
        SOLUTION
    );
    for (name, sha) in audit["sources"].as_object().unwrap() {
        assert_eq!(
            digest(&fs::read(exported.join(name))?),
            sha.as_str().unwrap()
        );
    }
    assert!(exported.join("lean-toolchain").is_file());
    assert!(exported.join("lake-manifest.json").is_file());
    assert!(exported.join("lakefile.toml").is_file());
    assert!(!exported.join(".lake").exists());
    assert_eq!(audit["open_evidence"], json!([]));
    assert_eq!(audit["claim_reviews"]["question"]["answer"], "faithful");

    // The model server is gone. A fresh audit must still work.
    assert!(run(repo, &work, &url).await?.status.success());
    assert_ne!(release["audit"], result(&work)?["audit"]);
    fs::write(release["candidate"].as_str().unwrap(), TARGET)?;
    assert!(!run(repo, &work, &url).await?.status.success());
    assert_eq!(result(&work)?["status"], "error");
    fs::write(
        work.join("locked/question.lean"),
        "theorem answer : True := by sorry\n",
    )?;
    let out = run(repo, &work, &url).await?;
    assert!(!out.status.success());
    assert!(String::from_utf8(out.stderr)?.contains("changed, start a new run"));
    assert!(result(&work)?.is_null());
    assert!(exported.join("Proofs/Accepted/question.lean").is_file());
    Ok(())
}
