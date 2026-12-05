#!/usr/bin/env python3
"""A/B the two implementations on this machine's real ccstatusline settings,
against real transcripts and a real repository, in an isolated home.

    python3 parity/local_ab.py <settings.json> <cwd> <transcript.jsonl>...
"""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import cases
import parity


def main() -> int:
    settings = json.loads(Path(sys.argv[1]).read_text())
    cwd = sys.argv[2]
    results = []
    for index, transcript in enumerate(sys.argv[3:]):
        base = {'session_id': f'local-{index}', 'transcript_path': transcript, 'cwd': cwd, 'model': {'id': 'claude-fable-5-2', 'display_name': 'Fable 5.2'},
                'workspace': {'current_dir': cwd, 'project_dir': cwd}, 'version': '2.1.300', 'effort': {'level': 'high'},
                'cost': {'total_duration_ms': 4_215_000}, 'context_window': {'context_window_size': 1_000_000, 'current_usage': cases.usage(38, 900, 180_000, 4_000)}}
        variants = {
            'no-limits': {},
            'limits': cases.limits(25, 9000, 11, 250_000),
        }
        fresh = cases.cache_file(30, sessionUsage=40, sessionResetAt=cases.iso(9000), weeklyUsage=30, weeklyResetAt=cases.iso(250_000))
        for name, extra in variants.items():
            for cache_name, files in (('no-cache', {}), ('fresh-cache', fresh)):
                for width in ('100', '160', '220'):
                    results.append(parity.run_case((9000 + len(results), {
                        'name': f'local/{Path(transcript).stem[:8]}/{name}/{cache_name}/w{width}', 'settings': settings, 'payload': {**base, **extra},
                        'now_ms': cases.NOW_MS, 'env': {'CCSTATUSLINE_WIDTH': width}, 'files': files})))
    counts = {}
    for result in results:
        counts[result['status']] = counts.get(result['status'], 0) + 1
        if result['status'] == 'MISMATCH':
            print('MISMATCH', result['name'], '\n ', result['legacy'], '\n ', result['rust'])
        elif result['status'] == 'declined':
            print('declined', result['name'], result['reason'])
    print(counts)
    return 1 if counts.get('MISMATCH') else 0


if __name__ == '__main__':
    sys.exit(main())
