#!/usr/bin/env python3
"""A/B the two implementations' transcript handling on every transcript under
a directory: token totals, compaction counts, context length and session
duration, with nothing in the payload to fall back on.

    python3 parity/transcripts_ab.py <directory of .jsonl files> [--jobs N]
"""
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import cases
import parity

TOKENS = [cases.item('tokens-input'), cases.sep(), cases.item('tokens-cached'), cases.sep(), cases.item('tokens-output'), cases.sep(), cases.item('tokens-total'), cases.sep(),
          cases.item('compaction-counter', metadata={'showTriggers': 'true', 'showReclaimed': 'true'}), cases.sep(), cases.item('context-bar'), cases.flex(), cases.item('thinking-effort')]
WITH_CLOCK = TOKENS + [cases.sep(), cases.item('session-clock')]


def main() -> int:
    root = Path(sys.argv[1])
    jobs = int(sys.argv[sys.argv.index('--jobs') + 1]) if '--jobs' in sys.argv else 6
    transcripts = sorted(root.rglob('*.jsonl'))
    work = []
    for index, transcript in enumerate(transcripts):
        for name, line in (('selective', TOKENS), ('every-line', WITH_CLOCK)):
            work.append((20000 + len(work), {'name': f'{name}/{index}', 'settings': {'version': 4, 'lines': [line]}, 'payload': {'session_id': 'ab', 'transcript_path': str(transcript)},
                                             'now_ms': cases.NOW_MS, 'env': {'CCSTATUSLINE_WIDTH': '200'}}))
    with ThreadPoolExecutor(max_workers=jobs) as pool:
        results = list(pool.map(parity.run_case, work))
    counts, reasons = {}, {}
    for result in results:
        counts[result['status']] = counts.get(result['status'], 0) + 1
        if result['status'] == 'MISMATCH':
            print('MISMATCH', result['name'], '\n ', result['legacy'][:400], '\n ', result['rust'][:400])
        elif result['status'] == 'declined':
            reasons[result['reason']] = reasons.get(result['reason'], 0) + 1
    print(f'transcripts={len(transcripts)} renders={len(results)} {counts} {reasons}')
    return 1 if counts.get('MISMATCH') else 0


if __name__ == '__main__':
    sys.exit(main())
