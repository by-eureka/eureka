use super::*;
use crate::agent::research::Research;
use tokio_util::sync::CancellationToken;

#[test]
fn only_pre_cutoff_paper_ids_and_titles_survive_search() -> Result<()> {
    let reply = json!({"results":[
        {"url":"https://ar5iv.labs.arxiv.org/html/2512.12345v2#2","title":"Curves - matched passage","snippet":"omitted"},
        {"url":"https://arxiv.org/abs/2512.12345","title":"Duplicate"},
        {"url":"https://arxiv.org/pdf/0704.0001v1.pdf","title":"Surfaces"},
        {"url":"https://arxiv.org/abs/2601.12345","date":"2021","title":"Late"},
        {"url":"https://arxiv.org/abs/2303.12345","title":"First-Proof"},
        {"url":"https://arxiv.org.example/abs/2303.12345","title":"Other host"},
        {"url":"https://arxiv.org/abs/2303.12345/other","title":"Other page"},
        {"url":"https://arxiv.org/search?query=a","title":"Other results"}
    ]});
    assert_eq!(
        titles(&reply, 2026)?,
        json!([
            {"id":"2512.12345","title":"Curves"},{"id":"0704.0001","title":"Surfaces"}
        ])
    );
    for bad in [
        "2513.12345",
        "2000.12345",
        "2303.12345v2",
        "1412.01234",
        "0703.1111",
        "2101.1234",
        "2002.12345#q",
        "xx12.11111",
        "๐9.12345",
    ] {
        assert!(!valid_id(bad, 2026), "{bad}");
    }
    Ok(())
}

#[tokio::test]
async fn reject_untrusted_requests_before_spending_an_allowance() {
    let session = PaperSession {
        client: Client::new(),
        before_year: 2026,
        remaining: 1.into(),
    };
    for query in [
        "",
        "  ",
        "1st PROOF",
        "first_proof",
        "site:example.org",
        "a\nb",
    ] {
        assert!(
            session
                .call("search_papers", json!({"query":query}))
                .await
                .is_err()
        );
    }
    for args in [
        json!({"id":"2601.12345"}),
        json!({"id":"2501.12345","url":"other"}),
        json!({"id":"https://arxiv.org/abs/2501.12345"}),
    ] {
        assert!(session.call("fetch_paper", args).await.is_err());
    }
    assert_eq!(session.remaining.load(Ordering::Relaxed), 1);
    session.remaining.store(0, Ordering::Relaxed);
    assert!(
        session
            .call("fetch_paper", json!({"id":"2002.07205"}))
            .await
            .is_err()
    );
    let mut tools = Vec::new();
    session.offer(&mut tools);
    assert!(tools.is_empty());
}

#[tokio::test]
#[ignore = "uses two standalone calls billed to DEEPSEEK_SEARCH_KEY_FILE"]
async fn live_background_search_and_fetch() -> Result<()> {
    let settings: PaperSearch = serde_json::from_value(json!({"before_year":2026,"max_calls":2}))?;
    let research = Research {
        papers: Some(settings.session()?),
        ..Research::default()
    };
    let stop = CancellationToken::new();
    let mut tools = Vec::new();
    research.offer(&mut tools);
    assert_eq!(tools.len(), 2);
    let hits = research
        .call(
            "search_papers",
            json!({"query":"Hahn Banach extension theorem"}),
            &stop,
        )
        .await?;
    let hits: Value = serde_json::from_str(&hits)?;
    assert!(hits["untrusted"][0]["id"].is_string());
    assert_eq!(hits["calls_left"], 1);
    let paper = research
        .call("fetch_paper", json!({"id":"2002.07205"}), &stop)
        .await?;
    let paper: Value = serde_json::from_str(&paper)?;
    assert_eq!(
        paper["untrusted"]["url"],
        "https://arxiv.org/html/2002.07205v1"
    );
    assert!(
        paper["untrusted"]["excerpt"]
            .as_str()
            .is_some_and(|s| s.contains("Lipschitz"))
    );
    assert_eq!(paper["calls_left"], 0);
    tools.clear();
    research.offer(&mut tools);
    assert!(tools.is_empty());
    Ok(())
}
