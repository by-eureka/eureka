# Contribute to Eureka

Use `dev` for new work and `main` for the checked stable version. Feature PRs target `dev`. Stable promotions and stable fixes each require my explicit approval before merge.

## Separate checkouts

Use a dedicated clone for each channel. The [quick start](README.md#quick-start) creates a stable checkout. For development, clone `dev` and follow its own setup instructions. Keep each run with its matching checkout, packages and image.

[scripts/env.sh](scripts/env.sh) defines the stable image names, package path, Compose project and retrieval network. The harness pins a run to an immutable image ID. Build new dependencies into a **new** `PACKAGES` directory so an active run keeps its original packages. Use `scripts/stop-services.sh` in the matching checkout to stop its retrieval project.

## Everyday work

1. Open an issue describing the change. Create a branch from current `dev`. If the checkout has unfinished work, use a separate worktree.

   ~~~bash
   git fetch origin
   git switch -c feature/my-change origin/dev
   ~~~

2. Run the [checks relevant to the change](harness/deploy/README.md#tests). Changes to shared runtime defaults need setup, run and shutdown tested together.
3. Push the feature branch, open a PR to `dev`, and link the issue. Merge after the branch is current and the required `checks` job passes. The [CI workflow](.github/workflows/test.yml) defines its regression, Nix and native Beam/verifier jobs.

   ~~~bash
   git push -u origin feature/my-change
   gh pr create --base dev
   ~~~

The `rust-unit-coverage` artifact contains JSON totals and LCOV files for both Rust unit suites. Run `gh run download RUN_ID -n rust-unit-coverage` for the commit you are testing. In each LCOV file, `SF:` names the source and `DA:line,0` marks an unexecuted line.

For branch coverage, open the Rust nightly job summary or download `rust-unit-branches` from the same run. Its JSON and LCOV files cover the first-party controller and worktree code. `BRDA:` records identify the individual branch outcomes. CI pins the nightly compiler used for this measurement. [Rust branch instrumentation](https://github.com/taiki-e/cargo-llvm-cov#usage)

## Change the documentation

Before implementing a user-facing change, put the reader's task and expected result in the issue. Invite the reader to try the example. Update the guide in the same PR as the behavior and record which steps you tested. A question, correction or reproduction is enough to [open a documentation issue](https://github.com/by-eureka/eureka/issues/new).

Keep the first-use example in the README, reusable procedures in `docs/`, and operator instructions beside deployment or retrieval code. Match the names in the scripts. Link to the relevant section for shared details. [Write the Docs principles](https://www.writethedocs.org/guide/writing/docs-principles/)

## Promotion to stable

For a promotion PR from `dev` to `main`, include the exact commit, CI and real-runtime results, migration steps and compatibility changes. Wait for my explicit approval for that change. Carry approved stable fixes back into `dev`.

Both branches require pull requests. Keep auto-merge disabled and preserve release history, including the original [stable baseline](https://github.com/by-eureka/eureka/tree/stable-baseline-2026-11-15).
