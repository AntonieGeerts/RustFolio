#!/usr/bin/env python3
"""Builds the randomized regression fixtures tests/fixtures/fuzz_{tag,html,iapi}_{cases,expected}.json.

Runs the seeded generators in tests/gen/fuzz/, records WordPress' results through the PHP runners
(tag_runner.php / iapi_runner.php via /var/www/wprust/reference/wp-php) and drops the cases on
which PHP itself throws (e.g. a TypeError from set_bookmark() before the first token).

To hunt for new divergences, run the generators with other seeds into a scratch directory and
replay them with `RF_FIXTURE_DIR=<dir> cargo test -p rf-html` (fixture names as below).
"""
import json, os, subprocess, sys, tempfile
HERE = os.path.dirname(os.path.abspath(__file__))
FIX = os.path.join(HERE, '..', 'fixtures')
WP_PHP = '/var/www/wprust/reference/wp-php'
PLAN = {
    'tag': [('tokens.py', 101, 800, 'tag'), ('attrs.py', 102, 800, ''), ('entities.py', 103, 600, '')],
    'html': [('tokens.py', 201, 500, 'fragment,full,normalize,dumponly'), ('structure.py', 202, 300, 'fragment,full,normalize,dumponly'),
             ('trees.py', 203, 100, '')],
    'iapi': [('iapi.py', 301, 400, '')],
}
out_dir = sys.argv[1] if len(sys.argv) > 1 else FIX
with tempfile.TemporaryDirectory() as tmp:
    for kind, gens in PLAN.items():
        cases = []
        for script, seed, n, kinds in gens:
            path = os.path.join(tmp, f'{kind}-{script}.json')
            subprocess.run([sys.executable, os.path.join(HERE, 'fuzz', script), str(seed), str(n), path] + ([kinds] if kinds else []), check=True)
            cases += json.load(open(path))
        cases_path = os.path.join(tmp, f'{kind}_cases.json')
        out_path = os.path.join(tmp, f'{kind}_out.json')
        json.dump(cases, open(cases_path, 'w'))
        runner = 'iapi_runner.php' if kind == 'iapi' else 'tag_runner.php'
        env = dict(os.environ, RF_CASES=cases_path, RF_OUT=out_path)
        subprocess.run([WP_PHP, f'require "{os.path.join(HERE, runner)}";'], env=env, check=True, stdout=subprocess.DEVNULL)
        expected = json.load(open(out_path))
        keep = [(c, e) for c, e in zip(cases, expected) if not (isinstance(e, list) and e and e[0] == 'EXCEPTION')]
        json.dump([c for c, _ in keep], open(os.path.join(out_dir, f'fuzz_{kind}_cases.json'), 'w'), ensure_ascii=False)
        json.dump([e for _, e in keep], open(os.path.join(out_dir, f'fuzz_{kind}_expected.json'), 'w'), ensure_ascii=False)
        print(kind, len(cases), '->', len(keep))
