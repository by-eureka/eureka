# Answer First Proof problems

[First Proof](https://1stproof.org/) gives each system ten unpublished research problems in LaTeX and runs it on its own servers for at most 24 hours. Human referees score each answer from −1 to 1 on correctness, exposition and attribution. A wrong proof scores below a blank answer, so a system gains by submitting only what it can stand behind.

[scripts/first-proof.py](../scripts/first-proof.py) runs the whole pipeline. For each problem:

1. It makes a Mathlib template with the statement as `Problem.tex` and runs the [`research` workflow](problems.md#write-up-a-research-problem) with several leads.
2. It drops write-ups that claim nothing, do not compile or exceed 20 pages. Full proofs go first.
3. It sends each remaining write-up to the `referee` workflow. The referees start without the author's conversation and check statement fidelity before correctness.
4. It submits the first full proof that every referee accepts. Failing that, it submits the first partial solution that every referee confirms, labelled as partial. Otherwise it submits no solution.

Every answer restates the problem verbatim from the input, so the statement a referee reads is always the one that was asked. A failed, missing or unreadable referee report counts as a rejection.

## Prepare the host

First Proof runs systems on CPU-only Linux machines and calls the model through a public API. Prepare the same kind of host once, as described in [runtime setup](../harness/deploy/README.md#setup): Docker, Bubblewrap, a systemd user session, elan with the template's toolchain, the `eureka-lean:dev` image and its prepared packages. Then build the controller with `scripts/build.sh`. Install `pdflatex` to check that answers compile and fit the page limit. Without it, answers are written but not compiled.

## Run a batch

Put one statement per problem in a directory, named `<id>.tex`. Each file can be a whole LaTeX document or just the statement. Set the model as for [a proof run](runs.md#use-another-provider) and start the batch:

~~~bash
MODEL=deepseek-flash LOGPROBS=false API_KEY_FILE=~/.deepseek-key \
  python3 scripts/first-proof.py problems runs/batch4 --budget-hours 23
~~~

| Option | Default | Meaning |
| --- | --- | --- |
| `--leads` | 2 | Research leads per problem |
| `--referees` | 2 | Referees per write-up. Every referee must agree. |
| `--parallel` | 2 | Problems worked on at the same time |
| `--budget-hours` | 24 | Wall-clock budget for the batch. The last 10 minutes are kept for writing answers. |

Flags after `--` go to every harness run, for example `-- --cpus 1 --memory-mib 8192` or `-- --effort max`. Each problem gets an equal share of the budget from when it starts, 70% for research and the rest for referees. An overrunning run is stopped with SIGTERM, so its leads save their candidates and a saved write-up can still be refereed.

Size the run to the machine. Each lead and each referee uses one sandbox, by default 2 CPUs and 12 GiB of memory, so 2 problems with 2 leads each need 8 CPUs and 48 GiB.

## Read the results

`runs/batch4/answers/<id>.tex` is the answer to submit. `answers/<id>.json` records each candidate's claim, LaTeX check and referee verdicts, and which candidate was chosen. `summary.json` lists every problem. The harness runs, traces and captured requests for a problem are under `problems/<id>/run-N/`.

Run the same command again to continue an interrupted batch. Problems that already have an answer are kept. To redo one problem, delete its `answers/<id>.tex`.

## Dry run before submitting

Run the pipeline end to end on the [Batch 3 problems](https://1stproof.org/), whose referee reports are public, with the same model, machine type and budget as the submission. Compare the chosen answers with the published reports, especially where the referees accepted a proof that the human referees rejected. Tighten the referee count or the research prompt before trusting the pipeline with new problems.
