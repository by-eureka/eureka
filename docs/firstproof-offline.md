# Answer First Proof questions on another machine

Use these scripts to hand the [LaTeX swarm](swarm.md#start-from-latex) to someone else. They take a directory of questions and leave one LaTeX document per question within 24 hours. A prepared machine can run without internet access.

## Check the machine

You need x86-64 Linux, a systemd user session and about 700 GB of disk for the default weights and images. I based the packages on Ubuntu 24.04. Install these once as root, along with Docker. A local model also needs the NVIDIA driver and the NVIDIA Container Toolkit. Its server keeps the 189 GiB of Engram tables in host memory, on top of the 14 GiB for each worker.

~~~bash
apt-get install -y bubblewrap build-essential curl git jq poppler-utils python3-venv util-linux
sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
usermod -aG docker "$RUNNER"
loginctl enable-linger "$RUNNER"
~~~

The `sysctl` line lifts an Ubuntu restriction that stops Bubblewrap. The other programs come from the prepare step.

| Part of the swarm | What it needs from the host |
| --- | --- |
| Lean workers, planners, experiments, statement packets and the release audit | Docker. Each uses its own container without a network |
| The independent check of every proof | A systemd user session, Bubblewrap with unprivileged user namespaces, and the Lean toolchain on the host |
| Article compilation | Bubblewrap, `prlimit` and `pdfinfo` |
| A local model | Docker with GPU access |

A plain `docker run` container usually has no systemd session, no Docker daemon and no user namespaces. The swarm cannot verify a proof there. Use the host or a virtual machine.

## Prepare with internet access

~~~bash
git clone --recurse-submodules https://github.com/by-eureka/eureka.git
cd eureka
scripts/firstproof-prepare.sh
~~~

This fetches pinned toolchains, Mathlib, Tectonic, the SGLang image and the model weights into `runs/firstproof`. It builds the harness, the Lean image and the library index. Set `STATE` to use another disk. If something fails, repeat the command. It keeps the finished downloads. Read `manifest.json` for the versions.

To use another model, set `MODEL_REPO` and the full commit ID in `MODEL_REVISION`. A different architecture also needs its own `SGLANG_ARGS`. See [the defaults](../scripts/firstproof-env.sh).

The defaults put the Engram tables of DeepSeek V4.1 Flash in host memory. With them on eight 80 GB GPUs, the prompt cache holds just 1.9 million tokens. Twenty provers then push each other's prompts out, and the server reads them again on every turn. Without them it holds 17.4 million. I compared two runs of the same questions for 20 minutes each during proof search. Output went from 318 to 1,249 tokens per second and cache hits from 11% to 98%. The slower run was further along, so part of the gap may come from longer prompts.

The server answers up to 96 requests at once. On eight H100s 49 requests of a proof search came to 2,700 tokens per second, and the 32 that I allowed before to about 1,750. Each reply gets slower but the machine writes more. On eight H200s 96 requests for articles gave 4,500 tokens per second and 32 gave 2,280.

SGLang compiles GPU kernels the first time it serves a model. On eight H100s this took about 10 of the 15 to 17 minutes before the first reply. If prepare finds the GPUs, it starts the server once and keeps the kernels in `server-cache/`. Prepare on the machine that will run the model, or one with the same GPUs. Otherwise the first run pays this cost out of its 24 hours.

For a machine without internet access, copy the whole checkout including the state directory. Keep the ownership with the user who will run it. Then check the copy.

~~~bash
cd runs/firstproof
sha256sum --quiet --check SHA256SUMS models/*.sha256
~~~

## Run

Put one UTF-8 question in each `.tex` file. Check the machine first, then start the run in a session that survives a disconnect.

~~~bash
scripts/firstproof-run.sh --dry-run questions answers
scripts/firstproof-run.sh questions answers
~~~

The script serves the model on `127.0.0.1` with a new key in a private file. It stops the server and deletes the key on exit.

To call a hosted model instead, prepare with `--hosted`. This leaves out the weights and the server, and the run needs no GPU. The endpoint must support Chat Completions with tools.

~~~bash
scripts/firstproof-prepare.sh --hosted
scripts/firstproof-run.sh --base-url https://api.deepseek.com --api-key-file ~/.deepseek-key \
  --model deepseek-flash questions answers
~~~

The workers and the strategist ask for maximum reasoning effort. If an endpoint rejects `max`, set `EFFORT` and `PLANNER_EFFORT`. An empty `EFFORT` omits the field, and DeepSeek V4.1 Flash on SGLang then answers without thinking. Check `reasoning_tokens` in a trace before a long run.

The local server works on four independent tries per question at once, because one try leaves most of the GPUs idle and different tries solve different questions. With an endpoint the default is one. Set `SEEDS` to change it. Each try may use 20 million output tokens, which a local server is unlikely to reach in a day. With a paid endpoint, set `PROOF_TOKENS` to what you want to spend per try.

The harness reads the key file before each request. The scripts never print or copy the key. Pass the file rather than the key itself.

## Read the answers

`answers/` holds one document per question, under the same filename, from the first seconds of the run. Each starts as “No solution claimed.” An article replaces it once the proof passes the independent audit, a check that it answers the question, both article reviews and the limit of 20 pages. The harness publishes its own edition only when a batch ends in good order. The script collects each article as its question finishes, so a crash or a kill leaves the others in place.

The clock starts with the script and includes loading the model. Proof search stops an hour before the end. The last hour finishes the audits and articles of late proofs, and open questions can use what is left. The script stops everything a few minutes early. If the model server crashes, Docker restarts it and the search waits up to 20 minutes for it. If the machine restarts, repeat the command. It resumes the saved proofs under the original deadline. For a fresh start use a new answer directory.

The exit status is 0 if at least one pass finished, even with abstentions. Look in `answers.work/` for `harness.log`, `server.log` and the [evidence for each question](swarm.md#start-from-latex). Keep that directory private. The header of [firstproof-run.sh](../scripts/firstproof-run.sh) lists the settings. Give each try a worker slot, about 2 CPUs and 14 GiB of memory. With fewer slots than tries, the last ones may never start. Every question gets its first try before any gets a second.

## Look up definitions first

Set `DEFINITIONS=3` to begin with [three requests per question](../examples/firstproof/definitions.md) for the exact definitions behind its terms. The replies are joined and become the [reference notes](swarm.md#start-from-latex) of the run. The first pass waits for them, at most 45 minutes. I reviewed the statements of the ten Batch 3 questions twice with notes and twice without, and a model judged the approved ones against the published solutions. Without notes, 12 of 17 were wrong. With notes, 6 of 12 were, and three of those reviews had not finished. The number of right ones stayed about the same. One note is not enough, because a note can be wrong and everything after it trusts the note.

## Read a proved theorem once more

In a later run with one note per question, the note for a Batch 3 question said that a condition of a standard definition was not needed. The translator left the condition out, two reviewers approved the statement, and Lean proved a "no" that is false for the usual definition. Of twelve new notes for that question, eleven had the condition. With two more notes next to the wrong one, three of three reviewers reject that statement. But another false "no" for the same question still got two of three votes.

So set `LEAN_READERS=3` as well. When a theorem has a proof and an article, three sessions at full effort compare it with the question, the three notes and the [published results](#quote-published-results). They use [their own prompt](../examples/firstproof/lean.md), and two of them have to report a gap to hold the article back. A plain-language answer then stays in place. If the readers do not finish before the end of the run, the article counts.

| Votes that report a gap | Reviewers with one note | Reviewers with three notes | Last readers |
| --- | ---: | ---: | ---: |
| 10 false "no" statements for that question | 25 of 30 | 26 of 30 | 59 of 60 |
| the one of them that Lean had proved | 0 of 3 | 3 of 3 | 6 of 6 |
| 24 statements for 22 questions outside First Proof | 0 of 72 | 0 of 72 | 0 of 72 |

The false statements all concern one question, so this says little about other mistakes. Eight of the 24 have proofs. I read those, and they match their questions.

### Read its article alone

Lean checks the theorem and not the article about it, but a grader sees only the article. In a rehearsal, a plain-language answer was right and complete. Then a Lean proof of the same question finished, and its article took over. For the hardest lemma it gave "a short case check" and a table of the outcome, and all three grades went down.

So as many readers again see only the question and the article. [They are told](../examples/firstproof/written.md) that the theorem is right and look for a step that the text announces instead of proving. If two of three miss a step, the article does not replace a plain-language answer. Without one it still counts, and a plain-language answer that is accepted later takes its place.

| Graded articles with a Lean proof | Articles | At least two of three readers miss a step |
| --- | ---: | ---: |
| all grades full | 28 | 2 |
| some grade lower | 2 | 2 |

One of the last two is the article above, for which I wrote the prompt. In the other 26 articles with full grades no reader misses anything. The two that they turn down rest on long lists of numbers "verified directly". Turning down a good article costs little, because the answer that stays has passed all checks for plain-language articles.

## Answer in plain language too

Some questions never get a Lean proof in time. Set `ONESHOT` to also ask the model for whole articles, for example eight per question.

~~~bash
DEFINITIONS=3 ONESHOT=8 scripts/firstproof-run.sh questions answers
~~~

These requests run next to the proof search. [One prompt](../examples/firstproof/oneshot.md) asks for the article. It has to compile offline within 20 pages, and the model gets up to five chances to repair it. Then eight separate sessions [referee it](../examples/firstproof/referee.md). One vote against it ends that attempt. These sessions are quick (low effort). An article with eight votes goes to three referees at full effort, and [all of them](#take-one-careful-referee-seriously) have to accept it. Three more ignore the proofs and check that the article [gives what the question asks for](../examples/firstproof/answered.md). Two of them can turn it down. Another three only [compare the known theorems](#compare-the-known-theorems) with what the article makes of them. Then come two [critics](../examples/firstproof/critic.md). Each is told that an expert found a fatal error in the article and looks for it at full effort. If one reports an error, three more sessions [judge the claim](../examples/firstproof/claim.md), and two of them are enough to turn the article down. Then other readers have to [prove its steps](#make-readers-prove-the-steps) themselves. With `DEFINITIONS=3` the author and the referees also see the definition notes. The critics see only the question. The first article that survives becomes the answer, and the swarm keeps working on the question. A Lean proof replaces it.

Set `REVISIONS=2` to give a rejected article a second and a third chance. Its author [gets the report](../examples/firstproof/revise.md) and writes a better article, which goes through all of the checks again.

At most 24 of these attempts run at once (`ONESHOT_JOBS`). In two rehearsals the proof search filled the server for about nine hours and then left more and more of it idle. So after two hours, further attempts start whenever the local server has fewer than 64 requests. The [Batch 4 container](first-proof.md) runs up to 60 at once. With 24, the 16 articles of a round waited for each other, and a round took up to 100 minutes.

## Start again from what failed

Many attempts at a hard question fail in the same place. Set `TEAM_ROUNDS=20` to go on once all `ONESHOT` attempts at a question have failed. Two teams then [write notes](../examples/firstproof/team.md) on the failed articles and their reports: what is established, with proofs, what cannot work, what is missing, and four ways forward. Eight new articles per team start from its notes and go through the same checks. The next notes start from those articles and from the notes of both teams. The referees do not see any of these notes. The rounds end with an accepted article, after `TEAM_ROUNDS` of them, or with the run.

I tried this on the ten Batch 3 questions and on 12 others that had no right article yet. A model judged the articles against the authors' solutions:

| Batch 3 question | Single attempts | Round 3 | Round 4 | Round 5 | Round 6 | Round 10 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 5, right | 0 of 32 | 0 of 16 | 0 of 16 | 1 of 16 | 8 of 16 | 15 of 16 |
| 2, at least half right | 0 of 31 | 0 of 16 | 1 of 16 | 0 of 16 | 2 of 16 | 16 of 16 |
| 8, half right | 0 of 31 | 0 of 16 | 0 of 16 | 1 of 16 | 7 of 16 | 2 of 16 |

In round 10, 9 of the articles on question 2 are right in full.

The other seven Batch 3 questions got no article that was even half right, and neither did the 11 others that reached round 10. So the rounds help with few questions, and only after hours.

In a rehearsal of the [Batch 4 container](first-proof.md), question 5 of Batch 3 got a right article from the second round, after nine and a half hours. Its eight single attempts had all failed.

More articles also mean more chances to fool the referees. So I sent 67 articles from these rounds through all checks of this page. They accepted all 9 right ones, none of 11 half right ones and 8 of 47 wrong ones. All 8 answer the same question with the same false step. The model believes that step, so none of these checks catches it, and the notes pass it on to every new article.

Rehearsals of the container with rounds showed the same. The rounds gave two right answers, one that is mostly right and four wrong ones, although a second model had read three of the wrong ones last, five times each. That is why the next two sections exist. After three articles that pass the referees and the critics and fail one of these last checks, the question gets no answer in plain language. Its proof search goes on.

In four rehearsals of the container with 21 attempts per question, the attempts ran out after 9 to 13 hours, and then about 80 of 96 requests stood idle. All ten right answers in plain language to 22 questions outside First Proof came from the first three attempts. So the container makes eight attempts and then goes on in rounds.

## Quote published results

The author of an article may cite only textbook results, because a model that remembers a research paper often misstates it, and no referee can tell. Yet many questions need such a paper. With `PAPERS=1` and access to the internet, the model also [searches for papers on arXiv](../examples/firstproof/search.md), [picks papers](../examples/firstproof/pick.md) and [copies theorems and definitions](../examples/firstproof/quote.md) from their TeX source, in two rounds. It reads the papers whose arXiv numbers stand in the question before it searches. A passage that is not in the source word for word is thrown away. The author may cite what is left, and the referees compare each citation with the quote. The search runs on a local index of titles and abstracts if [arxiv-index.py](../scripts/arxiv-index.py) has written `STATE/arxiv.db`, as in the First Proof container, because arXiv's own search is often busy. The search takes about half an hour. The proof search and the authors do not wait for it. Each new attempt and each revision reads the papers that have arrived by then, and so do its referees. But no article is accepted before the search is over, because a paper can show that a definition note is wrong. If arXiv is slow or down, that wait ends two hours after the start. `PAPERS_BEFORE=20260430` finds only what was on arXiv by that day, for a fair test on old questions.

An article that passed all eight referees can still misquote a known theorem. In two rehearsals the same wrong article got through that way. So the model [lists the results that the article cites](../examples/firstproof/cited.md), looks each one up, [copies what the papers say about it](../examples/firstproof/trace.md) and [compares](../examples/firstproof/compare.md). If two of three comparisons find that the papers contradict the citation, the article goes back to its author with the correct statement. A result that nobody finds is no reason to reject.

A paper can also state more than it proves. One wrong article rested on a proposition that its paper states for any two summands and proves only when one of them is a lens space. All referees accepted that step, because they saw the quote and not the proof. So three readers get [the whole source of each quoted paper](../examples/firstproof/proof.md) that the article names. They check whether its proof covers the case in which the article uses the result. If one of them says no, the article goes back to its author with that report.

I tried this on 47 pairs of an article and a paper that it cites. Three drafts for that question misuse a result of that paper, and all nine readers found it. Of the other 44 pairs, 25 come from right articles and official solutions. One of these was turned down: an official solution that says "arguing exactly as in" where the readers wanted the argument. I had changed the prompt once after a first round on the same pairs.

At first it took two of the three to turn an article down. Then a rehearsal published a wrong one: it applied a lemma about one curve in a paper to a case that the paper's proof does not reach. One reader had found that step and named the reason, and the two others had overlooked it. In 74 pairs from wrong articles that had passed the quick referees, 12 had at least one such vote. In five pairs from right answers of the last rehearsals nobody voted that way.

## Make readers prove the steps

Every reader of a convincing article trusts the lemma that hides the difficulty. One wrong article passed eight quick referees, three thorough ones, two critics and five readings by a second model, and the proof of its main lemma was only a sketch. So the last readers do not judge the article. They have to write proofs:

- Three readers [write out the proof of its hardest step](../examples/firstproof/step.md).
- The model [splits the article](../examples/firstproof/split.md) into at most eight lemmas. A reader [gets one lemma](../examples/firstproof/lemma.md) with its proof and what it uses, and nothing else. If this reader cannot complete the proof, a second one tries.

If two readers fail at the hardest step, or two fail at the same lemma, the article goes back to its author with the report. This holds for the articles of the rounds too.

I tried this on 71 articles from earlier tests and on 31 answers in plain language that rehearsals had published:

| | Turned down |
| --- | ---: |
| 22 right answers | 5 |
| 2 half right answers | 1 |
| 7 wrong answers | 5 |
| 39 right articles | 6 |
| 32 wrong articles | 23 |

These readers often find a real slip in a right article, so it needs a repair and not a new start. In a wrong article the slip that they report is not always the fatal one. I also asked three checkers with the whole article whether each error is fatal. They called most of them repairable or mistaken, in wrong articles too, so that question does not help.

## Ask a second model

A model often believes its own false step, and then none of its readers can find it. Another model may not. Set `SECOND_MODEL` to a model at the same endpoint. It reads each article last, five times with the [referees' instructions](../examples/firstproof/referee.md), the notes and the papers. Two votes against the article turn it down. If the second model does not reply for an hour, the article counts without it.

I tried three models on the 27 answers in plain language that seven rehearsals of the [Batch 4 container](first-proof.md) had published, and on 53 other articles. The 14 wrong ones among those had passed the first model's referees and critics, and four of them are also among the five wrong answers:

| Turned down by two votes | GLM-5.3-Flash, five readings | GLM-5.2, five readings | GLM-5.3, three readings |
| --- | ---: | ---: | ---: |
| 20 right answers | 2 | 0 | 1 |
| 2 half right answers | 1 | 0 | 0 |
| 5 wrong answers | 1 | 3 | 2 |
| 39 right articles | 3 | 4 | 3 |
| 14 wrong articles | 11 | 3 | 10 |

Some wrong articles are turned down only in the last row, because that test lacked a paper that they cite. Eight of the 14 share the false step from [the rounds](#start-again-from-what-failed). GLM-5.3 and GLM-5.3-Flash turn down seven of the eight, GLM-5.2 none. The readers who have to prove a step stop every wrong article that GLM-5.2 stops here, so the container asks GLM-5.3-Flash. It is under the MIT license. The license of GLM-5.3 has an extra condition for large companies that sell access to models.

This is no guarantee. A later rehearsal published another article with the same false step. The readers who have to prove a step accept it, and GLM-5.3-Flash rejects it in four of ten readings.

The author does not get to revise an article that the second model turned down. I let the author revise 10 wrong ones with the reports of GLM-5.3. All 20 new versions were still wrong, and the second model accepted some of them.

## Check that the article answers the question

A correct article can still miss the question. In one rehearsal the question asked for a closed form, and the published answer was an infinite series that nobody had summed. The referees' instructions cover this case, and all eleven referees accepted it. So three readers at full effort look at nothing else. They list what the question asks for and quote the sentence that delivers each item.

On the 102 articles and answers from the test of the proofs above and on four more published answers, two of the three turned down none of 64 right articles and five of 40 wrong ones, among them that answer. At low effort, two of five turned down two right articles.

## Go over an accepted article once more

Some published answers have the right result and most of a proof, but one step is only sketched. Often a single reader had objected to that step, and one vote was not enough. So the author of an accepted article [gets these objections](../examples/firstproof/improve.md), checks each one and writes a final version. It goes through all of the checks again and takes the place of the first one only if it passes. If single readers still object to it, there is one more turn. If nobody objected to the first version, the author corrects only slips and leftovers of a draft. An objection of a critic is left out if a checker calls it mistaken, because critics are told to find an error and sometimes invent one.

The accepted article is the answer from the start, so nothing is lost if the run ends before the better version. A plain-language version replaces an article with a Lean proof only if [readers miss a step in it](#read-its-article-alone).

I tried this on twelve published answers with four new versions each, and three gradings by a model for each version, before any check:

| | New versions | Better | Same | Worse |
| --- | ---: | ---: | ---: | ---: |
| 7 right answers | 28 | 0 | 28 | 0 |
| 5 half right answers | 20 | 11 | 8 | 1 |

The gain comes from the objections: 9 of the 24 versions that had some are better, and 2 of the 24 that had none. An earlier prompt had made one right answer worse, because the author believed a critic who remembered a theorem wrongly. I changed the prompt after that, and all twelve answers were in that first test too.

At first the author also had to write out every sketched step of an article without objections. That made one published answer worse: a right step got a false reason. So I compared both instructions on 17 published answers, without any objection, with 60 new versions each. Two of the 17 had slips that cost them marks. All 60 versions of the short instruction are right in full, and it repaired both answers every time. Of the 60 others, 59 are.

## Take one careful referee seriously

At first two of the three referees at full effort were enough. Then a rehearsal published a wrong answer that quotes a known theorem in a stronger form than it has. That form is as hard as the question. One of the three referees said exactly this, and the two others let it pass. So I looked at the votes behind the 86 plain-language answers from my rehearsals that a model has graded:

| Grade | Answers | One of the three referees was against it |
| --- | ---: | ---: |
| below 0 | 10 | 4 |
| between 0 and 1 | 9 | 0 |
| 1 | 67 | 3 |

Now one of the three can turn an article down. The report goes to the author, and a right article can come back with that step repaired. The other six wrong answers had no such vote.

## Compare the known theorems

The next rehearsal published the same wrong answer again, and this time all three referees at full effort accepted it. The model remembers the theorem in a form that it does not have, and so do its readers. The papers on arXiv did not help either: three of three readers said that they support the wrong form.

A narrow question works better. Three readers at full effort [look for this mistake and nothing else](../examples/firstproof/known.md). They write down what each known theorem says, only as strongly as they can be sure of, and try to derive the form that the article uses. Then they ask why the question was still open if that form were known. One of the three can turn the article down. I tried it on articles that had all passed the quick referees:

| | Articles | No reader finds this mistake |
| --- | ---: | ---: |
| right | 64 | 61 |
| half right | 10 | 9 |
| wrong, on the question that these two rehearsals got wrong | 25 | 3 |
| wrong, on other questions | 7 | 6 |

For the two published articles, all three readers find it. The other wrong articles make other mistakes. My first version of the prompt had two examples that come close to this one theorem. Without them it does as well, so I left them out.

## Leave no step to a program

The model cannot run programs, and neither can its readers. One rehearsal published a wrong answer whose decisive step was a script for a computer algebra system that ends in an assertion. Nobody had run it, and every reader accepted it. So the prompts say that every calculation has to stand in the article, and an article that rests on a program goes back to its author. Of 460 earlier articles this concerns one.

## Limits of the readers

**Lean checks none of this, so it is off by default.** I tried it with Flash 1214, and a model judged the articles against the authors' solutions. With 32 articles for each of 22 recent questions and eight votes, the referees turned down 478 of 479 wrong articles and accepted 11 of 23 right ones. That published nine answers, eight right and one wrong. With only three votes, a run on the ten Batch 3 questions had published a wrong article that relies on an open conjecture.

So I collected articles that my runs or all eight quick referees had accepted, added right ones by other authors, and let referees at full effort read them, three per article:

| Articles | At least two of three accept |
| --- | ---: |
| 54 right ones | 49 |
| 16 wrong ones | 4 |

The critics catch other errors. One of those four articles copies a definition from a paper that words it loosely, and every referee trusts the quote. Four of four critics found that error when they saw the bare question, and one of six when they also saw the quote. In the same test they raised no false alarm on 18 right articles. That is why they see neither notes nor quotes. At least two wrong articles still pass everything.

Some of the wrong articles use a definition that leaves out a condition. Without the definition notes, the referees accepted three of those on one Batch 3 question. I added the rule on counterexamples after seeing that.

A definition note can be wrong too. In a later run the note for that question denied the condition, and all readers accepted a false counterexample. The run had found a paper with the right definition, but only after the author had started, and readers then got the same text as the author. Now they get the papers that have arrived since. With the paper in front of them, eight of eight quick referees and three of three at full effort turn that article down. Of 67 right articles, 66 still pass at full effort. All of these are questions that I had used before.

More notes help the reviewers of a Lean statement, but hardly the readers of an article. I let both kinds of referees read the same articles with [three notes](#look-up-definitions-first) instead of one:

| Articles that pass | One note | Three notes |
| --- | ---: | ---: |
| 67 right ones, all eight quick votes | 55 | 60 |
| 67 right ones, two of three at full effort | 66 | 65 |
| 12 wrong ones, all eight quick votes | 2 | 3 |
| 12 wrong ones, two of three at full effort | 4 | 3 |

Two of the wrong ones pass both rounds with either number of notes, and a third does with three. These differences are small enough to be chance.

The referees also turned down right articles. They accepted a cited theorem only from a textbook or from the quoted papers, so a known theorem from any other paper counted as unproved. Now such a theorem counts if the referee knows its exact statement and the article uses it correctly. I compared both rules on twelve right articles that had lost quick votes and on twelve wrong ones, all with the same notes and papers:

| Quick votes to accept | Old rule | New rule |
| --- | ---: | ---: |
| 12 right articles | 56 of 96 | 82 of 96 |
| 12 wrong articles | 38 of 96 | 38 of 96 |

I picked the right ones because they had lost votes, so part of their gain is chance. But the three that had lost most, mostly because of a cited theorem, went from 3 to 23 of 24. At full effort 11 of the 12 right articles pass with either rule. The wrong ones got 15 of 63 votes with the old rule and 19 of 63 with the new one.

These are small numbers and the wrong articles are the ones I happened to see, so expect some errors on new questions. Use `ONESHOT` together with `DEFINITIONS=3`. The log says which answers are in plain language, and `answers.work/oneshot/` holds every article and vote.

## Questions for the operator

* Does the run get its own machine, or a container? Are Docker, a systemd user session and unprivileged user namespaces available?
* Is there a GPU, and which one? The defaults expect eight with at least 80 GB each. Or should the run call a hosted endpoint with a key?
* Is there internet access during the run, or only before it? Can the state directory stay on the same machine?
* Do the 24 hours include the prepare step?
* Are the questions separate `.tex` files or one JSON file, and which filenames should the answers have?

The [tests](../harness/tests/test_firstproof_scripts.py) use stub programs. They cover the deadline, the abstentions and the handling of keys. I also rehearsed all three steps on a fresh Ubuntu machine with eight H100s and DeepSeek V4.1 Flash 1214. Prepare took 40 minutes. A run on the ten Batch 3 questions with a two-hour budget stopped 13 minutes early and left ten abstentions. No article was published there, and the machine kept its internet access. Rehearse on the target hardware before relying on a run.
