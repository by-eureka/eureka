"""Contract checks for offline rollout rescoring; no model server is needed."""

import io
import json
import os
from pathlib import Path
import runpy
import tempfile
import unittest
import urllib.error
from unittest.mock import patch


SCRIPT = Path(__file__).resolve().parents[2] / "scripts/score-logprobs.py"
SCORER = runpy.run_path(str(SCRIPT))


def response():
    return {"choices": [{
        "prompt_token_ids": [10, 20, 30],
        "prompt_logprobs": [None, {"20": {"logprob": -0.5, "decoded_token": " b"}},
                            {"30": {"logprob": -1.5, "decoded_token": " c"}}],
        "logprobs": {"tokens": ["a", " b", " c"]},
        # Some vLLM versions generate one token despite max_tokens=0. Never score it.
        "token_ids": [99],
    }]}


class ScoreLogprobsTests(unittest.TestCase):
    def test_scores_only_supplied_tokens_and_allows_first_null(self):
        rows = SCORER["token_scores"](response(), [10, 20, 30])
        self.assertEqual([row["token_id"] for row in rows], [10, 20, 30])
        self.assertEqual([row["logprob"] for row in rows], [None, -0.5, -1.5])

    def test_missing_or_misaligned_scores_fail(self):
        for scores in [None, [], [None], [None, None, None],
                       [None, {"99": {"logprob": -1}}, {"30": {"logprob": -1}}]]:
            with self.subTest(scores=scores):
                data = response()
                data["choices"][0]["prompt_logprobs"] = scores
                with self.assertRaises(ValueError):
                    SCORER["token_scores"](data)

    def test_invalid_numeric_scores_fail(self):
        for score in [None, True, "-0.5", float("nan"), float("inf")]:
            with self.subTest(score=score):
                data = response()
                data["choices"][0]["prompt_logprobs"][1]["20"]["logprob"] = score
                with self.assertRaises(ValueError):
                    SCORER["token_scores"](data)

    def test_changed_token_ids_fail(self):
        with self.assertRaisesRegex(ValueError, "changed"):
            SCORER["token_scores"](response(), [10, 21, 30])

    def test_cli_preserves_text_and_saves_provenance_without_credentials(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            prompt, continuation, output = [root / name for name in ["prompt", "answer", "scores.json"]]
            prompt.write_bytes(b"user\r\nassistant: ")
            continuation.write_bytes("π\n".encode("utf-8"))
            key = root / "key"
            key.write_text("test-secret\n")
            args = [str(SCRIPT), str(prompt), "--continuation", str(continuation), "--output", str(output)]
            env = {"BASE_URL": "http://example.invalid/v1", "MODEL": "test", "API_KEY_FILE": str(key)}
            data = response()
            with patch.dict(os.environ, env, clear=True), patch("sys.argv", args), \
                    patch("urllib.request.urlopen", return_value=io.BytesIO(json.dumps(data).encode())) as http, \
                    patch("sys.stdout", new_callable=io.StringIO):
                SCORER["main"]()
            request = http.call_args.args[0]
            self.assertEqual(request.full_url, "http://example.invalid/v1/completions")
            self.assertEqual(request.get_header("Authorization"), "Bearer test-secret")
            saved = json.loads(output.read_text())
            self.assertEqual(saved["request"]["prompt"], "user\r\nassistant: π\n")
            self.assertEqual(saved["provenance"], "rescored")
            self.assertEqual(saved["response"], data)
            self.assertNotIn("test-secret", output.read_text())

    def test_missing_scores_exit_with_error_without_output(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            prompt, output = root / "ids.json", root / "scores.json"
            prompt.write_text("[10, 20, 30]")
            args = [str(SCRIPT), str(prompt), "--token-ids", "--model", "test", "--output", str(output)]
            data = response()
            data["choices"][0]["prompt_logprobs"] = None
            with patch.dict(os.environ, {}, clear=True), patch("sys.argv", args), \
                    patch("urllib.request.urlopen", return_value=io.BytesIO(json.dumps(data).encode())):
                with self.assertRaisesRegex(SystemExit, "Scoring failed: Missing"):
                    runpy.run_path(str(SCRIPT), run_name="__main__")
            self.assertFalse(output.exists())

    def test_rejects_ambiguous_sequences_and_invalid_ids(self):
        for choices in (None, [], [{}, {}]):
            with self.subTest(choices=choices), self.assertRaisesRegex(ValueError, "one scored sequence"):
                SCORER["token_scores"]({"choices": choices})
        for ids in (None, [], [10], [True, 20], [10, -1]):
            data = response()
            data["choices"][0]["prompt_token_ids"] = ids
            with self.subTest(ids=ids), self.assertRaisesRegex(ValueError, "prompt token IDs"):
                SCORER["token_scores"](data)

    def test_cli_input_errors_and_existing_output_do_not_contact_provider(self):
        with tempfile.TemporaryDirectory() as tmp:
            prompt, out = Path(tmp) / "input", Path(tmp) / "scores"
            for text, flags, reason in (
                ("abc", [], "Set MODEL"),
                ("[1,2]", ["--model", "m", "--token-ids", "--continuation", str(prompt)], "whole sequence"),
                ("[1,-2]", ["--model", "m", "--token-ids"], "nonnegative integers"),
                ("", ["--model", "m"], "Input is empty"),
                ("valid", ["--model", "m"], "Output already exists"),
            ):
                prompt.write_text(text)
                if text == "valid":
                    out.write_text("keep this result")
                with self.subTest(reason=reason), patch.dict(os.environ, {}, clear=True), \
                     patch("sys.stderr", new_callable=io.StringIO) as errors, patch("urllib.request.urlopen") as http, \
                     patch("sys.argv", [str(SCRIPT), str(prompt), "--output", str(out), *flags]):
                    with self.assertRaises(SystemExit) as error:
                        SCORER["main"]()
                    self.assertEqual(error.exception.code, 2)
                    self.assertIn(reason, errors.getvalue())
                    http.assert_not_called()
            self.assertEqual(out.read_text(), "keep this result")

    def test_invalid_provider_metadata_leaves_output_available_for_retry(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            prompt, out = root / "ids.json", root / "scores.json"
            prompt.write_text("[10,20,30]")
            malformed = dict(response(), diagnostic=float("nan"))
            argv = [str(SCRIPT), str(prompt), "--token-ids", "--model", "example", "--output", str(out)]
            with patch.dict(os.environ, {}, clear=True), patch("sys.argv", argv), \
                 patch("urllib.request.urlopen", side_effect=[io.BytesIO(json.dumps(data).encode())
                                                             for data in (malformed, response())]) as send:
                with self.assertRaisesRegex(SystemExit, "Scoring failed"):
                    runpy.run_path(str(SCRIPT), run_name="__main__")
                self.assertEqual(list(root.iterdir()), [prompt])
                SCORER["main"]()
                self.assertIsNone(send.call_args.args[0].get_header("Authorization"))
            self.assertEqual(json.loads(out.read_bytes())["request"]["prompt"], [10, 20, 30])

    def test_http_failure_reports_status_without_echoing_the_response(self):
        with tempfile.TemporaryDirectory() as tmp:
            prompt, out = Path(tmp) / "input", Path(tmp) / "scores.json"
            prompt.write_text("example")
            error = urllib.error.HTTPError("http://localhost", 503, "Unavailable", {}, io.BytesIO(b"internal body"))
            argv = [str(SCRIPT), str(prompt), "--output", str(out), "--model", "example"]
            with patch("sys.argv", argv), patch.dict(os.environ, {}, clear=True), patch("urllib.request.urlopen", side_effect=error):
                with self.assertRaises(SystemExit) as failure:
                    runpy.run_path(str(SCRIPT), run_name="__main__")
            self.assertEqual(str(failure.exception), "Scoring failed: HTTP 503 Unavailable")
            self.assertFalse(out.exists())


if __name__ == "__main__":
    unittest.main()
