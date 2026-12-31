#!/usr/bin/env bash
# Assemble the organizers' private repository from one committed dev revision.
set -euo pipefail
# Keep the provider-specific invocation for the standalone OpenRouter image.
if [[ $# -eq 2 ]]; then
    exec "$(dirname "$0")/first-proof-export-openrouter.sh" "$@"
fi
[[ $# -eq 1 ]] || { echo "usage: $0 NEW_DIRECTORY" >&2; exit 2; }
source "$(dirname "$0")/env.sh"
dest=$(realpath -m -- "${1:?usage: scripts/first-proof-export.sh NEW_DIRECTORY}")
[[ ! -e "$dest" && ! -L "$dest" ]] || { echo "Choose a new directory." >&2; exit 1; }
cd "$ROOT"
revision=$(git rev-parse HEAD)
deploy=harness/deploy/first-proof
sources=(
    harness/{Cargo.toml,Cargo.lock,src,workflows,contracts,deploy/lean-releases.json}
    # The Rust crates load their unit modules by path, including during cargo fmt.
    harness/tests/{unit,cli_exit.rs,responses.rs,beam_surface.rs,lake_verifier.rs,first_proof_container.py}
    'harness/tests/fixtures/*.py' 'harness/tests/fixtures/*.sh'
    detector/{Cargo.toml,Cargo.lock,src,probes}
    worktrees/{Cargo.toml,Cargo.lock,src,tests}
    third_party/codex
    examples/{core,simple,tauceti,firstproof/blank.tex,firstproof/warmup.tex}
)
articles=(
    scripts/{firstproof-ask.py,firstproof_papers.py}
    examples/firstproof/{definitions,oneshot,revise,improve,referee,answered,known,written,step,split,lemma,claim,critic,lean}.md
    examples/firstproof/{search,pick,quote,cited,proof,compare,trace,team}.md
)
git diff --quiet "$revision" -- "$deploy" "${sources[@]}" "${articles[@]}" || {
    echo "Commit the submission changes before exporting." >&2
    exit 1
}

mkdir -p "$(dirname "$dest")"
stage=$(mktemp -d "$dest.staging.XXXXXX")
trap 'rm -rf -- "$stage"' EXIT
git archive "$revision:$deploy" | tar -xf - -C "$stage"
git archive --prefix=src/ "$revision" -- "${sources[@]}" | tar -xf - -C "$stage"
git archive --prefix=src/articles/ "$revision" -- "${articles[@]}" | tar -xf - -C "$stage"
printf '%s\n' "$revision" > "$stage/src/REVISION"
grep -Fxq "ARG BEAM_REV=$(git rev-parse "$revision:lean-beam")" "$stage/Dockerfile" || {
    echo "Update BEAM_REV to match the Lean Beam gitlink." >&2
    exit 1
}
mv -nT -- "$stage" "$dest"
[[ ! -d "$stage" ]] || exit 1
trap - EXIT
echo "Exported $revision to $dest"
