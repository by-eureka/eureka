#!/usr/bin/env python3
"""Fetch pinned demo exercises. Requires pyarrow; never edits an existing file.

Prepared dependency directories and Lake templates are supplied explicitly.
This does not build runtimes, execute downloaded Lean, or change VS Code settings.
"""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import urllib.request

STOCH = 'a0fe6463d6326ae266f4eef4db3da5530e396896'
LEET = '1c6aa6fe22aaf7d9a16bd3951c8ea72ec98a4e0e'


def fresh(file, text):
    file.parent.mkdir(parents=True, exist_ok=True)
    try:
        with file.open('x') as stream:
            stream.write(text)
    except FileExistsError:
        pass  # Preserve user edits, including previously generated exercises.


def fetch(cache, repo, revision, name):
    file = cache / repo.split('/')[-1] / revision / name
    if not file.exists():
        file.parent.mkdir(parents=True, exist_ok=True)
        temp = file.with_suffix(file.suffix + '.part')
        url = f'https://huggingface.co/datasets/{repo}/resolve/{revision}/{name}'
        with urllib.request.urlopen(url, timeout=120) as response, temp.open('wb') as output:
            shutil.copyfileobj(response, output)
        temp.replace(file)
    return file


def project(root, template, packages, files, names):
    for file in ['lean-toolchain', 'lake-manifest.json', 'lakefile.toml', 'lakefile.lean']:
        if (template / file).is_file():
            fresh(root / file, (template / file).read_text())
    (root / '.lake').mkdir(exist_ok=True)
    link = root / '.lake/packages'
    if not link.exists() and not link.is_symlink():
        link.symlink_to(packages.resolve(), target_is_directory=True)
    fresh(root / '.eureka/project.json', json.dumps({'proof_files': files, 'verification': {
        'challenge_module': 'EurekaVSCode.Challenge', 'solution_module': 'EurekaVSCode.Solution',
        'theorem_names': names, 'definition_names': [],
        'permitted_axioms': ['propext', 'Quot.sound', 'Classical.choice']}}, indent=2) + '\n')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ['demo', 'stoch-template', 'stoch-packages', 'leetcode-template', 'aeneas-packages', 'cache']:
        parser.add_argument('--' + name, type=Path, required=True)
    args = parser.parse_args()
    import pyarrow.parquet as pq
    for template, toolchain in [(args.stoch_template, 'leanprover/lean4:v4.35.0'), (args.leetcode_template, 'leanprover/lean4:v4.36.0')]:
        if (template / 'lean-toolchain').read_text().strip() != toolchain:
            raise ValueError(f'{template} must select {toolchain}; no toolchains will be changed')
        if not (template / 'lake-manifest.json').is_file():
            raise ValueError(f'{template} needs a pinned lake-manifest.json')
    for packages in [args.stoch_packages, args.aeneas_packages]:
        if not packages.is_dir():
            raise ValueError(f'Prepare dependencies first: {packages}')
    base = args.demo.resolve() / 'datasets'
    statements = json.loads(fetch(args.cache, 'IdanDavidovich/StochBench', STOCH, 'statements.json').read_text())
    fresh(base / 'licenses/StochBench.txt', fetch(args.cache, 'IdanDavidovich/StochBench', STOCH, 'LICENSE.txt').read_text())
    fresh(base / 'licenses/leetcode-rust-lean.txt', fetch(args.cache, 'Debargha/leetcode-rust-lean', LEET, 'LICENSE').read_text())
    projects = []
    for number, name in [(38, 'q38_coupon_collector_expected'), (57, 'q57_doob_martingale')]:
        row = next(s for s in statements if s['question_id'] == number)
        root = base / 'stochbench' / f'q{number}'; projects.append(root)
        prelude = 'import Mathlib\n\nopen MeasureTheory ProbabilityTheory Filter\nopen scoped ENNReal NNReal Topology\n\nnamespace StochDemo\n'
        if number == 57:
            prelude += 'variable {Ω : Type*} {m0 : MeasurableSpace Ω}\n'
        fresh(root / 'Proofs/Solution.lean', prelude + '\n' + row['lean_statement'] + '\n\nend StochDemo\n')
        project(root, args.stoch_template, args.stoch_packages, ['Proofs/Solution.lean'], ['StochDemo.' + name])
        attribution = f'Source: https://huggingface.co/datasets/IdanDavidovich/StochBench\nRevision: {STOCH}\nAttribution: StochBench authors. License: CC BY-NC-SA 4.0; see ../../licenses/StochBench.txt.\n'
        fresh(root / 'README.md', f'# StochBench Q{number}\n\nOpen `Proofs/Solution.lean` and use Eureka CodeLens. Dataset statement wrapped in a namespace, ported from upstream Lean 4.30 to this prepared Lean 4.35/Mathlib project. Proof holes remain intentional.\n\n' + attribution)
        fresh(base / 'notes' / f'StochBench-Q{number}.md', f'# StochBench Q{number}\n\n' + row['informal_statement'] + '\n\n' + attribution)
    parquet = fetch(args.cache, 'Debargha/leetcode-rust-lean', LEET, 'data/programs/train.parquet')
    rows = pq.read_table(parquet, filters=[('task_id', 'in', ['add-digits', 'reverse-integer'])]).to_pylist()
    if len(rows) != 2:
        raise ValueError('Expected exactly two selected program rows')
    for row in rows:
        task = row['task_id']; root = base / 'leetcode' / task; projects.append(root)
        namespace = row['lean_function'].rsplit('.', 1)[0]
        code = root.joinpath(*namespace.split('.'), 'Code')
        for key, filename in [('lean_types', 'Types.lean'), ('lean_funs', 'Funs.lean'), ('lean_funs_external', 'FunsExternal.lean')]:
            if row[key]:
                fresh(code / filename, row[key])
        fresh(root / 'Specs.lean', row['lean_specs']); fresh(root / 'solution.rs', row['rust_solution'])
        fresh(root / 'test-cases.json', json.dumps(row['test_cases'], indent=2) + '\n')
        fresh(root / 'program.json', json.dumps({k: v for k, v in row.items() if 'trajectory' not in k}, indent=2) + '\n')
        target = 'AegisSpec.AddDigits.spec_4' if task == 'add-digits' else 'AegisSpec.Reverse.spec_12'
        project(root, args.leetcode_template, args.aeneas_packages, ['Specs.lean'], [target])
        attribution = f'Source: https://huggingface.co/datasets/Debargha/leetcode-rust-lean\nRevision: {LEET}\nLicense: MIT; see ../../licenses/leetcode-rust-lean.txt.\n'
        fresh(root / 'README.md', f'# {task}\n\nOpen `Specs.lean` and use Eureka CodeLens. Starter proof target: `{target}`. Rust and generated Lean source are preserved from the dataset. Requires the prepared Lean 4.36/Aeneas runtime.\n\n' + attribution)
        fresh(base / 'notes' / (task + '.txt'), row['description'] + '\n\nRust source:\n' + row['rust_solution'] + '\n\n' + attribution)
    fresh(args.demo / 'EurekaExamples.code-workspace', json.dumps({'folders': [{'name': 'Original demo', 'path': '.'}] + [{'name': str(p.relative_to(base)), 'path': str(p.relative_to(args.demo.resolve()))} for p in projects], 'settings': {}}, indent=2) + '\n')
    hashes = [{'path': str(p.relative_to(base)), 'sha256': hashlib.sha256(p.read_bytes()).hexdigest()} for root in projects for p in root.rglob('*') if p.is_file() and '.lake' not in p.parts]
    fresh(base / 'provenance.json', json.dumps({'stochbench_revision': STOCH, 'leetcode_revision': LEET, 'files': hashes}, indent=2) + '\n')
    print('Prepared:', *(str(p) for p in projects), sep='\n')
    print('Next: select matching host runtime profiles and build the generated Aeneas modules before opening Specs.lean. See examples/datasets.md.')


if __name__ == '__main__':
    main()
