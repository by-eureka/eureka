# First Proof rehearsal and grading

These scripts rehearse a full First Proof run with Eureka and grade the result before the real benchmark.

- `ec2/` and `gpu/`: host setup, model servers for open-weight provers, and the runner (`compete-r5.sh`) that builds the submission container and runs the smoke, stop and scored stages the way First Proof does.
- `eval/`: one-shot baselines, referee tests and the judge. `judge.py` grades an answer with the Batch 3 rubric against the human solution. `calibrate.py` checks the judge against the human scores.
- `grade/grade_rehearsal.py`: grades every answer of a finished run and compares it with the Batch 3 systems.
- `tools/`: `panel_stats.py` (referee panel per problem, from `records/`), `early_grade.py` (grades answers while a run is still going), `grade_drafts.py` and `grade_split.py` (grade drafts the referees rejected or disagreed on).
- `run.sh`, `run-local.sh`, `scripted_model.py`: local checks on toy problems.

Setup:

- Clone the [Batch 3 data](https://github.com/1stproof/batch-3) to `$HOME/work/collab/data/batch-3`.
- Model access uses a short-term Bedrock API key from `AWS_BEARER_TOKEN_BEDROCK` or a key file. Set `CHAT_BASE_URL` for chat completions models and `BUCKET` for results. Keep keys out of the repo.

Example, grading a finished run:

```
cd scripts/first-proof-rehearsal/eval
python3 -I ../grade/grade_rehearsal.py RUN_DIR/output
cd RUN_DIR/output && python3 -I PATH/TO/tools/panel_stats.py
```
