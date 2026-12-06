#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
export EUREKA_TEST_ROOT="$(pwd -P)"
mkdir -p "${1:?supply a directory for coverage reports}"
export EUREKA_PYTHON_REPORT="$(cd "$1" && pwd -P)"
export COVERAGE_RCFILE="$EUREKA_TEST_ROOT/harness/tests/python-coverage.ini"
py=$("${PYTHON:-python3}" -c 'import sys; print(sys.executable)')
sources=()
while IFS= read -r -d '' file; do
  sources+=("$file")
done < <(git ls-files -z -- 'scripts/*.py' 'harness/*.py' ':(exclude)harness/tests/**')

# Legacy unit modules predate the test_unit_ prefix. The other suites use
# subprocesses, real Git checkouts, or shell commands and are in the full run.
unit_tests=(harness/tests/test_unit_*.py)
for module in prepare_putnambench prepare_verina score_logprobs tapis_pods; do
  unit_tests+=("harness/tests/test_$module.py")
done
unit_tests+=(test_trace_report.TraceReaderTests test_prepare_verisoftbench.VeriSoftBench.test_ambiguous_or_missing_proof_fails)
for suite in unit regression; do
  "$py" -m coverage erase
  if [[ "$suite" == unit ]]; then
    (cd harness/tests && "$py" -m coverage run -m unittest "${unit_tests[@]##*/}")
  else
    "$py" -m coverage run -m unittest discover -s harness/tests -p 'test_*.py'
  fi
  "$py" -m coverage combine
  "$py" -m coverage json -o "$EUREKA_PYTHON_REPORT/$suite.json" "${sources[@]}"
  if [[ "$suite" == unit ]]; then
    "$py" -m coverage report --fail-under=75 "${sources[@]}"
    "$py" -m coverage report --fail-under=90 scripts/prepare-ntp4vc.py
    "$py" -m coverage report --fail-under=100 scripts/smoke-model.py harness/deploy/tapis/pod.py scripts/score-logprobs.py harness/trace_report.py
  else
    "$py" -m coverage report --fail-under=81 "${sources[@]}"
    "$py" -m coverage report --fail-under=100 scripts/prepare-ntp4vc.py scripts/smoke-model.py harness/deploy/tapis/pod.py
  fi
done
