//! Natural-language write-ups for research problems, such as First Proof.
//!
//! A research template keeps the trusted statement in [`PROBLEM`] and an
//! editable [`WRITEUP`]. The first line of the write-up states what it claims,
//! so a driver can drop unfinished work before a referee reads it. A referee
//! report starts with its verdict.
use anyhow::{Result, bail};

pub const PROBLEM: &str = "Problem.tex";
pub const WRITEUP: &str = "Writeup.tex";
const CLAIM: &str = "% claim:";
const CLAIMS: [&str; 3] = ["proved", "partial", "none"];
const VERDICT: &str = "VERDICT:";
const VERDICTS: [&str; 3] = ["accept", "partial", "reject"];

/// Read `% claim: proved`, `partial` or `none` from the first line. Every
/// claim except `none` needs a body below it.
pub fn claim(writeup: &str) -> Result<&'static str> {
    let claim = tagged(writeup, CLAIM, &CLAIMS, WRITEUP)?;
    let body = writeup.split_once('\n').map_or("", |(_, rest)| rest);
    if claim != "none" && body.trim().is_empty() {
        bail!("{WRITEUP} claims `{claim}` but has no proof below the claim line");
    }
    Ok(claim)
}

/// Read `VERDICT: accept`, `partial` or `reject` from the first line of a referee report.
pub fn verdict(report: &str) -> Result<&'static str> {
    tagged(report, VERDICT, &VERDICTS, "the referee report")
}

fn tagged(text: &str, tag: &str, allowed: &[&'static str], what: &str) -> Result<&'static str> {
    let first = text.lines().next().unwrap_or_default().trim();
    if let Some(value) = first.strip_prefix(tag)
        && let Some(found) = allowed.iter().find(|&&a| a == value.trim())
    {
        return Ok(found);
    }
    bail!(
        "the first line of {what} must be `{tag} <{}>`, found `{first}`",
        allowed.join("|")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims_need_the_tag_on_the_first_line_and_a_body_unless_nothing_is_claimed() {
        assert_eq!(claim("% claim: proved\nProof.").unwrap(), "proved");
        assert_eq!(
            claim("% claim:partial \n\\section{Partial}").unwrap(),
            "partial"
        );
        assert_eq!(claim("% claim: none").unwrap(), "none");
        assert_eq!(claim("% claim: none\n").unwrap(), "none");
        for (text, expected) in [
            ("", "must be `% claim: <proved|partial|none>`, found ``"),
            ("Proof.\n% claim: proved", "found `Proof.`"),
            ("% claim: solved\nProof.", "found `% claim: solved`"),
            ("% claim: proved", "claims `proved` but has no proof"),
            ("% claim: partial\n \n", "claims `partial` but has no proof"),
        ] {
            let error = claim(text).unwrap_err().to_string();
            assert!(error.contains(expected), "{text:?}: {error}");
        }
    }

    #[test]
    fn verdicts_are_read_from_the_first_line_only() {
        assert_eq!(
            verdict("VERDICT: accept\nAll steps check.").unwrap(),
            "accept"
        );
        assert_eq!(verdict(" VERDICT:reject").unwrap(), "reject");
        assert_eq!(verdict("VERDICT: partial").unwrap(), "partial");
        for text in ["Looks right.\nVERDICT: accept", "VERDICT: maybe", ""] {
            let error = verdict(text).unwrap_err().to_string();
            assert!(
                error.starts_with("the first line of the referee report must be `VERDICT: <accept|partial|reject>`"),
                "{error}"
            );
        }
    }
}
