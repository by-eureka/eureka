# First Proof questions

Fetch the public questions and give them to the [LaTeX workflow](../../docs/swarm.md#start-from-latex).

The [Rust example](../../harness/examples/firstproof.rs) checks [pinned downloads](../../harness/examples/firstproof/sources.json) and writes thirty questions to a fresh directory. Its manifest gives the source and digest for each question. The inputs exclude the author solutions.

~~~bash
cargo run --locked --manifest-path harness/Cargo.toml --example firstproof -- runs/public
cat runs/public/bench/b2-06.tex
~~~

To regenerate from a local cache, use `runs/copy --offline runs/public` as the arguments after `--`. Pass a single file to `swarm latex --input` to try a fresh translation. Allow for different choices of definitions and statements on each run.

To answer a whole directory of questions with one command, use the [offline First Proof scripts](../../docs/firstproof-offline.md).

The comparator checks the formal theorem. The correspondence with the original text remains a mathematical judgment, including when the three model sessions agree.

`blank.tex` is the abstention page for an [article edition](../../docs/swarm.md#produce-anonymous-articles). `warmup.tex` fills the offline TeX cache.

## Sources

The problem statements are by First Proof and the contributing authors of [batch one](https://github.com/1stproof/batch-1/blob/11a4d2cbe41d9ca1a21ec7b99b025a529d206ea4/First_Proof.tex) and [batch two](https://github.com/1stproof/batch-2/blob/274625a22e4748d5f9264ba3614353461520bd20/batch-2-raw-outputs/Batch2Problems/problems.json), under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). See the provenance notes for [batch one](https://github.com/1stproof/batch-1/blob/11a4d2cbe41d9ca1a21ec7b99b025a529d206ea4/DATA-LICENSE.md) and [batch two](https://github.com/1stproof/batch-2/blob/274625a22e4748d5f9264ba3614353461520bd20/DATA-LICENSE.md). The downloader also preserves the [batch three notice](https://github.com/1stproof/batch-3/blob/5908aab1a1067d0e858294950537d0c471d7bb7f/DATA-LICENSE.md).
