# Answer First Proof problems

[First Proof](https://1stproof.org/) gives each system ten unpublished research problems in LaTeX and runs it on its own servers for at most 24 hours. Human referees score each answer from −1 to 1 on correctness, exposition and attribution. A wrong proof scores below a blank answer, so a system gains by submitting only what it can stand behind.

[scripts/first-proof.py](../scripts/first-proof.py) runs the whole pipeline. For each problem:

1. It makes a Mathlib template with the statement as `Problem.tex` and runs the [`research` workflow](problems.md#write-up-a-research-problem) with several leads.
2. It keeps write-ups that claim a full proof, and drops those that do not compile or exceed 20 pages. Each write-up is compiled under the problem's own preamble, with any `\usepackage` lines or document wrapper it carries moved into that preamble. If the problem loads a package this machine lacks, the check leaves that package out (the answer keeps it). If the problem still does not compile here, write-ups go to the referees unchecked.
3. It sends each remaining write-up to the `referee` workflow. The referees start without the author's conversation and check statement fidelity before correctness.
4. It submits the first proof that every referee accepts.
5. Otherwise, while time remains, a new round of leads starts from the most promising write-up: a refereed proof with its reports or LaTeX error in `Reviews.md`, or else a partial result. After the last round it submits no solution.

A partial answer is never submitted. First Proof scores an acknowledged partial result like a blank answer, at best, and docks any wrong statement in it. In two Batch 3 rehearsals, the 6 partial answers that the referees confirmed scored 0 (4 of them), -0.5 and -1.

Every answer restates the problem verbatim from the input, so the statement a referee reads is always the one that was asked. A failed, missing or unreadable referee report counts as a rejection.

## Run a batch on a host

On a Linux host prepared as for [runtime setup](../harness/deploy/README.md#setup) (Docker, Bubblewrap, a systemd user session, elan, the `eureka-lean:dev` image and its packages), build the controller with `scripts/build.sh` and install `pdflatex`. Without `pdflatex`, answers are written but not compiled. The problems are First Proof's `input.json` or a directory of `<id>.tex` statements:

~~~bash
MODEL=deepseek-flash LOGPROBS=false API_KEY_FILE=~/.deepseek-key \
  python3 scripts/first-proof.py input.json runs/batch4 --budget-hours 23
~~~

| Option | Default | Meaning |
| --- | --- | --- |
| `--leads` | 2 | Research leads per round |
| `--referees` | 2 | Referees per write-up. Every referee must agree. |
| `--referee-models` | none | Comma-separated models, one referee each, instead of `--referees` referees with `MODEL`. Every referee must agree. |
| `--rounds` | 3 | Research rounds per problem, revisions included |
| `--parallel` | 2 | Problems worked on at the same time |
| `--budget-hours` | 24 | Wall-clock budget for the batch. The last 10 minutes are kept for writing answers. |
| `--work` | `OUTPUT/work` | Where the harness runs go. Elsewhere, their logs are copied to `OUTPUT/logs`. |

Flags after `--` go to every harness run, for example `-- --cpus 1 --memory-mib 8192` or `-- --wire-api chat --effort high`. A problem gets an equal share of the time left when it starts, and each round an equal share of the problem's time, 70% for research and the rest for referees. A revision round needs at least 15 minutes. An overrunning run is stopped with SIGTERM, so its leads save their candidates and a saved write-up can still be refereed. `API_KEY_FILE` is read again for every harness run, so a long batch can use short-term keys that are replaced while it runs. On SIGTERM, as when First Proof's timeout stops the container, every open problem is answered with no solution at once, the running harness runs get 20 seconds to stop, and the driver writes its summary and exits.

Each lead and each referee uses one sandbox, by default 2 CPUs and 12 GiB of memory, so 2 problems with 2 leads each need 8 CPUs and 48 GiB.

## Read the results

`OUTPUT/<id>.tex` is the answer to submit. `records/<id>.json` lists every round with each candidate's claim, LaTeX check, referee verdicts and reports, and which write-up was chosen. `summary.json` lists every problem. `tokens.jsonl` has one line per model response: the problem, stage, round and attempt, the input, cached, output and reasoning tokens, the provider's own usage report, and the length of the reasoning text, for providers that count reasoning only inside output tokens. `progress.json` is rewritten every minute with the state of each problem.

Run the same command again to continue an interrupted batch. Problems that already have an answer are kept. To redo one problem, delete its `<id>.tex`.

## Build the submission container

First Proof builds a submission with `docker build -t submitter-run .` at the repository root and runs it on a fresh CPU-only EC2 instance:

~~~bash
docker run --rm -v "$PWD/input.json:/data/input/input.json:ro" -v "$PWD/output:/data/output" \
  --env-file secrets.env submitter-run
~~~

[harness/deploy/first-proof.Dockerfile](../harness/deploy/first-proof.Dockerfile) is that root `Dockerfile`, and [first-proof-hardware.json](../harness/deploy/first-proof-hardware.json) is its `hardware.json`. The image holds Lean, Beam, elan, the template's Mathlib, the controller, TeX Live and the driver. It uses no BuildKit-only features, since First Proof builds with plain `docker build`. To build it from this repository:

~~~bash
docker build -f harness/deploy/first-proof.Dockerfile -t submitter-run .
~~~

The container cannot start Docker or Bubblewrap, so its harness runs use `--sandbox local`: each attempt runs directly in its workspace, with only the attempt's environment and a fresh home directory, as the unprivileged user 1001. The pipeline runs as root and starts each attempt with a cleared environment, so attempts cannot read the API key. Attempts are separated from the controller, not from each other, and the Lean packages are read-only for them. The research and referee workflows never use the verifier, which needs Bubblewrap.

`secrets.env` holds the key as `OPENAI_API_KEY`, or a key file as `API_KEY_FILE`. It can also set `MODEL`, `BASE_URL`, `WIRE_API`, `EFFORT` and the driver's `BUDGET_HOURS`, `PARALLEL`, `LEADS`, `REFEREES`, `REFEREE_MODELS` and `ROUNDS`, and `HARNESS_FLAGS` for extra harness flags. The image defaults to `global.openai.gpt-6.2-astra` on the Amazon Bedrock runtime endpoint in `us-west-2` over the Converse API, a 23.5-hour budget, 3 problems at a time, 2 leads and 8 rounds (in the Batch 3 rehearsal 3 rounds used only 3.3 of the 23.5 hours). In one shot, with no tools, this model scored +0.80 on average over the 10 Batch 3 problems with the calibrated judge, the best of the models tried. The 10 open-weight models tried on Bedrock all scored -1.00. Each write-up goes to a panel of two referees, `global.openai.gpt-6.2-astra` and `global.xai.grok-4.7`, and counts only if both accept it. In a one-shot test on Batch 3, the panel accepted 16 of the 18 answers that human referees scored correct and none of the 11 they scored wrong. On full proofs that strong models wrote in one shot, it accepted 14 of the 16 the judge scored correct and none of the 10 it scored below zero. `global.xai.grok-4.7` alone accepted 2 wrong proofs, both its own, so it does not referee alone. The earlier open-weight panel (`zai.glm-5`, `moonshotai.kimi-k2.5` and `moonshotai.kimi-k2-thinking`) accepted 4 wrong proofs in the second Batch 3 rehearsal. Set `REFEREE_MODELS=` to use `REFEREES` referees with `MODEL` instead.

## Dry run before submitting

Run the pipeline end to end on the [Batch 3 problems](https://1stproof.org/), whose referee reports are public, with the same model, machine type and budget as the submission. Compare the chosen answers with the published reports, especially where the referees accepted a proof that the human referees rejected. Tighten the referee count or the research prompt before trusting the pipeline with new problems.
