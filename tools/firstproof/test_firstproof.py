import hashlib
import json
import sqlite3
import tempfile
import unittest
import shutil
import witness
from pathlib import Path
from unittest.mock import patch

import audit
import corpus
import library
import package
import repair
import research
import report
import run


class FirstProof(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.source = self.root / "sample.tex"
        self.source.write_text("Test problem")
        self.run = self.root / "run"
        self.folder = self.run / "sample"
        self.folder.mkdir(parents=True)
        self.out = self.root / "export"

    def test_preserve_nested_list(self):
        question = "\\item Sample\n\\begin{itemize}\n\\item Inner\n\\end{itemize}\n"
        section = r"\section{The questions}\begin{enumerate}" + "\n"
        items = corpus.split_first(section + question * 10 + r"\end{enumerate}")
        self.assertEqual(len(items), 10)
        self.assertTrue(all(r"\item Inner" in item for item in items))
        with self.assertRaises(ValueError):
            corpus.split_first(section + question)

    def test_reject_changed_source_without_download(self):
        key = "sources/b1.tex"
        path = self.root / key
        path.parent.mkdir()
        path.write_text("changed")
        with self.assertRaisesRegex(ValueError, "digest"):
            corpus.fetch(self.root, key)

    def test_restrict_search(self):
        title = "Conjugate gradients"
        result = {"url": "https://ar5iv.labs.arxiv.org/html/1912.11496#1", "title": title}
        self.assertEqual(research.paper(result), "https://arxiv.org/abs/1912.11496v1 " + title)
        for url in ("https://arxiv.org/abs/2602.05192", "https://arxiv.org.example/abs/1901.12345",
                    "https://example.org/abs/1912.11496", "https://arxiv.org/pdf/2499.12345"):
            self.assertIsNone(research.paper(dict(result, url=url)))
        self.assertIsNone(research.paper(dict(result, title="First Proof solution")))

    def test_library_lookup(self):
        root = self.root / "Test"
        root.mkdir()
        (root / "Clean.lean").write_text("@[simp]\ntheorem geometric_mean : True := by trivial")
        (root / "Leaked.lean").write_text("/- 1stProof -/\ntheorem geometric_mean : True")
        db = self.root / "index.db"
        with patch.object(library.subprocess, "check_output", return_value="abcdef"):
            library.index(db, [root])
        with sqlite3.connect(db) as connection:
            self.assertEqual(library.lookup(connection, 'Mean " OR *'),
                             ["Test/Clean.lean:2 theorem geometric_mean : True"])
            self.assertEqual(library.lookup(connection, "?!"), [])

    def candidate(self, text, votes=("ACCEPT", "ACCEPT")):
        sha = hashlib.sha256(text.encode()).hexdigest()
        path = self.folder / "r0-draft-0.json"
        path.write_text(json.dumps({"text": text, "incomplete": None, "sha256": sha}))
        item = {"id": "r0-draft-0", "sha256": sha, "passed": True, "votes": votes}
        report = {"input_sha256": hashlib.sha256(self.source.read_bytes()).hexdigest(),
                  "lanes": [[item], [], []]}
        (self.folder / "report.json").write_text(json.dumps(report))

    def test_identical_revisions_get_one_audit(self):
        self.candidate("same document")
        report_path = self.folder / "report.json"
        data = json.loads(report_path.read_text())
        dupe = dict(data["lanes"][0][0], id="r0-draft-1")
        data["lanes"][1].append(dupe)
        report_path.write_text(json.dumps(data))
        (self.folder / "r0-draft-1.json").write_bytes((self.folder / "r0-draft-0.json").read_bytes())
        self.assertEqual(list(package.candidates(self.folder, self.source)),
                         [("r0-draft-0", "same document")])

    def test_no_unchanged_fallback_after_supported_revision(self):
        self.candidate("first proof")
        report_path = self.folder / "report.json"
        data = json.loads(report_path.read_text())
        original = data["lanes"][0][0]
        original["unchanged"] = True
        for name, text in [("r0-draft-1", "revised"), ("r1-draft-1", "later")]:
            checksum = hashlib.sha256(text.encode()).hexdigest()
            data["lanes"][1].append(dict(original, id=name, sha256=checksum, unchanged=False))
            (self.folder / (name + ".json")).write_text(json.dumps({"text": text, "incomplete": None}))
        report_path.write_text(json.dumps(data))
        self.assertEqual([text for _, text in package.candidates(self.folder, self.source)],
                         ["revised", "later"])

    def test_final_review_preserves_blanks_and_checks_digests(self):
        skipped = self.root / "skipped.tex"
        skipped.write_text("Other problem")
        self.candidate("useful article")
        self.out.mkdir()
        article = self.out / self.source.name
        article.write_text("useful article")
        (self.run / "packaging.json").write_text(json.dumps({
            skipped.name: {"selected": None},
            self.source.name: {"selected": "r0-draft-0",
                               "sha256": hashlib.sha256(article.read_bytes()).hexdigest()}}))
        inputs = self.root / "final-inputs"
        self.assertEqual(run.prepare_revision([self.source, skipped], self.run, self.out, inputs), 1)
        self.assertEqual((inputs / self.source.name).read_bytes(), self.source.read_bytes())
        self.assertFalse((inputs / skipped.name).exists())
        article.write_text("changed article")
        with self.assertRaisesRegex(ValueError, "changed"):
            run.prepare_revision([self.source], self.run, self.out, self.root / "changed")

    @patch.object(package, "compile_tex", return_value=(1, ""))
    def test_double_accept_cannot_override_missing_or_disputed_evidence(self, compile_tex):
        proof = "Assume every hyperfield embeds strongly into a quotient."
        self.candidate(proof)
        for name, supported in [("absent", None), ("refuted", False), ("changed", True)]:
            if supported is not None:
                with patch.object(audit, "response", return_value=(
                        "No support.\nUNSUPPORTED", {"status": "completed"})):
                    result = audit.audit(self.source, proof, "test", False)
                self.assertFalse(result["supported"])
                if supported:
                    result.update(supported=True, sha256="other")
                (self.folder / "r0-draft-0-audit.json").write_text(json.dumps(result))
            package.package(self.source, self.run, self.out / name, 1)
            self.assertEqual((self.out / name / self.source.name).read_text(), package.BLANK)
        self.assertEqual(compile_tex.call_count, 3)

    @patch.object(package, "compile_tex", return_value=(1, ""))
    def test_pack_and_reject_changed_candidate(self, _):
        proof = package.BLANK.replace("No solution claimed.", "A proof.")
        self.candidate(proof)
        with patch.object(audit, "response", return_value=(
                "Checked.\nSUPPORTED", {"status": "completed"})):
            result = audit.audit(self.source, proof, "test", False)
        result["challenge"] = {"survived": True}
        (self.folder / "r0-draft-0-audit.json").write_text(json.dumps(result))
        package.package(self.source, self.run, self.out, 1)
        self.assertEqual((self.out / self.source.name).read_text(), proof)
        (self.folder / "r0-draft-0.json").write_text(json.dumps({"text": "different"}))
        with self.assertRaisesRegex(ValueError, "Candidate changed"):
            list(package.candidates(self.folder, self.source))
        self.source.write_text("different")
        with self.assertRaisesRegex(ValueError, "Problem changed"):
            list(package.candidates(self.folder, self.source))

    @patch.object(repair, "compile_tex", return_value=(None, "undefined macro"))
    def test_use_objections_for_next_run(self, _):
        self.candidate("draft", ("REPAIR", "ACCEPT"))
        for i in (1, 2):
            (self.folder / f"r0-review-{i}-of-0.json").write_text(
                json.dumps({"text": f"report {i}"}))
        repair.hints(self.source, self.folder, self.out)
        text = (self.out / "sample.txt").read_text()
        for phrase in ("draft", "report 1", "report 2", "undefined macro"):
            self.assertIn(phrase, text)

    def test_challenge_catches_false_counting_claim_and_rejects_truncation(self):
        proof = "Three choices from three labels force a repeat."
        for status, finding, passed in [
                ("completed", "Choose distinct labels.\nREFUTED", False),
                ("completed", "Gap.\nUNCERTAIN", False),
                ("incomplete", "Done.\nSURVIVED", False),
                ("completed", "Checked.\nSURVIVED", True)]:
            with patch.object(audit, "response", return_value=(finding, {"status": status})):
                self.assertEqual(audit.challenge(self.source, proof, "test")["survived"], passed)

    def test_deep_checks_both_have_a_veto(self):
        for dependency, survived in [(True, True), (True, False), (False, True), (False, False)]:
            with patch.object(audit, "audit", return_value={"supported": dependency}) as check, \
                    patch.object(audit, "challenge", return_value={"survived": survived}) as attack:
                result = audit.assess(self.source, "paper", "test", False, True)
                check.assert_called_once_with(self.source, "paper", "test", False, deep=True)
                attack.assert_called_once()
                self.assertEqual(result["supported"], dependency and survived)
        with patch.object(audit, "audit", return_value={"supported": False}), \
                patch.object(audit, "challenge") as attack:
            self.assertFalse(audit.assess(self.source, "paper", "test", False, False)["supported"])
            attack.assert_not_called()

    def test_report_counts_derived_responses_once(self):
        record = {"usage": {"input_tokens": 23, "output_tokens": 9}, "request": "hash",
                  "incomplete": None}
        for name in ("r0-draft-0", "r0-draft-0-patch", "r0-review-1-of-0",
                     "r0-review-1-of-0-attempt", "r0-review-1-of-0-retry"):
            (self.folder / (name + ".json")).write_text(json.dumps(record))
        totals = report.summary(self.folder)
        self.assertEqual((totals["drafts"], totals["reviews"], totals["tokens"]), (1, 2, 96))

    def test_restrict_counterexamples_to_arithmetic(self):
        self.assertFalse(witness.scalar_claim(r"Rank of a matrix is >= 0"))
        self.assertTrue(witness.scalar_claim(r"Among three indices two coincide"))
        self.assertEqual(witness.solve("unused", '(include "/hidden")'), "")
        self.assertEqual(witness.solve("unused", '(set-option :verbose 1)'), "")
        with patch.object(witness, "response", return_value=("SKIP", {"status": "completed"})):
            self.assertEqual(witness.probe("claim", "test", None)["witness"], "")

    def test_exclude_undefined_quotients_and_unconstrained_outputs(self):
        bounds = "(declare-const n Int) (declare-const y Int) (assert (>= n 0)) "
        self.assertFalse(witness.eligible_query(bounds + "(assert (not (= y n)))"))
        self.assertFalse(witness.eligible_query(bounds + "; y\\n(assert (not (= y n)))"))
        both = bounds + "(assert (> y 0)) "
        for op in ("/", "div", "mod"):
            self.assertFalse(witness.eligible_query(both + f"(assert (= ({op} y n) 0))"))
        self.assertTrue(witness.eligible_query(both + "(assert (not (> (+ n y) 0)))"))

    @unittest.skipUnless(shutil.which("z3") and shutil.which("bwrap"), "needs Z3 and bwrap")
    def test_three_values_can_be_distinct(self):
        formula = "\n".join(f"(declare-const {v} Int)\n(assert (and (<= 1 {v}) (<= {v} 3)))"
                            for v in "jkl") + "\n(assert (distinct j k l))"
        self.assertIn("sat\n", witness.solve(shutil.which("z3"), formula))
        self.assertEqual(witness.solve(shutil.which("z3"), formula + "\n(assert (= j k))"), "")

    def test_official_baseline_receives_only_question(self):
        prompt = self.root / "prompt.txt"
        prompt.write_text("Heading\n\nBefore [Question] After")
        self.out.mkdir()
        with patch.object(research, "response", return_value=("proof", {})) as response:
            research.baseline(self.source, self.out, prompt, "test", "low", 500)
        response.assert_called_once_with("Before Test problem After", "test", "low", 500)
        self.assertEqual((self.out / self.source.name).read_text(), "proof")
