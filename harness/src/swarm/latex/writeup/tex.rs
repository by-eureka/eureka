//! Compile untrusted mathematical exposition offline. Only the supplied
//! document, the system runtime and a read-only TeX bundle enter the jail.
use super::Correction;
use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{process::Command, time::timeout};

pub(super) const BLANK: &str = include_str!("../../../../../examples/firstproof/blank.tex");
pub(in crate::swarm::latex) const MAX_PAGES: u32 = 20;

pub struct Document {
    pub tex: String,
    pub pdf: Vec<u8>,
    pub pages: u32,
}

impl Document {
    pub(super) fn check_length(&self) -> Result<()> {
        ensure!(
            (1..=MAX_PAGES).contains(&self.pages),
            Correction(format!(
                "Expected 1 to {MAX_PAGES} pages, got {}. Shorten the exposition without dropping a proof step or attribution.",
                self.pages
            ))
        );
        Ok(())
    }
}

fn compile_error(output: &str, log: &Path) -> anyhow::Error {
    if output.contains("font not found")
        || output.contains("Could not locate a virtual/physical font")
    {
        anyhow::anyhow!(
            "missing offline font, check the Tectonic cache and {}",
            log.display()
        )
    } else if let Some(line) = output.lines().find(|s| s.starts_with("error: main.tex:")) {
        Correction(line.chars().take(300).collect()).into()
    } else {
        anyhow::anyhow!("offline compilation failed, see {}", log.display())
    }
}

pub(super) fn article(body: &str) -> Result<String> {
    let body = body.trim();
    ensure!(
        !body.is_empty() && !body.contains('\0') && !body.starts_with("```"),
        "send the LaTeX body alone"
    );
    // Catch ordinary formatting mistakes. Isolation comes from the compiler
    // sandbox. TeX is programmable, so a text filter cannot make it trusted.
    for tag in [
        r"\documentclass",
        r"\begin{document}",
        r"\end{document}",
        r"\usepackage",
        r"\author",
        r"\thanks",
        r"\address",
        r"\email",
        r"\affil",
        r"\institute",
    ] {
        ensure!(!body.contains(tag), "omit {tag} from the anonymous body");
    }
    Ok(BLANK.replacen("No solution claimed.", body, 1))
}

fn tectonic() -> Result<PathBuf> {
    let path = env::var_os("PATH").context("missing PATH")?;
    let binary = env::split_paths(&path)
        .map(|dir| dir.join("tectonic"))
        .find(|path| path.is_file())
        .context("install Tectonic for --writeups")?;
    Ok(binary.canonicalize()?)
}

fn bundle() -> Result<PathBuf> {
    let cache = env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|dir| PathBuf::from(dir).join(".cache")))
        .context("missing HOME and XDG_CACHE_HOME")?;
    cache
        .join("tectonic")
        .canonicalize()
        .context("warm the offline Tectonic cache first")
}

fn page_count(metadata: &str) -> Result<u32> {
    let mut pages = metadata.lines().filter_map(|s| s.strip_prefix("Pages:"));
    let count = pages.next().context("no PDF page count")?.trim().parse()?;
    ensure!(pages.next().is_none(), "ambiguous PDF page count");
    ensure!(count > 0, Correction("empty PDF".into()));
    ensure!(
        !metadata.lines().any(|s| s.starts_with("Author:")),
        Correction("PDF includes author metadata".into())
    );
    for key in ["JavaScript:", "Encrypted:"] {
        ensure!(
            !metadata
                .lines()
                .any(|line| line.strip_prefix(key).is_some_and(|v| v.trim() != "no")),
            "unexpected active content or encryption"
        );
    }
    Ok(count)
}

// The script is constant. Neither the host paths nor the model's text
// become shell input. Limit the size of both output files and the scratch FS.
const BUILD: &str = r#"
/usr/bin/cat > main.tex
"$TECTONIC" --untrusted --only-cached --keep-logs -o . main.tex >&2
/usr/bin/cat main.log >&2
printf '\n=== PDF ===\n' >&2
/usr/bin/pdfinfo main.pdf >&2
exec /usr/bin/cat main.pdf
"#;

pub(super) async fn compile(tex: String, dir: &Path) -> Result<Document> {
    let input = dir.join("main.tex");
    let pdf = dir.join("main.pdf");
    let log = dir.join("compiler.log");
    fs::write(&input, &tex)?;
    // Everything keeps its own path, because a sandbox without mounts cannot move it.
    let (bundle, tectonic) = (bundle()?, tectonic()?);
    let mut command = Command::new("prlimit");
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .args([
            "--cpu=20",
            "--as=1610612736",
            "--fsize=33554432",
            "--",
            "bwrap",
        ])
        .args([
            "--new-session",
            "--unshare-all",
            "--die-with-parent",
            "--clearenv",
        ])
        .args([
            "--setenv",
            "HOME",
            "/tmp/home",
            "--setenv",
            "XDG_CACHE_HOME",
        ])
        .arg(bundle.parent().context("missing cache directory")?)
        .args(["--setenv", "TECTONIC"])
        .arg(&tectonic)
        .args(["--setenv", "PATH", "/usr/bin"])
        .args(["--setenv", "LC_ALL", "C"])
        .args(["--setenv", "SOURCE_DATE_EPOCH", "946684800"])
        .args(["--symlink", "usr/lib", "/lib"]);
    for path in [
        "/usr/bin",
        "/usr/lib",
        "/usr/lib64",
        "/lib64",
        "/usr/share/fontconfig",
        "/usr/share/fonts",
        "/etc/fonts",
        // The HTTP client initialises a trust store even when fully offline.
        "/etc/ssl/certs/ca-certificates.crt",
    ] {
        command.args(["--ro-bind-try", path, path]);
    }
    command
        .args(["--dev", "/dev"])
        .args(["--size", "100663296", "--tmpfs", "/tmp", "--ro-bind"])
        .args([&bundle, &bundle])
        .arg("--ro-bind")
        .args([&tectonic, &tectonic])
        .args(["--chdir", "/tmp", "--", "/usr/bin/sh", "-ec", BUILD])
        .stdin(fs::File::open(&input)?)
        .stdout(fs::File::create(&pdf)?)
        .stderr(fs::File::create(&log)?)
        .kill_on_drop(true);
    let status = timeout(Duration::from_secs(35), command.status())
        .await
        .context("TeX timeout")??;
    let output = fs::read_to_string(&log)?;
    if !status.success() {
        return Err(compile_error(&output, &log));
    }
    let (diagnostics, metadata) = output
        .rsplit_once("\n=== PDF ===\n")
        .context("missing PDF report")?;
    let warnings = diagnostics.to_lowercase();
    for error in [
        "missing character:",
        "undefined references",
        "undefined citations",
        "multiply-defined labels",
        "errors were issued",
    ] {
        ensure!(
            !warnings.contains(error),
            Correction(format!("TeX reported {error}"))
        );
    }
    let pages = page_count(metadata)?;
    let pdf = fs::read(pdf)?;
    ensure!(pdf.starts_with(b"%PDF-"), "missing PDF");
    Ok(Document { tex, pdf, pages })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_font_does_not_spend_another_author_attempt() {
        let log = Path::new("/private/compiler.log");
        for output in [
            "error: main.tex:213: Font TU/lmr/m/it/8 not loadable: Metric (TFM) file or installed font not found",
            "warning: Could not locate a virtual/physical font for TFM \"cmss8\".",
            "bwrap: missing user namespace",
        ] {
            let error = compile_error(output, log);
            assert!(!error.is::<Correction>());
            assert!(error.to_string().contains("/private/compiler.log"));
        }
        let error = compile_error("error: main.tex:1: Missing $\nprivate details", log);
        assert!(error.is::<Correction>());
        assert_eq!(error.to_string(), "error: main.tex:1: Missing $");
    }

    #[test]
    fn anonymous_body_and_page_count() -> Result<()> {
        assert_eq!(article("No solution claimed.")?, BLANK);
        for bad in [" ", r"\author{Doe}", r"\begin{document}", r"\email{}"] {
            assert!(article(bad).is_err());
        }
        assert_eq!(page_count("Pages:      20\nFile size: 120")?, 20);
        assert_eq!(page_count("Pages: 21")?, 21);
        for metadata in ["", "Pages: 0", "Author: A\nPages: 2", "Pages: 2\nPages: 2"] {
            assert!(page_count(metadata).is_err());
        }
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires bubblewrap, Poppler and a warm Tectonic bundle"]
    async fn reject_invalid_tex_and_preserve_a_full_pdf_when_shortening_fails() -> Result<()> {
        use crate::swarm::latex::competition::Submission;
        for (body, message) in [
            (r"See \cite{absent}.".to_owned(), "undefined references"),
            (r"An \undefinedcommand".to_owned(), "main.tex:"),
        ] {
            let dir = tempfile::tempdir()?;
            let Err(error) = compile(article(&body)?, dir.path()).await else {
                anyhow::bail!("accepted a bad article")
            };
            assert!(error.is::<Correction>(), "{error:#}");
            assert!(error.to_string().contains(message), "{error:#}");
        }
        let dir = tempfile::tempdir()?;
        // Tectonic needs native Unicode text for punctuation and names in citations.
        let first = r"\title{Bounds on sums}\maketitle
            \section{Estimate} Apply Hölder’s inequality — with equality for constant terms.";
        let body = format!("{first}{}", r"\newpage Another page.".repeat(20));
        let paper = compile(article(&body)?, dir.path()).await?;
        assert_eq!(paper.pages, 21);
        assert!(paper.check_length().unwrap_err().is::<Correction>());
        assert!(paper.pdf.starts_with(b"%PDF-"));
        let output = tempfile::tempdir()?;
        let delivery = Submission::prepare(
            br#"{"problems":[{"id":"prob-001","latex":"Test"}]}"#,
            dir.path(),
            output.path(),
        )?;
        delivery.keep_full("p001", &paper)?;
        assert_eq!(
            fs::read(output.path().join("full/prob-001.pdf"))?,
            paper.pdf
        );
        assert_eq!(
            fs::read_to_string(output.path().join("prob-001.tex"))?,
            BLANK
        );
        let progress = fs::read_to_string(output.path().join("progress.json"))?;
        let progress: serde_json::Value = serde_json::from_str(&progress)?;
        assert_eq!(progress["problems"]["p001"]["full_pdf_pages"], 21);
        assert_eq!(progress["submitted"], 0);
        Ok(())
    }
}
