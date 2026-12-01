# Dataset playground

On gb10, open `/home/debargha/eureka-local-demo/EurekaExamples.code-workspace`
in the Remote SSH window. After installing the new extension, run
**Developer: Reload Window**. Keep **Editor: Code Lens** enabled and wait for
Lean to finish loading imports.

| Project | Open | Starter target | Runtime |
| --- | --- | --- | --- |
| StochBench Q38 | `datasets/stochbench/q38/Proofs/Solution.lean` | Coupon collector expected time | Lean 4.35 / Mathlib |
| StochBench Q57 | `datasets/stochbench/q57/Proofs/Solution.lean` | Doob martingale | Lean 4.35 / Mathlib |
| LeetCode add-digits | `datasets/leetcode/add-digits/Specs.lean` | `AegisSpec.AddDigits.spec_4` | Lean 4.36 / Aeneas |
| LeetCode reverse-integer | `datasets/leetcode/reverse-integer/Specs.lean` | `AegisSpec.Reverse.spec_12` | Lean 4.36 / Aeneas |

From **Eureka → Home → Choose proof file…**, search `q38` or `q57` and open
`Proofs/Solution.lean`. The older `datasets/stochbench/Q38.lean` and `Q57.lean`
convenience copies belong to the root demo, whose configured proof scope is only
`Demo.lean`; trying a workflow on those copies causes the scope warning. Keep
using the separate project files above. Opening the `.code-workspace` file is
optional: nested project discovery also works with the demo folder open directly.

Click **Eureka: Prove**, **Explain**, or **Refactor** above a declaration. Each
project has `.eureka/project.json`; the LeetCode starters each verify one named
obligation, not every theorem in the dataset. Change that configuration when you
want to tackle more obligations. CodeLens focuses the prompt on a declaration;
the editable scope remains the configured file and verification covers the
configured targets. Other `sorry` placeholders are intentional.

For notes, keep a Lean file from the destination project active and run
**Eureka: Autoformalize Notes into Lean**. Select examples under `datasets/notes`
or your own Markdown, text or LaTeX files. StochBench outputs can go under
`Proofs/FormalizedNotes`. Review the proposed modules before accepting them.

The gb10 host settings select `eureka-lean:dev` with
`/home/debargha/eureka-dev/lean-packages-dev` for the original demo and StochBench,
and `eureka-lean:aegis` with `/home/debargha/eureka-aegis/lean-packages-aegis`
for the LeetCode projects. These are host-specific settings, not portable project
configuration. The root demo now also has a matching Mathlib dependency for its
older convenience files. Prefer the separate project files in the table.

## Recreate the exercises

The script fetches pinned sources and preserves existing files. It requires
Python with `pyarrow`, a prepared Lean 4.35 Mathlib template and packages, and a
Lean 4.36 Aeneas template and packages. Install `pyarrow` in a dedicated venv.
It does not execute downloaded Lean, change system tools or set runtime profiles.

```sh
python scripts/prepare-demo-datasets.py \
  --demo /home/me/eureka-local-demo \
  --stoch-template /home/me/eureka-dev/examples/simple \
  --stoch-packages /home/me/eureka-dev/lean-packages-dev \
  --leetcode-template /home/me/leetcode-rust-lean \
  --aeneas-packages /home/me/leetcode-rust-lean/.lake/packages \
  --cache /home/me/.cache/eureka-demo-datasets
```

The LeetCode template must pin Aeneas
`0c19cd5bff9298565362c6ca9c4f48a29033a0e9` (including its `backends/lean`
subdirectory) and matching transitive dependencies. After reviewing the imported
sources, run `lake build Aegis.AddDigits.Code.Funs` in add-digits and
`lake build Aegis.Reverse.Code.Funs` in reverse-integer. Configure matching
`eureka.projectRuntimes` entries as described in the extension README.

Sources:

- [StochBench](https://huggingface.co/datasets/IdanDavidovich/StochBench), revision
  `a0fe6463d6326ae266f4eef4db3da5530e396896`. CC BY-NC-SA 4.0. The statements
  are wrapped in a namespace and checked against the demo's Lean 4.35 Mathlib;
  upstream used Lean 4.30. Q38 is marked an abstract formulation upstream;
  Q57 is marked literal. Consult the original informal statements when reviewing.
- [LeetCode Rust-to-Lean](https://huggingface.co/datasets/Debargha/leetcode-rust-lean),
  revision `1c6aa6fe22aaf7d9a16bd3951c8ea72ec98a4e0e`. MIT. Rust, generated Lean
  and specifications are extracted from the programs/train Parquet, preserving
  their source text. No dataset payloads are bundled in the VSIX.
