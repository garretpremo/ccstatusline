#!/usr/bin/env python3
"""A/B parity harness: runs ccstatusline 2.2.34 (Node) and ccstatusline-rs on
the same settings, payload, clock and home directory, and compares their
output byte for byte.

A case the Rust binary declines is reported separately: in production it would
be handed to the original, so it cannot differ, but it is not a fast-path pass.

    python3 parity/parity.py [--filter TEXT] [--jobs N] [--show-declined] [--json FILE]
"""
import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WORK = ROOT / 'parity' / '.work'
LEGACY = ROOT / 'legacy-dist' / 'package' / 'dist' / 'ccstatusline.js'
PRELOAD = ROOT / 'parity' / 'fake-time.cjs'
RUST = ROOT / 'target' / 'release' / 'ccstatusline-rs'
DECLINED_EXIT_CODE = 97

sys.path.insert(0, str(ROOT / 'parity'))
import cases as case_definitions  # noqa: E402
import fake_api  # noqa: E402

DEAD_PROXY = 'http://127.0.0.1:9'
_api = None
_api_guard = threading.Lock()


def api():
    """The fake usage API, started when the first case needs it."""
    global _api
    with _api_guard:
        if _api is None:
            _api = fake_api.FakeApi(WORK / 'fake-api', case_definitions.usage_api_scenarios())
        return _api


def api_environment(variables: dict) -> dict:
    """Points a case's environment at the fake usage API where it asks for it."""
    if not any('__API_' in value for value in variables.values()):
        return variables
    server = api()
    return {name: value.replace('__API_PROXY__', f'http://127.0.0.1:{server.port}').replace('__API_CA__', str(server.authority)) for name, value in variables.items()}


def write_home(home: Path, case: dict, asker: str = '') -> None:
    """Creates the isolated home directory a case renders in."""
    if home.exists():
        shutil.rmtree(home)
    home.mkdir(parents=True)
    now_s = case['now_ms'] / 1000
    usage_cache = 'usage-' + hashlib.sha256(str(home / '.claude').encode()).hexdigest()[:16] + '.json'
    for relative, spec in case.get('files', {}).items():
        target = home / relative.replace('__USAGE_CACHE__', usage_cache).replace('__USAGE__', usage_cache[:-len('.json')])
        target.parent.mkdir(parents=True, exist_ok=True)
        wrapped = isinstance(spec, dict) and 'content' in spec
        content = spec['content'] if wrapped else spec
        target.write_text((content if isinstance(content, str) else json.dumps(content)).replace('__HOME__', str(home)).replace('__ASKER__', asker))
        age = spec.get('age_s', 0) if wrapped else 0
        os.utime(target, (now_s - age, now_s - age))
    if case.get('setup'):
        setup_env = {'HOME': str(home), 'PATH': os.environ['PATH'], 'GIT_AUTHOR_NAME': 'T', 'GIT_AUTHOR_EMAIL': 't@example.com', 'GIT_COMMITTER_NAME': 'T',
                     'GIT_COMMITTER_EMAIL': 't@example.com', 'GIT_AUTHOR_DATE': '2026-01-01T00:00:00Z', 'GIT_COMMITTER_DATE': '2026-01-01T00:00:00Z'}
        subprocess.run(['bash', '-euc', case['setup']], cwd=home, env=setup_env, check=True, capture_output=True)


def run(command: list, env: dict, payload: bytes, cwd: Path):
    done = subprocess.run(command, input=payload, env=env, cwd=cwd, capture_output=True, timeout=60)
    return done.returncode, done.stdout, done.stderr.decode('utf-8', 'replace')


def run_shared_cache_case(index, case):
    """Checks each implementation accepts the git cache the other wrote."""
    work = WORK / f'{index:05d}'
    home = work / 'home'
    payload = json.dumps(case['payload']).encode().replace(b'__HOME__', str(home).encode())
    settings_path = work / 'settings.json'
    no_git = work / 'bin'
    outcomes = {}
    # A case about files written now is rendered at the real time, since their dates are real.
    now_ms = int(time.time() * 1000) if case.get('realtime') else case['now_ms']
    for first in ('legacy', 'rust'):
        write_home(home, case, f'{index}~{first}')
        settings_path.write_text(json.dumps(case['settings']))
        shutil.rmtree(no_git, ignore_errors=True)
        no_git.mkdir(parents=True)
        os.symlink(shutil.which('node'), no_git / 'node')
        outputs = []
        for position, side in enumerate((first, 'rust' if first == 'legacy' else 'legacy')):
            env = {'HOME': str(home), 'PATH': os.environ['PATH'] if position == 0 else str(no_git), 'LANG': 'C.UTF-8', 'TZ': 'UTC', 'CCSTATUSLINE_WIDTH': '200',
                   'HTTPS_PROXY': DEAD_PROXY}
            env.update(api_environment(case.get('shared_env', ({}, {}))[position]))
            if side == 'legacy':
                env['FAKE_NOW_MS'] = str(now_ms)
                command = [shutil.which('node'), '-r', str(PRELOAD), str(LEGACY), '--config', str(settings_path)]
            else:
                env.update({'CCSTATUSLINE_RS_NOW_MS': str(now_ms), 'CCSTATUSLINE_RS_NO_DELEGATE': '1'})
                command = [str(RUST), '--config', str(settings_path)]
            outputs.append(run(command, env, payload, home))
        outcomes[first] = outputs
    for first, (cold, warm) in outcomes.items():
        if cold[:2] != warm[:2] or not cold[1]:
            return {'name': case['name'], 'status': 'MISMATCH', 'legacy': repr((first + ' first, cold', cold[:2])), 'rust': repr(('other side, cache only', warm[:2])), 'rust_stderr': warm[2], 'legacy_stderr': cold[2], 'work': str(work)}
    shutil.rmtree(work, ignore_errors=True)
    return {'name': case['name'], 'status': 'pass', 'output': outcomes['legacy'][0][1].decode('utf-8', 'replace'), 'exit': 0}


def run_case(index_and_case):
    index, case = index_and_case
    if case.get('shared_cache'):
        return run_shared_cache_case(index, case)
    work = WORK / f'{index:05d}'
    raw_payload = case['payload'] if isinstance(case['payload'], bytes) else json.dumps(case['payload']).encode()
    results = {}
    for side in ('legacy', 'rust'):
        # Both sides get a home of the same name, in turn, so paths under it print alike.
        home = work / 'home'
        payload = raw_payload.replace(b'__HOME__', str(home).encode())
        write_home(home, case, f'{index}~{side}')
        settings_path = home / 'settings.json'
        settings = case['settings']
        settings_path.write_text(settings if isinstance(settings, str) else json.dumps(settings))
        meminfo = home / 'meminfo'
        total_kb, available_kb = case.get('memory_kb', (64_000_000, 16_000_000))
        meminfo.write_text(f'MemTotal:       {total_kb} kB\nMemFree:        1000 kB\nMemAvailable:   {available_kb} kB\n')
        env = {
            'HOME': str(home),
            'PATH': os.environ['PATH'],
            'LANG': 'C.UTF-8',
            'TZ': case.get('tz', 'UTC'),
            # No case may reach the network: the usage API is behind a dead local proxy.
            'HTTPS_PROXY': DEAD_PROXY,
            'https_proxy': DEAD_PROXY,
        }
        env.update(api_environment({name: value.replace('__HOME__', str(home)) for name, value in case.get('env', {}).items()}))
        cwd = Path(case['cwd']) if case.get('cwd') else home
        if side == 'legacy':
            env.update({'FAKE_NOW_MS': str(case['now_ms']), 'FAKE_MEM_TOTAL': str(total_kb * 1024), 'FAKE_MEM_FREE': str(available_kb * 1024)})
            command = ['node', '-r', str(PRELOAD), str(LEGACY), '--config', str(settings_path)]
        else:
            env.update({'CCSTATUSLINE_RS_NOW_MS': str(case['now_ms']), 'CCSTATUSLINE_RS_MEMINFO': str(meminfo), 'CCSTATUSLINE_RS_NO_DELEGATE': '1'})
            command = [str(RUST), '--config', str(settings_path)]
        results[side] = run(command, env, payload, cwd)
    legacy, rust = results['legacy'], results['rust']
    if rust[0] == DECLINED_EXIT_CODE:
        return {'name': case['name'], 'status': 'declined', 'reason': rust[2].strip()}
    if _api is not None and api().requests_of(f'{index}~legacy') != api().requests_of(f'{index}~rust'):
        asked = {side: json.dumps(api().requests_of(f'{index}~{side}')) for side in ('legacy', 'rust')}
        return {'name': case['name'], 'status': 'MISMATCH', 'legacy': 'asked ' + asked['legacy'], 'rust': 'asked ' + asked['rust'], 'rust_stderr': rust[2], 'legacy_stderr': legacy[2], 'work': str(work)}
    if legacy[0] == rust[0] and legacy[1] == rust[1]:
        shutil.rmtree(work, ignore_errors=True)
        return {'name': case['name'], 'status': 'pass', 'output': legacy[1].decode('utf-8', 'replace'), 'exit': legacy[0]}
    return {'name': case['name'], 'status': 'MISMATCH', 'legacy': repr(legacy[:2]), 'rust': repr(rust[:2]), 'rust_stderr': rust[2], 'legacy_stderr': legacy[2], 'work': str(work)}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--filter', default='')
    parser.add_argument('--jobs', type=int, default=8)
    parser.add_argument('--show-declined', action='store_true')
    parser.add_argument('--json', default='')
    parser.add_argument('--dump', action='store_true', help='print the agreed output of passing cases')
    arguments = parser.parse_args()

    cases = [case for case in case_definitions.all_cases() if arguments.filter in case['name']]
    WORK.mkdir(parents=True, exist_ok=True)
    with ThreadPoolExecutor(max_workers=arguments.jobs) as pool:
        results = list(pool.map(run_case, enumerate(cases)))

    counts = {'pass': 0, 'declined': 0, 'MISMATCH': 0}
    declined_reasons = {}
    blank = sum(1 for result in results if result['status'] == 'pass' and not result['output'])
    failed = sum(1 for result in results if result['status'] == 'pass' and result['exit'] != 0)
    for result in results:
        counts[result['status']] += 1
        if arguments.dump and result['status'] == 'pass':
            print(f"{result['name']}: {result['output']!r}")
        if result['status'] == 'MISMATCH':
            print(f"MISMATCH {result['name']}\n  legacy: {result['legacy']}\n  rust:   {result['rust']}\n  stderr: {result['rust_stderr'].strip()} | {result['legacy_stderr'].strip()[:200]}")
        elif result['status'] == 'declined':
            declined_reasons[result['reason']] = declined_reasons.get(result['reason'], 0) + 1
            if arguments.show_declined:
                print(f"declined {result['name']}: {result['reason']}")
    print('reference: ccstatusline 2.2.34 on node', subprocess.run(['node', '--version'], capture_output=True, text=True).stdout.strip())
    print(f"cases={len(results)} pass={counts['pass']} declined={counts['declined']} mismatch={counts['MISMATCH']} (passing with blank output: {blank}, with non-zero exit: {failed})")
    for reason, count in sorted(declined_reasons.items(), key=lambda entry: -entry[1])[:15]:
        print(f'  declined x{count}: {reason}')
    if arguments.json:
        Path(arguments.json).write_text(json.dumps({'counts': counts, 'total': len(results), 'declined_reasons': declined_reasons}, indent=2))
    return 1 if counts['MISMATCH'] else 0


if __name__ == '__main__':
    sys.exit(main())
