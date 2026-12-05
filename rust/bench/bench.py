#!/usr/bin/env python3
"""Times one status line render per implementation on the same input: this
machine's ccstatusline settings, a real repository and a real transcript, in
an isolated home so nothing touches live caches.

    python3 bench/bench.py <settings.json> <cwd> <transcript.jsonl> [--runs N] [--binary LABEL=PATH ...]

Prints, per implementation, the median wall time (ms), median CPU time (ms,
user+system, children included) and peak resident memory (MB).
"""
import argparse
import hashlib
import json
import os
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / 'parity'))
import cases  # noqa: E402

LEGACY = ROOT / 'legacy-dist' / 'package' / 'dist' / 'ccstatusline.js'


def measure(command, env, payload, cwd):
    started = time.perf_counter()
    process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env, cwd=cwd)
    process.stdin.write(payload)
    process.stdin.close()
    output = process.stdout.read()
    _, status, usage = os.wait4(process.pid, 0)
    wall_ms = (time.perf_counter() - started) * 1000
    return wall_ms, (usage.ru_utime + usage.ru_stime) * 1000, usage.ru_maxrss / 1024, status, output


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument('settings')
    parser.add_argument('cwd')
    parser.add_argument('transcript')
    parser.add_argument('--runs', type=int, default=15)
    parser.add_argument('--binary', action='append', default=[])
    parser.add_argument('--json', default='')
    parser.add_argument('--cold-git', action='store_true', help="clear the shared git cache before every run, as when renders are further apart than its lifetime")
    arguments = parser.parse_args()

    home = ROOT / 'bench' / '.work' / 'home'
    shutil.rmtree(home, ignore_errors=True)
    home.mkdir(parents=True)
    settings = home / 'settings.json'
    shutil.copyfile(arguments.settings, settings)
    # An idle session reads the shared usage cache; give it a fresh one so no implementation needs the usage API.
    cache = home / '.cache' / 'ccstatusline' / ('usage-' + hashlib.sha256(str(home / '.claude').encode()).hexdigest()[:16] + '.json')
    cache.parent.mkdir(parents=True)
    reset = time.strftime('%Y-%m-%dT%H:%M:%S.000000+00:00', time.gmtime(time.time() + 9000))
    cache.write_text(json.dumps({'sessionUsage': 25, 'sessionResetAt': reset, 'weeklyUsage': 11, 'weeklyResetAt': time.strftime('%Y-%m-%dT%H:%M:%S.000000+00:00', time.gmtime(time.time() + 250_000))}))
    payload = json.dumps({
        'session_id': 'bench', 'transcript_path': arguments.transcript, 'cwd': arguments.cwd, 'model': {'id': 'claude-fable-5-2', 'display_name': 'Fable 5.2'},
        'workspace': {'current_dir': arguments.cwd, 'project_dir': arguments.cwd}, 'version': '2.1.300', 'effort': {'level': 'high'}, 'cost': {'total_duration_ms': 4_215_000},
        'context_window': {'context_window_size': 1_000_000, 'current_usage': cases.usage(38, 900, 180_000, 4_000)},
        **{'rate_limits': {'five_hour': {'used_percentage': 25, 'resets_at': int(time.time()) + 9000}, 'seven_day': {'used_percentage': 11, 'resets_at': int(time.time()) + 250_000}}},
    }).encode()
    meminfo = home / 'meminfo'
    meminfo.write_text('MemTotal:       64000000 kB\nMemAvailable:   16000000 kB\n')
    now_ms = str(int(time.time() * 1000))
    env = {'HOME': str(home), 'PATH': os.environ['PATH'], 'LANG': 'C.UTF-8', 'CCSTATUSLINE_WIDTH': '160', 'HTTPS_PROXY': 'http://127.0.0.1:9', 'CCSTATUSLINE_RS_NO_DELEGATE': '1',
           'FAKE_NOW_MS': now_ms, 'CCSTATUSLINE_RS_NOW_MS': now_ms, 'FAKE_MEM_TOTAL': str(64000000 * 1024), 'FAKE_MEM_FREE': str(16000000 * 1024), 'CCSTATUSLINE_RS_MEMINFO': str(meminfo)}
    implementations = [('legacy', ['node', '-r', str(ROOT / 'parity' / 'fake-time.cjs'), str(LEGACY), '--config', str(settings)])]
    for entry in arguments.binary:
        label, path = entry.split('=', 1)
        implementations.append((label, [str(Path(path).resolve()), '--config', str(settings)]))

    results = {}
    reference_output = None
    for label, command in implementations:
        measure(command, env, payload, home)  # warm the page cache and git index
        samples = []
        for _ in range(arguments.runs):
            if arguments.cold_git:
                shutil.rmtree(home / '.cache' / 'ccstatusline' / 'git-cache', ignore_errors=True)
            samples.append(measure(command, env, payload, home))
        status, output = samples[-1][3], samples[-1][4]
        reference_output = reference_output if reference_output is not None else output
        results[label] = {
            'wall_ms': round(statistics.median(sample[0] for sample in samples), 2),
            'cpu_ms': round(statistics.median(sample[1] for sample in samples), 2),
            'peak_rss_mb': round(max(sample[2] for sample in samples), 1),
            'exit': os.waitstatus_to_exitcode(status),
            'same_output_as_legacy': output == reference_output,
        }
        print(f"{label:12} wall {results[label]['wall_ms']:8.2f} ms   cpu {results[label]['cpu_ms']:8.2f} ms   peak {results[label]['peak_rss_mb']:7.1f} MB   exit {results[label]['exit']}   same output: {results[label]['same_output_as_legacy']}")
        if output != reference_output:
            print('  legacy:', repr(reference_output.decode('utf-8', 'replace')).replace('\\xa0', ' '))
            print('  this:  ', repr(output.decode('utf-8', 'replace')).replace('\\xa0', ' '))
    if arguments.json:
        Path(arguments.json).write_text(json.dumps(results, indent=2))
    return 0


if __name__ == '__main__':
    sys.exit(main())
