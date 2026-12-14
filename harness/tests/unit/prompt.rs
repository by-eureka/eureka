use super::*;
use clap::ValueEnum;

#[test]
fn every_workflow_uses_its_own_guide_and_completion_instructions() {
    let dir = tempfile::tempdir().unwrap();
    let config = r#"{"theorems":["example"]}"#;
    std::fs::write(
        dir.path().join("SKILL.md"),
        "local skill for this Beam version",
    )
    .unwrap();
    let guides = Guides::load(dir.path()).unwrap();
    assert!(instructions(dir.path(), "A", "C", Workflow::Review, &guides).is_err());
    std::fs::write(dir.path().join("config.json"), config).unwrap();
    for &workflow in Workflow::value_variants() {
        let text =
            instructions(dir.path(), "A.lean, B.lean", "Ref.lean", workflow, &guides).unwrap();
        let task = match workflow {
            Workflow::Review | Workflow::Learn | Workflow::Diagnose => "Preserve the source.",
            Workflow::Referee => "Referee the write-up in Writeup.tex",
            Workflow::Formalize | Workflow::Autoformalize | Workflow::Draft => {
                "Develop the proposed declarations"
            }
            Workflow::Research => "into Writeup.tex",
            _ => "Leads submit complete candidates",
        };
        for expected in [
            task,
            workflow.guide(),
            config,
            "Declared files: A.lean, B.lean. Trusted challenge: Ref.lean.",
            &guides.skill,
        ] {
            assert!(text.contains(expected), "{workflow:?}: {expected}");
        }
    }
}
