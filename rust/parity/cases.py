"""Parity cases: each is a settings file, a status payload and the machine
state both implementations render against. Cases are generated as small
matrices so every option is exercised alone and in combination."""
import itertools
import os
import json

NOW_MS = 1_796_240_000_000  # 2026-12-02T19:33:20Z


def item(kind, **options):
    return {'id': options.pop('id', kind), 'type': kind, **options}


def text(value, **options):
    return item('custom-text', customText=value, **options)


def sep(**options):
    return item('separator', **options)


def flex():
    return item('flex-separator')


def case(name, lines, payload=None, width='80', settings=None, **extra):
    env = dict(extra.pop('env', {}))
    if width is not None:
        env['CCSTATUSLINE_WIDTH'] = width
    return {
        'name': name,
        'settings': {'version': 4, 'lines': lines, **(settings or {})},
        'payload': {'session_id': 'sess-1', **(payload or {})},
        'now_ms': extra.pop('now_ms', NOW_MS),
        'env': env,
        **extra,
    }


def no_terminal(name, lines, **extra):
    """A case where both implementations find a cached "no terminal" result."""
    files = {'.cache/ccstatusline/terminal-width.json': {'version': 1, 'entries': {'sess-1': {'width': None, 'createdAt': NOW_MS - 1000}}}}
    return case(name, lines, width=None, files=files, **extra)


def layout_cases():
    cases = []
    a, b, c = text('alpha'), text('beta', color='cyan'), text('gamma', color='red', bold=True)
    for level in (0, 1, 2, 3):
        base = {'colorLevel': level}
        cases.append(case(f'layout/level{level}/basic', [[a, sep(), b, flex(), c]], settings=base))
        cases.append(case(f'layout/level{level}/colors', [[
            text('x', color='brightBlack'), text('y', color='ansi256:208'), text('z', color='hex:ff8800'),
            text('bg', backgroundColor='bgBlue'), text('bg2', color='white', backgroundColor='ansi256:52'),
            text('bg3', backgroundColor='hex:102030'), text('dim', dim=True), text('a (b) c', dim='parens'),
            text('(p) q', dim='parens', bold=True), text('fgname', backgroundColor='red'), text('bright', backgroundColor='bgBrightYellow')]], settings=base))
        cases.append(case(f'layout/level{level}/padding', [[a, sep(), b, flex(), text('p', backgroundColor='bgRed')]], settings={**base, 'defaultPadding': ' '}))
        cases.append(no_terminal(f'layout/level{level}/no-terminal', [[a, sep(character=' '), flex(), b, sep(), c]], settings=base))
        for override in ({'overrideForegroundColor': 'green'}, {'overrideBackgroundColor': 'bgMagenta'}, {'globalBold': True},
                         {'overrideForegroundColor': 'none', 'overrideBackgroundColor': ''}, {'inheritSeparatorColors': True},
                         {'overrideForegroundColor': 'hex:00ff00', 'defaultPadding': ' ', 'defaultSeparator': '|'}):
            tag = '+'.join(sorted(override))
            cases.append(case(f'layout/level{level}/override/{tag}', [[a, sep(), b, sep(color='yellow'), c, flex(), text('end', backgroundColor='bgCyan')]], settings={**base, **override}))

    for character in ('|', ' ', ',', '-', '::', '', '/'):
        cases.append(case(f'layout/separator/{character!r}', [[a, sep(character=character), b, sep(character=character, color='magenta', bold=True), c]]))
        cases.append(case(f'layout/default-separator/{character!r}', [[a, b, flex(), c, sep(), text('z')]], settings={'defaultSeparator': character}))
        cases.append(case(f'layout/default-separator-inherit/{character!r}', [[a, b, sep(), c, text('m', merge=True), text('n')]], settings={'defaultSeparator': character, 'inheritSeparatorColors': True}))

    empty = text('')
    arrangements = {
        'leading-sep': [sep(), a, sep(), b],
        'trailing-sep': [a, sep(), b, sep(), sep()],
        'empty-middle': [a, sep(), empty, sep(), b],
        'empty-middle-spacing': [a, sep(character=' '), empty, sep(), b],
        'empty-middle-spacing2': [a, sep(), empty, sep(character=' '), b],
        'double-sep': [a, sep(), sep(character='-'), b],
        'empty-first': [empty, sep(), a, sep(), b],
        'all-empty': [empty, sep(), empty],
        'flex-edges': [flex(), a, flex(), b, flex()],
        'flex-sep': [a, sep(), flex(), sep(), b],
        'flex-spacing': [a, sep(character=' '), flex(), sep(character=' '), b],
        'two-flex': [a, flex(), b, flex(), c],
        'three-flex-odd': [a, flex(), b, flex(), c, flex(), text('dd')],
        'merge': [text('(', merge=True), b, text(')'), sep(), c],
        'merge-no-padding': [text('(', merge='no-padding'), text('mid', merge='no-padding'), text(')'), sep(), c],
        'merge-empty-target': [text('icon', merge=True), empty, sep(), c],
        'merge-hidden-target': [text('icon', merge=True, metadata={'hide': 'merge-target-hidden'}), empty, sep(), c],
        'merge-hidden-target-back': [empty, text('icon', metadata={'hide': 'merge-target-hidden'}), sep(), c],
        'merge-hidden-chain': [text('i', merge=True, metadata={'hide': 'merge-target-hidden'}), text('', merge=True), text('j', metadata={'hide': 'merge-target-hidden'}), sep(), c],
        'merge-chain-empty': [a, text('m', merge=True), text('', merge=True), text('', merge=False), sep(), b],
        'merge-across-empty': [text('m', merge=True), text('', merge=True), b, sep(), c],
        'merge-then-sep': [a, text('m', merge=True), empty, sep(), b],
        'only-seps': [sep(), sep()],
        'only-flex': [flex()],
        'spaces-only': [text('   ')],
    }
    for name, line in arrangements.items():
        for padding, default_separator in itertools.product((None, ' ', '  '), (None, '|')):
            settings = {}
            if padding is not None:
                settings['defaultPadding'] = padding
            if default_separator is not None:
                settings['defaultSeparator'] = default_separator
            cases.append(case(f'layout/arrange/{name}/pad={padding!r}/sep={default_separator!r}', [line, [a]], settings=settings))
            cases.append(no_terminal(f'layout/arrange-no-terminal/{name}/pad={padding!r}/sep={default_separator!r}', [line], settings=settings))
    for side in ('left', 'right', 'both'):
        cases.append(case(f'layout/padding-side/{side}', [[a, sep(), text('b', backgroundColor='bgRed'), text('m', merge='no-padding'), c]], settings={'defaultPadding': ' ', 'defaultPaddingSide': side}))

    long_line = [text('The quick brown fox', color='green'), sep(), text('jumps over', bold=True), flex(), text('the lazy dog', backgroundColor='bgBlue')]
    for width in list(range(1, 14)) + [20, 30, 40, 45, 46, 47, 48, 49, 50, 60, 200]:
        cases.append(case(f'layout/width/{width}', [long_line, [text('short')]], width=str(width)))
    cases.append(case('layout/width/columns-env', [long_line], width=None, env={'COLUMNS': '70'}))
    cases.append(case('layout/width/override-beats-columns', [long_line], width='50', env={'COLUMNS': '70'}))
    cases.append(case('layout/width/bad-override', [long_line], width='abc', env={'COLUMNS': '33'}))
    cases.append(case('layout/minimalist', [[item('model'), sep(), item('claude-session-id')]], payload={'model': 'opus'}, settings={'minimalistMode': True}))
    cases.append(case('layout/empty-lines', [[], [a], [], [text('')], [b]]))
    return cases


def widget_cases():
    cases = []
    models = ['opus', {'display_name': 'Fable 5.2'}, {'display_name': 'Opus 4.1 (1M context)'}, {'id': 'claude-x'}, {'display_name': '', 'id': 'claude-x'}, {'display_name': 'A (b) c'}, {}, 'Weird  (x) (y)']
    for index, model in enumerate(models):
        for options in ({}, {'rawValue': True}, {'metadata': {'label': 'M:'}}):
            cases.append(case(f'widget/model/{index}/{sorted(options)}', [[item('model', **options)]], payload={'model': model}))
    cases.append(case('widget/model/absent', [[item('model'), sep(), text('after')]]))
    for options in ({}, {'rawValue': True}, {'metadata': {'label': ''}}, {'color': 'yellow', 'metadata': {'hideNoGit': 'false'}}):
        cases.append(case(f'widget/session-id/{sorted(options)}', [[item('claude-session-id', **options)]], payload={'session_id': '3f1c2a9e-7b4d-4c6a-8e21-5d0f9a6b7c13'}))
    cases.append(case('widget/session-id/empty', [[item('claude-session-id')]], payload={'session_id': ''}))

    paths = ['/', '/srv', '/srv/app', '/home/user/work/WebApp', '/var/.hidden/lib/app', '/a/b/c/d/e/f', '/srv/my app/x#y', '/srv//double//slash', '/trailing/slash/', '']
    variants = [
        {}, {'rawValue': True}, {'metadata': {'fishStyle': 'true'}}, {'rawValue': True, 'metadata': {'fishStyle': 'true'}},
        {'metadata': {'abbreviateHome': 'true'}}, {'metadata': {'segments': '2'}}, {'metadata': {'segments': '1', 'abbreviateHome': 'true'}},
        {'metadata': {'segments': '0'}}, {'metadata': {'segments': 'abc'}}, {'metadata': {'linkTo': 'file'}}, {'metadata': {'linkTo': 'vscode', 'fishStyle': 'true'}},
        {'metadata': {'linkTo': 'zed'}}, {'metadata': {'linkTo': 'cursor'}}, {'metadata': {'linkTo': 'nope'}}, {'character': '>'}, {'character': ''},
        {'metadata': {'label': 'dir '}},
    ]
    for (path_index, path), (variant_index, variant) in itertools.product(enumerate(paths), enumerate(variants)):
        cases.append(case(f'widget/cwd/{path_index}/{variant_index}', [[item('current-working-dir', **variant), flex(), text('end')]], payload={'cwd': path}, width='60'))
    cases.append(case('widget/cwd/home-itself', [[item('current-working-dir', metadata={'fishStyle': 'true'})]], payload={'cwd': '__HOME__'}))
    cases.append(case('widget/cwd/under-home', [[item('current-working-dir', metadata={'fishStyle': 'true'}), sep(), item('current-working-dir', id='b', metadata={'abbreviateHome': 'true', 'segments': '1'})]], payload={'cwd': '__HOME__/work/WebApp'}))
    cases.append(case('widget/cwd/link-truncated', [[item('current-working-dir', metadata={'linkTo': 'file'})]], payload={'cwd': '/a/very/long/path/that/will/not/fit'}, width='20'))

    memory = [(64_000_000, 16_000_000), (16_384_000, 8_192_000), (1_048_576, 524_288), (1_048_576, 1_047_552), (2_000, 500), (1_073_217_536 // 1024, 0),
              (65_536_000, 65_535_000), (1_048_000, 0), (1_047_500, 0), (1_024, 1_023), (33_554_432, 16_724_582), (131_072_000, 3_355_443)]
    for index, memory_kb in enumerate(memory):
        for options in ({}, {'rawValue': True}):
            cases.append(case(f'widget/memory/{index}/{sorted(options)}', [[item('free-memory', **options)]], memory_kb=memory_kb))
    return cases


def ts(seconds):
    """An ISO timestamp `seconds` after a fixed base."""
    base = 1_796_230_000 + seconds
    import datetime
    return datetime.datetime.fromtimestamp(base, datetime.timezone.utc).strftime('%Y-%m-%dT%H:%M:%S.') + '%03dZ' % (seconds % 1000)


def assistant(seconds, message_id, usage, stop='end_turn', **extra):
    message = {'id': message_id, 'model': 'claude-fable-5-2', 'role': 'assistant', 'content': [{'type': 'text', 'text': 'x' * 40}], 'usage': usage}
    if stop != 'ABSENT':
        message['stop_reason'] = stop
    return {'type': 'assistant', 'timestamp': ts(seconds), 'message': message, **extra}


def usage(i=0, o=0, cr=0, cc=0):
    return {'input_tokens': i, 'output_tokens': o, 'cache_read_input_tokens': cr, 'cache_creation_input_tokens': cc}


def user(seconds, content='hello'):
    return {'type': 'user', 'timestamp': ts(seconds), 'message': {'role': 'user', 'content': content}}


def boundary(seconds, trigger=None, pre=None, post=None, **extra):
    meta = {key: value for key, value in (('trigger', trigger), ('preTokens', pre), ('postTokens', post)) if value is not None}
    record = {'type': 'system', 'subtype': 'compact_boundary', 'timestamp': ts(seconds), **extra}
    if meta:
        record['compactMetadata'] = meta
    return record


def jsonl(records, newline='\n', trailing=True):
    lines = [record if isinstance(record, str) else json.dumps(record) for record in records]
    return newline.join(lines) + (newline if trailing else '')


TRANSCRIPTS = {
    'empty': '',
    'simple': jsonl([user(0), assistant(5, 'm1', usage(1200, 300, 5000, 800)), user(60), assistant(70, 'm2', usage(40, 2500, 7000, 100))]),
    'big-numbers': jsonl([assistant(5, 'm1', usage(999_949, 999_950, 1_000_000, 534_000)), assistant(9, 'm2', usage(1, 0, 12_345_678, 0))]),
    'streaming': jsonl([user(0), assistant(1, 'm1', usage(100, 1, 5000, 0), stop=None), assistant(2, 'm1', usage(100, 40, 5000, 0), stop=None),
                        assistant(3, 'm1', usage(100, 90, 5000, 0), stop='tool_use'), assistant(4, 'm2', usage(10, 5, 6000, 10), stop=None), assistant(5, 'm2', usage(10, 80, 6000, 10), stop='end_turn')]),
    'in-flight': jsonl([assistant(1, 'm1', usage(100, 50, 5000, 0)), assistant(4, 'm2', usage(10, 5, 6000, 10), stop=None)]),
    'in-flight-repeat': jsonl([assistant(1, 'm1', usage(100, 50, 5000, 0)), assistant(4, 'm2', usage(10, 5, 6000, 10), stop=None), assistant(5, 'm2', usage(10, 9, 6000, 10), stop=None)]),
    'no-stop-field': jsonl([assistant(1, 'm1', usage(100, 50, 5000, 0), stop='ABSENT'), assistant(2, 'm1', usage(100, 70, 5000, 0), stop='ABSENT'), assistant(3, 'm2', usage(7, 8, 9, 10), stop='ABSENT')]),
    'stop-field-appears-late': jsonl([assistant(1, 'm1', usage(100, 50, 5000, 0), stop='ABSENT'), assistant(2, 'm2', usage(1, 2, 3, 4)), assistant(3, 'm3', usage(5, 6, 7, 8), stop='')]),
    'sidechain': jsonl([assistant(1, 'm1', usage(100, 50, 5000, 0)), assistant(9, 's1', usage(900, 900, 900, 900), isSidechain=True), assistant(10, 'e1', usage(1, 1, 1, 1), isApiErrorMessage=True),
                        assistant(11, 'e2', usage(2, 2, 2, 2), isApiErrorMessage='yes'), assistant(12, 'e3', usage(3, 3, 3, 3), isSidechain='true')]),
    'out-of-order': jsonl([assistant(50, 'm1', usage(100, 50, 5000, 0)), assistant(10, 'm2', usage(1, 1, 1, 1)), assistant(50, 'm3', usage(9, 9, 9, 9))]),
    'compaction': jsonl([assistant(1, 'm1', usage(100, 50, 150_000, 0)), boundary(2, 'auto', 180_000, 30_000), assistant(3, 'm2', usage(50, 20, 28_000, 2000)),
                         boundary(4, 'manual', 90_000, 20_000), boundary(5), boundary(6, 'weird', 10, 50), boundary(7, 'auto', 5, 1, isSidechain=True)]),
    'compaction-last': jsonl([assistant(1, 'm1', usage(100, 50, 150_000, 0)), boundary(2, 'auto', 180_000, 31_234)]),
    'compaction-last-no-post': jsonl([assistant(1, 'm1', usage(100, 50, 150_000, 0)), boundary(2, 'auto')]),
    'compaction-with-usage': jsonl([assistant(1, 'm1', usage(100, 50, 150_000, 0)), {**boundary(2, 'auto', 180_000, 30_000), 'message': {'id': 'b1', 'stop_reason': 'end_turn', 'usage': usage(5, 5, 5, 5)}}, assistant(1, 'm2', usage(7, 7, 7, 7))]),
    'compaction-then-inflight': jsonl([assistant(1, 'm1', usage(100, 50, 150_000, 0)), boundary(2, 'auto', 180_000, 30_000), assistant(3, 'm2', usage(50, 20, 28_000, 2000), stop=None)]),
    'odd-shapes': jsonl(['5', 'null', '"text"', '[1,2,{"message":{"usage":{"input_tokens":9}}}]', '{}', '{"message":5}', '{"message":{"usage":5}}', '{"message":{"usage":0}}', '{"message":{"usage":""}}',
                         '{"message":{"usage":"x","stop_reason":"s"}}', '{"message":{"usage":[]}}', '{"message":{"usage":{}}}', '{"message":{"usage":{"input_tokens":-5,"output_tokens":"7","cache_read_input_tokens":2.5}},"timestamp":"' + ts(1) + '"}',
                         '{"message":{"id":"","usage":{"input_tokens":3},"stop_reason":"x"}}', '{"message":{"id":7,"usage":{"input_tokens":4},"stop_reason":"x"}}', '{"message":{"usage":{"input_tokens":1},"usage":{"input_tokens":50},"stop_reason":"x"}}',
                         '{"type":"system","subtype":"compact_boundary","compactMetadata":"x"}', '{"type":"system","subtype":"compact_boundary","compactMetadata":{"preTokens":"9","postTokens":3}}', '']),
    'garbage-line': jsonl([assistant(1, 'm1', usage(100, 50, 5000, 0)), 'not json at all "usage"']),
    'crlf-bom': chr(0xFEFF) + jsonl([assistant(1, 'm1', usage(100, 50, 5000, 0)), assistant(2, 'm2', usage(1, 2, 3, 4))], newline='\r\n'),
    'blank-lines': '\n\n' + jsonl([assistant(1, 'm1', usage(100, 50, 5000, 0))]) + '\n\n' + jsonl([assistant(2, 'm2', usage(1, 2, 3, 4))], trailing=False),
    'truncated-tail': jsonl([assistant(1, 'm1', usage(100, 50, 5000, 0))]) + json.dumps(assistant(2, 'm2', usage(1, 2, 3, 4)))[:150],
    'no-timestamps': jsonl([{'type': 'assistant', 'message': {'id': 'm1', 'stop_reason': 'x', 'usage': usage(11, 22, 33, 44)}}]),
    'effort-change': jsonl([user(0, '<local-command-stdout>Set effort level to high</local-command-stdout>'), assistant(1, 'm1', usage(1, 1, 1, 1))]),
    'effort-mention-in-tool': jsonl([{'type': 'user', 'timestamp': ts(0), 'message': {'content': [{'type': 'tool_result', 'content': '<local-command-stdout>Set effort level to high'}]}}, assistant(1, 'm1', usage(1, 1, 1, 1))]),
}

CONTEXT_PAYLOADS = {
    'none': {},
    'size-only': {'context_window': {'context_window_size': 200_000}},
    'object': {'context_window': {'context_window_size': 200_000, 'total_input_tokens': 51_000, 'total_output_tokens': 4_200, 'current_usage': usage(1000, 9999, 49_000, 2000)}},
    'number': {'context_window': {'context_window_size': 1_000_000, 'current_usage': 420_000, 'total_input_tokens': 0, 'total_output_tokens': 0}},
    'percent': {'context_window': {'context_window_size': 200_000, 'used_percentage': 12.5, 'remaining_percentage': 87.5}},
    'over': {'context_window': {'context_window_size': 200_000, 'current_usage': 250_000}},
    'tiny': {'context_window': {'context_window_size': 200_000, 'current_usage': 999}},
    'half': {'context_window': {'context_window_size': 200_000, 'current_usage': usage(0, 0, 100_500, 0)}},
    'nulls': {'context_window': {'context_window_size': None, 'current_usage': None, 'used_percentage': None}},
    'zero-size': {'context_window': {'context_window_size': 0, 'current_usage': 5}},
    'null-window': {'context_window': None},
    'with-model': {'model': {'id': 'claude-fable-5-2', 'display_name': 'Fable 5.2'}, 'context_window': {'context_window_size': 200_000, 'current_usage': 50_000}},
}


def transcript_cases():
    cases = []
    token_line = [item('tokens-input'), sep(), item('tokens-cached', rawValue=True), sep(character=','), item('tokens-output'), sep(), item('tokens-total'), sep(),
                  item('compaction-counter'), sep(), item('context-bar', metadata={'display': 'slider'}), flex(), item('tokens-output', id='hz', metadata={'hide': 'zero'})]
    for name, content in TRANSCRIPTS.items():
        files = {f'transcripts/{name}.jsonl': {'content': content}}
        payload = {'transcript_path': f'__HOME__/transcripts/{name}.jsonl'}
        cases.append(case(f'transcript/{name}/tokens', [token_line], payload=payload, files=files, width='160'))
        cases.append(case(f'transcript/{name}/tokens+window', [token_line], payload={**payload, **CONTEXT_PAYLOADS['object']}, files=files, width='160'))
        compaction_line = [item('compaction-counter', id=f'c{index}', metadata=metadata) for index, metadata in enumerate([
            {}, {'format': 'text-and-number', 'showTriggers': 'true', 'showReclaimed': 'true'}, {'format': 'number', 'showReclaimed': 'true', 'symbolReclaimed': ''},
            {'showReclaimed': 'true', 'symbolReclaimed': '-'}, {'metric': 'auto'}, {'metric': 'manual'}, {'metric': 'unknown'}, {'metric': 'reclaimed'}, {'metric': 'count', 'hide': 'zero'},
            {'metric': 'reclaimed', 'hide': 'zero'}, {'hide': 'zero', 'format': 'bogus'}])]
        cases.append(case(f'transcript/{name}/compaction', [compaction_line], payload=payload, files=files, width='200', settings={'defaultSeparator': '|'}))
        cases.append(case(f'transcript/{name}/effort', [[item('thinking-effort'), sep(), item('tokens-total')]], payload=payload, files=files))
        cases.append(case(f'transcript/{name}/effort-in-payload', [[item('thinking-effort'), sep(), item('tokens-total')]], payload={**payload, 'effort': {'level': 'high'}}, files=files))
    cases.append(case('transcript/missing-file', [token_line], payload={'transcript_path': '__HOME__/transcripts/nope.jsonl'}, width='160'))
    cases.append(case('transcript/empty-path', [token_line], payload={'transcript_path': ''}, width='160'))
    cases.append(case('transcript/directory-path', [token_line], payload={'transcript_path': '__HOME__'}, width='160'))

    modes = [{}, {'display': 'progress'}, {'display': 'slider'}, {'display': 'slider-only'}, {'display': 'line'}, {'display': 'bogus'}]
    files = {'transcripts/simple.jsonl': {'content': TRANSCRIPTS['simple']}, 'transcripts/compaction-last.jsonl': {'content': TRANSCRIPTS['compaction-last']}}
    for (payload_name, payload), (mode_index, mode) in itertools.product(CONTEXT_PAYLOADS.items(), enumerate(modes)):
        line = [item('context-bar', metadata=mode), sep(), item('context-bar', id='raw', rawValue=True, metadata={**mode, 'label': 'ctx '}), flex(), item('tokens-input'), sep(), item('tokens-output')]
        cases.append(case(f'context/{payload_name}/{mode_index}', [line], payload=payload, width='170'))
        for transcript in ('simple', 'compaction-last'):
            cases.append(case(f'context/{payload_name}/{mode_index}/{transcript}', [line], payload={**payload, 'transcript_path': f'__HOME__/transcripts/{transcript}.jsonl'}, files=files, width='170'))
    return cases


def effort_cases():
    cases = []
    levels = ['low', 'medium', 'high', 'xhigh', 'max', 'HIGH', 'ultra', 'super-max', 'x', '--', '', 'has space', 'a' * 21, None, 'ABSENT', 'NO-OBJECT', 'NULL-OBJECT']
    variants = [{}, {'rawValue': True}, {'metadata': {'brackets': '[]'}}, {'metadata': {'brackets': '()', 'levelColors': 'true'}}, {'metadata': {'levelColors': 'true', 'bracketColor': 'widget', 'brackets': '<>'}},
                {'color': 'brightBlack', 'metadata': {'levelColors': 'true', 'brackets': '{}', 'levelColor.high': 'hex:ff00ff', 'levelColor.low': 'ansi256:33', 'label': 'E:'}},
                {'metadata': {'brackets': 'xx', 'levelColors': 'false'}}, {'bold': True, 'backgroundColor': 'bgBlue', 'metadata': {'levelColors': 'true'}}]
    claude_settings = {'none': None, 'medium': {'effortLevel': 'Medium'}, 'number': {'effortLevel': 5}, 'odd': {'effortLevel': 'turbo-9'}, 'empty': {}}
    for (level_index, level), (variant_index, variant) in itertools.product(enumerate(levels), enumerate(variants)):
        payload = {}
        if level == 'NULL-OBJECT':
            payload['effort'] = None
        elif level == 'NO-OBJECT':
            pass
        elif level == 'ABSENT':
            payload['effort'] = {}
        else:
            payload['effort'] = {'level': level}
        for settings_name, claude in claude_settings.items():
            if settings_name != 'none' and level_index < 13 and level not in ('x', '--', '', 'has space'):
                continue
            files = {'.claude/settings.json': claude} if claude is not None else {}
            for color_level in ((0, 1, 2, 3) if settings_name == 'none' else (2,)):
                cases.append(case(f'effort/{level_index}/{variant_index}/{settings_name}/level{color_level}', [[item('thinking-effort', **variant), sep(), text('after')]], payload=payload, files=files, settings={'colorLevel': color_level}))
    for override in ({'overrideForegroundColor': 'green'}, {'overrideBackgroundColor': 'bgRed'}, {'globalBold': True}):
        cases.append(case(f'effort/override/{sorted(override)}', [[item('thinking-effort', metadata={'levelColors': 'true', 'brackets': '()'}), sep(), text('after')]], payload={'effort': {'level': 'max'}}, settings=override))
    out = '<local-command-stdout>'
    contents = {
        'effort-high': [out + 'Set effort level to high (was medium)</local-command-stdout>'],
        'effort-upper': [out + 'Set effort level to XHIGH</local-command-stdout>'],
        'effort-unknown': [out + 'Set effort level to turbo-2'],
        'effort-too-short': [out + 'Set effort level to low', out + 'Set effort level to x'],
        'effort-dash-boundary': [out + 'Set effort level to max-'],
        'effort-underscore': [out + 'Set effort level to low', out + 'Set effort level to ab_cd'],
        'effort-no-level': [out + 'Set effort level to low', out + 'Set effort level to  high'],
        'effort-styled': ['  \x1b[1m' + out + 'Set effort level \x1b[0mto \x1b[32mmedium\x1b[0m\n'],
        'effort-not-first': ['note: ' + out + 'Set effort level to high'],
        'effort-other-case': [out + 'set effort level to high'],
        'model-with': [out + 'Set model to Opus 5 with max effort</local-command-stdout>'],
        'model-upper': [out + 'Set model to Opus WITH High EFFORT</LOCAL-COMMAND-STDOUT>  '],
        'model-clears': [out + 'Set effort level to high', out + 'Set model to Sonnet</local-command-stdout>'],
        'model-trailing-text': [out + 'Set effort level to high', out + 'Set model to Opus with low effort</local-command-stdout> done'],
        'model-then-effort': [out + 'Set model to Opus with low effort</local-command-stdout>', out + 'Set effort level to medium'],
        'model-two-words': [out + 'Set effort level to high', out + 'Set model to Opus with very high effort</local-command-stdout>'],
        'model-bare': [out + 'Set model to with xhigh effort</local-command-stdout>'],
        'model-multiline': [out + 'Set model to Opus\nand more with medium effort</local-command-stdout>'],
        'list-content': [[{'type': 'text', 'text': out + 'Set effort level to high'}]],
    }
    for name, texts in contents.items():
        records = [user(index * 10, content) for index, content in enumerate(texts)] + [assistant(100, 'm1', usage(5, 6))]
        files = {'transcripts/e.jsonl': jsonl(records), '.claude/settings.json': {'effortLevel': 'medium'}}
        line = [item('thinking-effort'), sep(), item('thinking-effort', id='colors', metadata={'levelColors': 'true', 'brackets': '[]'}), sep(), item('tokens-total'), sep(), item('session-clock')]
        cases.append(case(f'effort/transcript/{name}', [line], payload={'transcript_path': '__HOME__/transcripts/e.jsonl'}, files=files))
        cases.append(case(f'effort/transcript/{name}/payload-wins', [line[:1]], payload={'transcript_path': '__HOME__/transcripts/e.jsonl', 'effort': {'level': 'low'}}, files=files))
        cases.append(case(f'effort/transcript/{name}/no-settings', [line[:1]], payload={'transcript_path': '__HOME__/transcripts/e.jsonl'}, files={'transcripts/e.jsonl': jsonl(records)}))
    cases.append(case('effort/claude-config-dir', [[item('thinking-effort')]], files={'alt/settings.json': {'effortLevel': 'low'}}, env={'CLAUDE_CONFIG_DIR': '__HOME__/alt'}))
    cases.append(case('effort/broken-claude-settings', [[item('thinking-effort')]], files={'.claude/settings.json': {'content': '{broken'}}))
    return cases


REPO = 'git init -q -b main repo && cd repo && printf "one\\ntwo\\nthree\\n" > a.txt && git add a.txt && git commit -q -m first'
GIT_SETUPS = {
    'no-repo': 'mkdir repo',
    'clean': REPO,
    'branch-slash': REPO + ' && git checkout -q -b feature/login-page',
    'branch-deep': REPO + ' && git checkout -q -b fix/np/story/part-2',
    'unstaged': REPO + ' && printf "one\\nTWO\\nthree\\nfour\\nfive\\n" > a.txt',
    'staged': REPO + ' && printf "one\\n" > a.txt && git add a.txt',
    'staged+unstaged': REPO + ' && printf "x\\ny\\n" > b.txt && git add b.txt && printf "one\\ntwo\\n" > a.txt',
    'one-deletion': REPO + ' && printf "one\\ntwo\\n" > a.txt',
    'untracked-only': REPO + ' && echo new > untracked.txt',
    'remote-scp': REPO + ' && git remote add origin git@github.com:Owner/Repo.git',
    'remote-https': REPO + ' && git remote add origin https://github.com/Owner/Repo.git && git checkout -q -b feat/a#b',
    'remote-http-port': REPO + ' && git remote add origin http://gitea.lan:3000/team/sub/repo',
    'remote-ssh-url': REPO + ' && git remote add origin ssh://git@example.com:2222/o/r.git',
    'remote-no-owner': REPO + ' && git remote add origin https://example.com/only',
    'remote-file': REPO + ' && git remote add origin /srv/git/repo.git',
    'remote-odd': REPO + ' && git remote add origin "https://example.com/o/r?x=1"',
    'upstream-equal': REPO + ' && git clone -q --bare . ../up.git && git remote add origin ../up.git && git fetch -q origin && git branch -q --set-upstream-to=origin/main',
    'upstream-ahead': REPO + ' && git clone -q --bare . ../up.git && git remote add origin ../up.git && git fetch -q origin && git branch -q --set-upstream-to=origin/main && git commit -q --allow-empty -m a && git commit -q --allow-empty -m b',
    'upstream-diverged': REPO + ' && git clone -q --bare . ../up.git && git remote add origin ../up.git && git fetch -q origin && git branch -q --set-upstream-to=origin/main && git commit -q --allow-empty -m a && git commit -q --allow-empty -m b && git branch -q side origin/main && git checkout -q side && git commit -q --allow-empty -m c && git push -q origin side:main && git checkout -q main && git fetch -q origin',
    'upstream-behind': REPO + ' && git clone -q --bare . ../up.git && git remote add origin ../up.git && git fetch -q origin && git branch -q --set-upstream-to=origin/main && git checkout -q -b side && git commit -q --allow-empty -m c && git push -q origin side:main && git checkout -q main && git fetch -q origin',
    'detached': REPO + ' && git checkout -q --detach',
    'subdirectory': REPO + ' && mkdir -p sub/deep && echo x > sub/deep/f && git add sub && git commit -q -m sub && echo y >> sub/deep/f',
    'worktree': REPO + ' && git worktree add -q ../wt -b wt-branch && cd ../wt && echo more >> a.txt',
    'filter-config': REPO + ' && git config filter.demo.clean cat && echo x >> a.txt',
    'filter-in-branch-name': REPO + ' && git checkout -q -b wildcard-contains-filter && git config branch.wildcard-contains-filter.remote origin && echo x >> a.txt',
    'filter-global-lfs': REPO + ' && git config --global filter.lfs.clean "git-lfs clean -- %f" && git config branch.main.description "include me" && echo x >> a.txt',
    'empty-repo': 'git init -q -b main repo',
}
GIT_CWD = {'subdirectory': '__HOME__/repo/sub/deep', 'worktree': '__HOME__/wt'}


def git_cases():
    cases = []
    branch_variants = [{}, {'rawValue': True}, {'metadata': {'fishStyle': 'true'}}, {'metadata': {'linkToRepo': 'true'}}, {'metadata': {'linkToGitHub': 'true'}},
                       {'metadata': {'linkToRepo': 'false', 'linkToGitHub': 'true'}}, {'character': ''}, {'character': 'git:', 'metadata': {'hide': 'no-git'}},
                       {'rawValue': True, 'metadata': {'linkToRepo': 'true', 'fishStyle': 'true', 'hide': 'no-git'}}]
    ahead_variants = [{}, {'rawValue': True}, {'metadata': {'hide': ''}}, {'metadata': {'hide': 'no-git'}}, {'metadata': {'hide': 'no-upstream'}}, {'metadata': {'hide': 'no-git,no-upstream,zero'}},
                      {'rawValue': True, 'metadata': {'hide': 'no-git'}}, {'metadata': {'symbolAhead': 'A', 'symbolBehind': '', 'hide': ''}}]
    change_variants = [{}, {'metadata': {'hide': 'zero'}}, {'metadata': {'hide': 'no-git'}}, {'metadata': {'symbolInsertions': 'i', 'symbolDeletions': ''}}]
    for name, setup in GIT_SETUPS.items():
        payload = {'cwd': GIT_CWD.get(name, '__HOME__/repo')}
        cases.append(case(f'git/{name}/branch', [[item('git-branch', id=f'b{index}', **variant) for index, variant in enumerate(branch_variants)]], payload=payload, setup=setup, width='250', settings={'defaultSeparator': '|'}))
        cases.append(case(f'git/{name}/ahead-behind', [[item('git-ahead-behind', id=f'a{index}', **variant) for index, variant in enumerate(ahead_variants)]], payload=payload, setup=setup, width='250', settings={'defaultSeparator': '|'}))
        cases.append(case(f'git/{name}/changes', [[item('git-changes', id=f'c{index}', **variant) for index, variant in enumerate(change_variants)]], payload=payload, setup=setup, width='250', settings={'defaultSeparator': '|'}))
        cases.append(case(f'git/{name}/user-line', [[item('current-working-dir', metadata={'fishStyle': 'true'}), sep(), item('git-branch', metadata={'linkToRepo': 'true', 'hide': 'no-git'}), sep(character=' '),
                                                    item('git-ahead-behind', metadata={'hide': 'no-git,no-upstream,zero'}), sep(character=' '), item('git-changes', metadata={'hide': 'no-git'})]], payload=payload, setup=setup, width='120'))
    # The clock is pinned, but files get real modification times, so the fixtures are built at "now".
    import time
    for name in ('clean', 'staged+unstaged', 'upstream-diverged', 'remote-https', 'subdirectory', 'no-repo'):
        line = [item('git-branch', metadata={'linkToRepo': 'true'}), sep(), item('git-ahead-behind', metadata={'hide': ''}), sep(), item('git-changes')]
        cases.append({**case(f'git-cache/{name}', [line], payload={'cwd': GIT_CWD.get(name, '__HOME__/repo')}, setup=GIT_SETUPS[name], now_ms=int(time.time() * 1000) + 2000), 'shared_cache': True})
    for width in ('14', '18', '22', '30', '60'):
        glyph_line = [item('git-branch'), sep(character=' '), item('git-ahead-behind', metadata={'hide': ''}), flex(), item('git-changes'), flex(), text('end')]
        cases.append(case(f'git/glyph-widths/{width}', [glyph_line], payload={'cwd': '__HOME__/repo'}, setup=GIT_SETUPS['upstream-diverged'], width=width))
    fake_jj = ' && mkdir -p ../bin && printf "#!/bin/sh\necho /somewhere\n" > ../bin/jj && chmod +x ../bin/jj'
    detached = GIT_SETUPS['detached'] + ' && git remote add origin https://example.com/o/r.git'
    jj_path = {'PATH': '__HOME__/bin:' + os.environ['PATH']}
    detached_line = [item('git-branch'), sep(), item('git-branch', id='fish', rawValue=True, metadata={'fishStyle': 'true'}), sep(), item('git-branch', id='link', metadata={'linkToRepo': 'true'}), sep(),
                     item('git-branch', id='cut', maxWidth=6), sep(), item('git-branch', id='hide', metadata={'hide': 'no-git'})]
    cases.append(case('git/detached/commit', [detached_line], payload={'cwd': '__HOME__/repo'}, setup=detached, width='200'))
    cases.append(case('git/detached/jj-elsewhere', [detached_line], payload={'cwd': '__HOME__/repo'}, setup=detached + fake_jj, width='200', env=jj_path))
    cases.append(case('git/detached/jj-colocated', [detached_line], payload={'cwd': '__HOME__/repo'}, setup=detached + fake_jj + ' && mkdir .jj', width='200', env=jj_path))
    cases.append(case('git/detached/jj-file-not-dir', [detached_line], payload={'cwd': '__HOME__/repo'}, setup=detached + fake_jj + ' && touch .jj', width='200', env=jj_path))
    cases.append(case('git/detached/jj-fails', [detached_line], payload={'cwd': '__HOME__/repo'}, setup=detached + fake_jj.replace('echo /somewhere', 'exit 1') + ' && mkdir .jj', width='200', env=jj_path))
    cases.append(case('git/detached/jj-silent', [detached_line], payload={'cwd': '__HOME__/repo'}, setup=detached + fake_jj.replace('echo /somewhere', 'true') + ' && mkdir .jj', width='200', env=jj_path))
    cases.append(case('git/detached/unborn', [detached_line], payload={'cwd': '__HOME__/repo'}, setup='git init -q -b main repo && cd repo && git checkout -q --orphan x 2>/dev/null; printf abc > .git/HEAD', width='200'))
    attributes = 'printf "* filter=demo\n" > .gitattributes && git add .gitattributes && git commit -q -m attributes && '
    edit = ' && printf "one\nTWO\nthree\nfour\n" > a.txt'
    filters = {
        'changes-content': attributes + 'git config filter.demo.clean "sed s/TWO/two/"' + edit,
        'required-and-failing': attributes + 'git config filter.demo.clean false && git config filter.demo.required true' + edit,
        'smudge-and-process': attributes + 'git config filter.demo.smudge cat && git config filter.demo.process "sh -c exit"' + edit,
        'dotted-name': 'printf "* filter=a.b\n" > .gitattributes && git config filter.a.b.clean "sed s/TWO/two/"' + edit,
        'name-with-equals': 'git config "filter.a=b.clean" cat && echo x >> a.txt',
        'lfs-standard': 'git config filter.lfs.clean "git-lfs clean -- %f" && git config filter.lfs.smudge "git-lfs smudge -- %f" && git config filter.lfs.process "git-lfs filter-process" && git config filter.lfs.required true && echo x >> a.txt',
        'lfs-altered': 'git config filter.lfs.clean "git-lfs clean -- %f; true" && echo x >> a.txt',
        'git-crypt-outside': 'git config filter.git-crypt.clean "\"/usr/bin/git-crypt\" clean" && git config filter.git-crypt.smudge "/usr/bin/git-crypt smudge --key-name k1" && echo x >> a.txt',
        'git-crypt-inside': 'git config filter.git-crypt.clean "\"$PWD/git-crypt\" clean" && echo x >> a.txt',
        'git-crypt-relative': 'git config filter.git-crypt.clean "git-crypt clean" && echo x >> a.txt',
        'not-a-command': 'git config filter.demo.required true && git config filter.demo.other x && echo x >> a.txt',
        'included-file': 'printf "[filter \"inc\"]\n\tclean = sed s/TWO/two/\n" > ../inc.cfg && git config include.path ../../inc.cfg && printf "* filter=inc\n" > .gitattributes' + edit,
        'two-drivers': 'git config filter.one.clean cat && git config filter.two.clean cat && git config filter.one.smudge cat && echo x >> a.txt',
    }
    for name, configure in filters.items():
        cases.append(case(f'git/filters/{name}', [[item('git-changes'), sep(), item('git-branch')]], payload={'cwd': '__HOME__/repo'}, setup=REPO + ' && ' + configure))
    cases.append(case('git/workspace-fallback', [[item('git-branch')]], payload={'cwd': ' ', 'workspace': {'current_dir': '', 'project_dir': '__HOME__/repo'}}, setup=REPO))
    cases.append(case('git/missing-cwd-dir', [[item('git-branch'), sep(), item('git-changes')]], payload={'cwd': '__HOME__/does-not-exist'}, setup=REPO))
    return cases


def limits(session=None, session_reset_s=None, weekly=None, weekly_reset_s=None):
    """A rate_limits payload; reset times are seconds from now."""
    result = {}
    if session is not None or session_reset_s is not None:
        result['five_hour'] = {key: value for key, value in (('used_percentage', session), ('resets_at', NOW_MS // 1000 + session_reset_s if session_reset_s is not None else None)) if value is not None}
    if weekly is not None or weekly_reset_s is not None:
        result['seven_day'] = {key: value for key, value in (('used_percentage', weekly), ('resets_at', NOW_MS // 1000 + weekly_reset_s if weekly_reset_s is not None else None)) if value is not None}
    return {'rate_limits': result}


def iso(seconds_from_now, style='api'):
    import datetime
    moment = datetime.datetime.fromtimestamp(NOW_MS / 1000 + seconds_from_now, datetime.timezone.utc)
    return moment.strftime('%Y-%m-%dT%H:%M:%S.632601+00:00') if style == 'api' else moment.strftime('%Y-%m-%dT%H:%M:%S.000Z')


def response_at(seconds_ago, **extra):
    """A transcript whose last response was logged `seconds_ago` before now."""
    record = {'type': 'assistant', 'timestamp': iso(-seconds_ago, 'z'), 'message': {'id': 'm1', 'model': 'claude-fable-5-2', 'stop_reason': 'end_turn', 'usage': usage(10, 20, 30, 40)}, **extra}
    return jsonl([{'type': 'user', 'timestamp': iso(-seconds_ago - 5, 'z'), 'message': {'content': 'hi'}}, record])


def cache_file(age_s, **fields):
    return {'.cache/ccstatusline/__USAGE_CACHE__': {'content': json.dumps(fields), 'age_s': age_s}}


USER_USAGE_LINE = [item('session-usage', metadata={'display': 'slider-only'}), sep(character='-'), item('session-clock', rawValue=True), sep(),
                   item('reset-timer', metadata={'display': 'slider-only', 'invert': 'false'}), flex(), item('weekly-usage', metadata={'display': 'slider-only'})]
USAGE_LINES = {
    'user': USER_USAGE_LINE,
    'text': [item('session-usage'), sep(), item('weekly-usage', rawValue=True), sep(), item('reset-timer'), sep(), item('reset-timer', id='rc', metadata={'compact': 'true'}), sep(), item('session-clock')],
    'bars': [item('session-usage', metadata={'display': 'progress'}), sep(), item('weekly-usage', metadata={'display': 'progress-short', 'invert': 'true'}), sep(), item('reset-timer', metadata={'display': 'line'}),
             sep(), item('reset-timer', id='rs', metadata={'display': 'slider', 'invert': 'true'}), sep(), item('session-usage', id='su2', metadata={'display': 'slider'})],
    'cursor': [item('session-usage', metadata={'display': 'progress', 'cursor': 'true'}), sep(), item('weekly-usage', metadata={'display': 'line', 'cursor': 'true', 'invert': 'true'}), sep(),
               item('session-usage', id='s3', metadata={'display': 'slider-only', 'cursor': 'true'}), sep(), item('weekly-usage', id='w2', metadata={'cursor': 'true'})],
    'hide': [item('session-usage', metadata={'hide': 'at-limit'}), sep(), item('reset-timer', metadata={'hide': 'under-limit'}), sep(), item('weekly-usage', metadata={'hide': 'no-data'}), sep(), item('reset-timer', id='r2', metadata={'hide': 'no-data'}), sep(), text('end')],
    'clock-hide': [item('session-clock', metadata={'hide': 'zero'}), sep(), item('session-clock', id='c2'), sep(), text('end')],
}
USAGE_PAYLOADS = {
    'full': limits(25, 9000, 11.4, 250_000),
    'fractional': limits(33.333, 60, 99.96, 1),
    'at-limit': limits(100, 3000, 100, 500),
    'over': limits(140, 17_999, -3, 604_800),
    'window-over': limits(88, -600, 50, -5),
    'zero': limits(0, 18_000, 0, 604_800),
    'no-resets': limits(25, None, 11, None),
    'session-only': limits(42, 4000),
    'weekly-only': limits(None, None, 7, 90_000),
    'empty-object': {'rate_limits': {}},
    'null': {'rate_limits': None},
    'absent': {},
    'null-fields': {'rate_limits': {'five_hour': {'used_percentage': None, 'resets_at': None}, 'seven_day': {}}},
}
USAGE_COSTS = {'none': {}, 'short': {'cost': {'total_duration_ms': 59_999}}, 'long': {'cost': {'total_duration_ms': 8_103_000}}, 'hour': {'cost': {'total_duration_ms': 7_200_000.5}}, 'null-cost': {'cost': None}}


def usage_cases():
    cases = []
    for (line_name, line), (payload_name, payload) in itertools.product(USAGE_LINES.items(), USAGE_PAYLOADS.items()):
        for cost_name, cost in (USAGE_COSTS.items() if line_name in ('user', 'clock-hide') and payload_name in ('full', 'absent') else [('long', USAGE_COSTS['long'])]):
            cases.append(case(f'usage/payload/{line_name}/{payload_name}/{cost_name}', [line], payload={**payload, **cost}, width='150'))

    fresh = dict(sessionUsage=40, sessionResetAt=iso(9000), weeklyUsage=30, weeklyResetAt=iso(250_000), extraUsageEnabled=True, extraUsageLimit=10000, extraUsageUsed=0, extraUsageCurrency='USD', weeklySonnetUsage=0, weeklyOpusUsage=0, fableUsage=20, fableResetAt=iso(250_000))
    caches = {
        'none': {},
        'fresh': cache_file(30, **fresh),
        'fresh-lower': cache_file(30, **{**fresh, 'sessionUsage': 5, 'weeklyUsage': 1}),
        'fresh-new-window': cache_file(30, **{**fresh, 'sessionUsage': 2, 'sessionResetAt': iso(17_000), 'weeklyUsage': 0.5, 'weeklyResetAt': iso(600_000)}),
        'fresh-no-resets': cache_file(30, sessionUsage=60, weeklyUsage=61),
        'fresh-at-limit': cache_file(30, **{**fresh, 'sessionUsage': 100}),
        'fresh-old-block': cache_file(30, **{**fresh, 'sessionUsage': 100, 'sessionResetAt': iso(-60)}),
        'fresh-session-only': cache_file(30, sessionUsage=12, sessionResetAt=iso(9000)),
        'fresh-nulls': cache_file(30, sessionUsage=None, weeklyUsage=None),
        'older-than-response': cache_file(170, **fresh),
        'almost-stale': cache_file(179, **fresh),
        'stale': cache_file(181, **fresh),
        'future': cache_file(-100, **fresh),
        'error': cache_file(30, error='timeout'),
        'garbage': {'.cache/ccstatusline/__USAGE_CACHE__': {'content': 'not json', 'age_s': 30}},
        'bad-type': cache_file(30, **{**fresh, 'sessionUsage': '40'}),
    }
    transcripts = {'none': None, 'active': response_at(60), 'idle': response_at(600), 'idle-recent-boundary': response_at(180), 'idle-181': response_at(181),
                   'idle-synthetic': response_at(60, message={'id': 's', 'model': '<synthetic>', 'usage': usage(1, 1, 1, 1)}), 'idle-api-error': response_at(60, isApiErrorMessage=True), 'no-responses': jsonl([{'type': 'user', 'timestamp': iso(-900, 'z'), 'message': {'content': 'hi'}}])}
    for (cache_name, cache), (transcript_name, transcript) in itertools.product(caches.items(), transcripts.items()):
        files = dict(cache)
        payload = {**USAGE_PAYLOADS['full'], **USAGE_COSTS['long']}
        if transcript is not None:
            files['transcripts/t.jsonl'] = {'content': transcript}
            payload['transcript_path'] = '__HOME__/transcripts/t.jsonl'
        for line_name in ('user', 'text', 'hide', 'cursor'):
            cases.append(case(f'usage/cache/{cache_name}/{transcript_name}/{line_name}', [USAGE_LINES[line_name]], payload=payload, files=files, width='150'))
        for payload_name in ('absent', 'no-resets', 'at-limit', 'window-over', 'session-only'):
            cases.append(case(f'usage/cache/{cache_name}/{transcript_name}/payload-{payload_name}', [USAGE_LINES['text'], USAGE_LINES['hide']], payload={**payload, **USAGE_PAYLOADS[payload_name]}, files=files, width='150'))

    for width in ('12', '20', '45', '90'):
        cursor_line = [item('session-usage', metadata={'display': 'slider-only', 'cursor': 'true'}), flex(), item('weekly-usage', metadata={'display': 'line', 'cursor': 'true'}), flex(), text('end')]
        cases.append(case(f'usage/glyph-widths/{width}', [cursor_line], payload=USAGE_PAYLOADS['full'], width=width))
    credentials = {'.claude/.credentials.json': {'claudeAiOauth': {'accessToken': 'fake-access-token', 'refreshToken': 'fake-refresh-token'}}}
    import hashlib
    hashes = {'refresh': hashlib.sha256(b'fake-refresh-token').hexdigest()[:16], 'access': hashlib.sha256(b'fake-access-token').hexdigest()[:16], 'other': '0123456789abcdef'}
    idle_files = {'transcripts/t.jsonl': {'content': response_at(600)}}
    idle_payload = {**USAGE_PAYLOADS['full'], 'transcript_path': '__HOME__/transcripts/t.jsonl'}
    for hash_name, token_hash in hashes.items():
        if hash_name == 'other':
            continue  # the original would call the usage API; the Rust side is covered by a unit test
        cases.append(case(f'usage/login/{hash_name}', [USAGE_LINES['text']], payload=idle_payload, files={**idle_files, **credentials, **cache_file(30, **fresh, tokenHash=token_hash)}, width='150'))
    cases.append(case('usage/login/access-only', [USAGE_LINES['text']], payload=idle_payload, width='150',
                      files={**idle_files, '.claude/.credentials.json': {'claudeAiOauth': {'accessToken': 'fake-access-token'}}, **cache_file(30, **fresh, tokenHash=hashes['access'])}))
    cases.append(case('usage/login/no-oauth', [USAGE_LINES['text']], payload=idle_payload, files={**idle_files, '.claude/.credentials.json': {'other': 1}, **cache_file(30, **fresh, tokenHash='whatever')}, width='150'))
    cases.append(case('usage/login/no-credentials-with-hash', [USAGE_LINES['text']], payload=idle_payload, files={**idle_files, **cache_file(30, **fresh, tokenHash='whatever')}, width='150'))
    return cases


def command(command_path, **options):
    return item('custom-command', commandPath=command_path, **options)


COUNTER = 'echo x >> "$HOME/count"; wc -l < "$HOME/count"'
SHOW_CACHE = 'cat "$HOME"/.cache/ccstatusline/custom-command-cache/*.json'


def command_cases():
    cases = []
    # What reaches the command's standard input: every JSON shape JavaScript re-serializes differently.
    ascii_payload = rb'{"session_id":"sess-1","b":1.0,"10":2,"a":1e21,"9":[-0.0,1e-7,0.000001,123456789012345678901234567890,922100663614506.25,5e-324,-12.50],"dup":1,"s":"q\"b\\s\u0001\n\t/","dup":{"x":null,"t":true},"nested":{"2":"b","1":"a","k":[],"4294967295":0,"01":1}}'
    wide_payload = ascii_payload[:-1] + rb',"terminal_width":"mine","u":"\u00e9\ud83d\ude00"}'
    cases.append({**case('command/input/cat', [[command('cat')]], width='400'), 'payload': ascii_payload})
    cases.append({**case('command/input/hash', [[command('sha256sum | cut -c1-16'), sep(), command('wc -c', id='b')]]), 'payload': wide_payload})
    cases.append({**no_terminal('command/input/no-terminal', [[command('cat')]]), 'payload': ascii_payload})
    cases.append(case('command/input/unread', [[command('echo ok')]], payload={'filler': 'x' * 300_000}))
    cases.append(case('command/input/jq', [[command("jq -r '.context_window.total_input_tokens'")]], payload={'context_window': {'total_input_tokens': 250400000}}))

    endings = {
        'exit-3': 'echo out; exit 3', 'term': 'kill -TERM $$', 'kill': 'kill -KILL $$', 'usr1': 'kill -USR1 $$', 'real-time': 'kill -40 $$', 'not-found': 'no-such-command-xyz',
        'empty': 'true', 'spaces': r"printf '  \n\t '", 'stderr-only': 'echo oops >&2', 'trim': r"printf '\n  two  words \n\n'", 'two-lines': r"printf 'a\nb\n'",
        'controls': r"printf 'a\tb\rc\177d\001e'", 'too-much': r'head -c 2000000 /dev/zero | tr "\0" a', 'long': r'head -c 20000 /dev/zero | tr "\0" a',
        'exact-limit': r'head -c 1048576 /dev/zero | tr "\0" a', 'nested-kill': 'sh -c "kill -9 \\$\\$"',
    }
    for name, shell in endings.items():
        cases.append(case(f'command/ending/{name}', [[command(shell), sep(), command(shell, id='b', color='red', bold=True, maxWidth=12), sep(),
                                                      command(shell, id='c', preserveColors=True, backgroundColor='bgBlue')], [text('next line')]]))

    deadlines = {
        'sleep': ('sleep 3', 300), 'partial': ('echo partial; sleep 3', 300), 'closed-output': ('exec >&-; sleep 3', 300), 'background-ok': ('echo first; sleep 3 & exit 0', 500),
        'background-fail': ('sleep 3 & exit 5', 500), 'no-limit': ('sleep 0.3; echo done', 0), 'negative': ('sleep 0.2; echo done', -5), 'fraction': ('sleep 3', 250.5),
        'clamped': ('sleep 3', 3e9), 'sub-millisecond': ('sleep 3', 0.5), 'unsafe': ('sleep 3', 1e16), 'largest': ('sleep 3', 9007199254739991), 'default': ('sleep 3', None), 'quick': ('echo quick', 5000),
    }
    for name, (shell, timeout) in deadlines.items():
        options = {} if timeout is None else {'timeout': timeout}
        cases.append(case(f'command/deadline/{name}', [[text('<'), command(shell, **options), text('>')]]))

    outputs = {
        'sgr': r"printf '\033[31mred\033[0m plain \033[1;44mboldbg\033[m end'",
        'link': r"printf '\033]8;;https://example.com/x\033\\link text\033]8;;\033\\ after'",
        'link-bel': r"printf '\033]8;;https://example.com\007bel link\033]8;;\007 after'",
        'link-unsafe': r"printf '\033]8;;https://example.com/a b\007spaced\033]8;;\007 after'",
        'link-params': r"printf '\033]8;id=a:b;https://example.com\033\\with id\033]8;;\033\\ \033]8;bad param;https://example.com\033\\bad\033]8;;\033\\'",
        'other-escapes': r"printf 'a\033[2Jb\033]0;title\007c\033(Bd\033Pq\033\\e\0337f\033#8g\033^pm\033\\h\033_apc\007i\033'",
        'c1': r"printf 'a\302\23331mred\302\2330m b\302\2350;t\302\234c\302\2358;;https://example.com\302\234link\302\2358;;\302\234 \302\220dcs\302\234d'",
        'unterminated': r"printf 'ab\033[38;5;1'",
        'unterminated-osc': r"printf 'ab\033]8;;https://example.com'",
        'resets': r"printf 'a\033[0mb\033[22mc\033[49md\033[38;5;196me\033[48;2;1;2;3mf\033[38:5:196;0mg\033[1mh\033[0;1;41mi\033[;2mj\033[38;2mk'",
        'only-codes': r"printf '\033[31m\033[0m'",
        'parens': r"printf '\033[32mok\033[0m (note) (\033[31mred\033[0m)'",
    }
    variants = [({'colorLevel': level}, f'level{level}') for level in (0, 1, 2, 3)] + [
        ({'overrideForegroundColor': 'green'}, 'override-fg'), ({'overrideBackgroundColor': 'bgMagenta'}, 'override-bg'), ({'globalBold': True}, 'global-bold'),
        ({'defaultPadding': ' ', 'defaultSeparator': '|', 'inheritSeparatorColors': True}, 'padding'), ({'minimalistMode': True}, 'minimalist')]
    for name, shell in outputs.items():
        line = [command(shell, id='plain'), sep(), command(shell, id='keep', preserveColors=True), sep(),
                command(shell, id='styled', preserveColors=True, backgroundColor='bgBlue', bold=True, dim=True, color='yellow'), sep(),
                command(shell, id='parens', preserveColors=True, dim='parens', backgroundColor='hex:102030'), sep(),
                command(shell, id='cut', maxWidth=4), sep(), command(shell, id='cut-keep', maxWidth=4, preserveColors=True), sep(),
                command(shell, id='cut-fraction', maxWidth=2.5, preserveColors=True, backgroundColor='bgRed'), sep(), command(shell, id='cut-plain-color', maxWidth=7, color='cyan', bold=True),
                text('|tail')]
        for settings, tag in variants:
            cases.append(case(f'command/output/{name}/{tag}', [line], settings=settings, width='400'))
        for width in ('12', '30', '60'):
            cases.append(case(f'command/output/{name}/width{width}', [[command(shell, id='keep', preserveColors=True), flex(), command(shell, id='plain')]], width=width))

    cases.append(case('command/options/absent', [[text('<'), item('custom-command'), command('', id='b'), text('>')]]))
    cases.append(case('command/options/width-zero-negative', [[command('echo abcdefgh', maxWidth=0), sep(), command('echo abcdefgh', id='b', maxWidth=-3), sep(), command('echo abcdefgh', id='c', maxWidth=3),
                                                               sep(), command('echo abcdefgh', id='d', maxWidth=1), sep(), command('echo abcdefgh', id='e', maxWidth=8), sep(), command('echo abcdefgh', id='f', maxWidth=7.9)]]))
    cases.append(case('command/options/merge-hidden', [[text('icon', merge=True, metadata={'hide': 'merge-target-hidden'}), command('true'), sep(), text('z')],
                                                       [text('icon', merge='no-padding'), command('echo shown'), sep(), text('z')]], settings={'defaultPadding': ' '}))
    cases.append(case('command/options/environment', [[command('echo "$HOME" | wc -c; pwd | wc -c; echo "$CCSTATUSLINE_WIDTH"; ps -o sid= -p $$ | tr -d " " | grep -c "^$$\\$"; test -t 0; echo $?')]]))
    cases.append(case('command/options/all-lines', [[command('echo one')], [command('echo two', id='b'), flex(), item('model')], [command('exit 9', id='c')]], payload={'model': 'opus'}))

    ttl = {'customCommandCacheTtlSeconds': 60}
    counters = [command(COUNTER), sep(), command(COUNTER, id='b'), sep(), command(COUNTER, id='c', timeout=2000), sep(), command(COUNTER + ' ', id='d')]
    cases.append(case('command/cache/off', [counters]))
    cases.append(case('command/cache/memory', [counters], settings=ttl))
    cases.append(case('command/cache/fraction-ttl', [counters], settings={'customCommandCacheTtlSeconds': 0.5}))
    cases.append(case('command/cache/file', [[command('echo hi'), sep(), command('exit 4', id='b'), sep(), command(r"printf '\033[31mq\"\\\\\n\033[0m'", id='c', timeout=1500.5), sep(), command(SHOW_CACHE, id='d')]],
                      settings=ttl, width='2000'))
    cases.append(case('command/cache/no-session', [[command(COUNTER), sep(), command(COUNTER, id='b'), sep(), command('ls "$HOME/.cache/ccstatusline/custom-command-cache" 2>/dev/null | wc -l', id='c')]],
                      settings=ttl, payload={'session_id': ''}))
    key = r'echo fresh\u00001000\u0000sess-1\u000080'
    seeded = f'''mkdir -p .cache/ccstatusline/custom-command-cache
cat > ".cache/ccstatusline/custom-command-cache/cmd-$(printf %s "$PWD" | sha256sum | cut -c1-16).json" <<EOF
{{"version":1,"cwd":"$PWD","extra":true,"entries":{{
"old":{{"result":{{"status":"ok","stdout":"old"}},"createdAt":{NOW_MS - 60001}}},
"edge":{{"createdAt":{NOW_MS - 60000}.0,"result":{{"stdout":"edge","status":"ok","more":[1.50]}},"note":"kept"}},
"future":{{"result":{{"status":"ok","stdout":"future"}},"createdAt":{NOW_MS + 1}}},
"{key}":{{"result":{{"status":"ok","stdout":"from cache"}},"createdAt":{NOW_MS - 59000}}},
"no-result":{{"createdAt":{NOW_MS}}},"bad-status":{{"result":{{"status":"other","stdout":"x"}},"createdAt":{NOW_MS}}},"text-time":{{"result":{{"status":"ok","stdout":"x"}},"createdAt":"{NOW_MS}"}},
"failed":{{"result":{{"status":"failed","marker":"[Exit: 1]"}},"createdAt":{NOW_MS - 5}}},"failed-bad":{{"result":{{"status":"failed","stdout":"x"}},"createdAt":{NOW_MS}}},
"7":{{"result":{{"status":"ok","stdout":"seven"}},"createdAt":{NOW_MS - 1}}},"not-an-object":5,"null":null
}}}}
EOF'''
    cases.append(case('command/cache/seeded', [[command('echo fresh'), sep(), command('echo new', id='b'), sep(), command(SHOW_CACHE, id='c')]], settings=ttl, setup=seeded, width='3000'))
    cases.append(case('command/cache/seeded-expired-for-ttl', [[command('echo fresh'), sep(), command(SHOW_CACHE, id='c')]], settings={'customCommandCacheTtlSeconds': 58}, setup=seeded, width='3000'))
    foreign = seeded.replace('"cwd":"$PWD"', '"cwd":"/elsewhere"')
    cases.append(case('command/cache/foreign-cwd', [[command('echo fresh'), sep(), command(SHOW_CACHE, id='c')]], settings=ttl, setup=foreign, width='3000'))
    cases.append(case('command/cache/wrong-version', [[command('echo fresh'), sep(), command(SHOW_CACHE, id='c')]], settings=ttl, setup=seeded.replace('"version":1', '"version":2'), width='3000'))
    cases.append({**case('command-cache/shared', [[command('date +%s%N')]], settings=ttl), 'shared_cache': True})
    cases.append({**case('command-cache/shared-failure', [[command('date +%s%N; exit 3'), sep(), command('date +%s%N', id='b', timeout=4000)]], settings=ttl), 'shared_cache': True})
    # Text only the Unicode tables can measure, end to end: sanitising, padding, flexible space and the final cut.
    def u(*parts):
        return ''.join(part if isinstance(part, str) else chr(part) for part in parts)

    texts = {
        'cjk': u(0x4e2d, 0x6587, ' wide ', 0xff21, ' ', 0xac00, 0x3042, ' end'),
        'emoji': u(0x1f600, ' ', 0x2764, 0xfe0f, ' ', 0xa9, ' ', 0x1f44d, 0x1f3fd, ' ', 0x1f468, 0x200d, 0x1f469, 0x200d, 0x1f466, ' ', 0x1f1fa, 0x1f1f8, ' 1', 0xfe0f, 0x20e3, ' ', 0x261d, ' ', 0x2600, ' z'),
        'flags': u(0x1f1fa, 0x1f1f8, 0x1f1ff, 0x1f1ff, 0x1f1e6, ' ', 0x1f3f4, 0xe0067, 0xe0062, 0xe007f, ' ', 0x1f1e9),
        'combining': u('e', 0x301, 'a', 0x308, 0x20d0, ' ', 0x915, 0x94d, 0x200d, 0x937, ' ', 0xe01, 0xe31, 0xe33, ' ', 0x1100, 0x1161, 0x11a8, ' ', 0x301, 'x'),
        'zero-width': u('a', 0x200b, 'b', 0xfeff, 'c', 0xad, 'd', 0x2060, 'e', 0x200d, 'f', 0x200e),
        'icons': u(0xf101, ' one ', 0xe0b0, ' two ', 0xf0001, ' three', 0xe0a0, '  four ', 0xf8ff, ' '),
        'spaces': u('a  b', 0xa0, 'c', 0x2002, 'd', 0x3000, 'e'),
        'trimmed': u(0xfeff, 0x3000, ' text ', 0x85, 0x2028, 0xa0),
        'only-zero-width': u(0x200b, 0xfeff),
        'narrow-pictographs': u(0x2122, 0xa9, 0xae, 0x2194, 0x2640, 0x26a0, 0x2b50, 0x23e9, 0x1f170, 0x24c2),
        'ambiguous': u(0xa1, 0x2500, 0x2591, 0x3b1, 0x44f, 0x2014, 0x2026, 0xff71, 0xfffd, 0x10000, 0x1f100),
    }
    show = "jq -rj .t"
    for name, value in texts.items():
        line = [command(show), sep(), command(show, id='cut', maxWidth=5), sep(), command(show, id='keep', preserveColors=True, maxWidth=7, backgroundColor='bgBlue'), flex(), text('|end')]
        for width in ('12', '24', '40', '120'):
            cases.append(case(f'command/text/{name}/width{width}', [line], payload={'t': value}, width=width))
        cases.append(case(f'command/text/{name}/padding', [line, [command(show, id='alone')]], payload={'t': value}, width='60', settings={'defaultPadding': ' ', 'defaultSeparator': '|'}))
        cases.append(no_terminal(f'command/text/{name}/no-terminal', [line], payload={'t': value}))
    return cases


def unicode_cases():
    """Non-ASCII text arriving through settings, the payload and git."""
    cases = []

    def u(*parts):
        return ''.join(part if isinstance(part, str) else chr(part) for part in parts)

    wide, accent, face, family, flag, icon = u(0x4e2d, 0x6587), u('cafe', 0x301), u(0x1f600), u(0x1f468, 0x200d, 0x1f469, 0x200d, 0x1f466), u(0x1f1fa, 0x1f1f8), u(0xf101)
    for width in ('14', '30', '80'):
        cases.append(case(f'unicode/settings/text/width{width}', [[text(wide), sep(character=u(0x2022)), text(accent, color='red'), sep(character=u(0x3000)), text(face + ' ' + family, backgroundColor='bgBlue'),
                                                                   flex(), text(icon + ' ' + flag, merge=True), text(u('tab', 0x9, 'bell', 0x7, 'nl'))]], width=width))
        cases.append(case(f'unicode/settings/defaults/width{width}', [[text('a'), text(wide), flex(), text(accent), text(icon)]], width=width,
                          settings={'defaultSeparator': u(0x2502), 'defaultPadding': u(0x2003), 'inheritSeparatorColors': True}))
    cases.append(case('unicode/settings/spacing-separators', [[text('a'), sep(character=u(0xfeff)), text(''), sep(), text('b'), sep(character=u(0x85)), text(''), sep(), text('c'), sep(character=u(0xa0)), flex(), text('d')]]))
    cases.append(no_terminal('unicode/settings/spacing-separators-no-terminal', [[text('a'), sep(character=u(0x3000)), flex(), sep(character=u(0x85)), text('b')]]))
    cases.append(case('unicode/settings/escapes-in-text', [[text(u('a', 0x1b, '[31mred', 0x1b, '[0m b', 0x1b, ']0;title', 0x7, 'c', 0x9b, '2Jd')), sep(character=u(0x1b, '[2K|')), text('z')]],
                      settings={'defaultPadding': u(' ', 0x1b, '(B')}))
    cases.append(case('unicode/settings/labels', [[item('model', metadata={'label': u(0x1f916, ' ')}), sep(), item('claude-session-id', metadata={'label': wide + ':'}), sep(),
                                                   item('current-working-dir', character=icon, metadata={'label': u(0x1f4c1)}), sep(), item('current-working-dir', id='x', character=''),
                                                   sep(), text('x', metadata={'hide': u(0xfeff, 'merge-target-hidden', 0x3000)}, merge=True), text('')]],
                      payload={'model': 'opus', 'cwd': '/srv/app'}, width='120'))
    cases.append(case('unicode/settings/numbers', [[item('current-working-dir', metadata={'segments': u(0xfeff, 0xa0, ' 2')}), sep(), item('current-working-dir', id='b', metadata={'segments': u(0x85, '2')})]],
                      payload={'cwd': '/a/b/c/d'}))

    models = [wide + ' (1M context)', u('Opus', 0xa0, 0xfeff, '(beta)'), u('A (b', 0x2028, 'c (d)'), 'A (b\nc) (d)', u('line', 0x2029, '(x)'), face + ' (' + flag + ')', u('M', 0x85, '(x)'), '(only)', u(0x3000, '(only)'), ')']
    for index, model in enumerate(models):
        cases.append(case(f'unicode/model/{index}', [[item('model'), sep(), item('model', id='raw', rawValue=True), sep(), item('claude-session-id')]], payload={'model': {'display_name': model}, 'session_id': accent + face}))

    paths = ['/srv/' + wide + '/' + accent + '/app', '/' + face + '/.' + family + 'x/' + u('e', 0x301, 'f') + '/' + u(0x1100, 0x1161, 0x11a8, 'k') + '/end', '/a/.' + u(0x301) + 'b/' + u('.', 0x200d, 'x') + '/..x/./z',
             '__HOME__/' + wide + '/' + flag + flag + '/deep', '/x/' + u(0x915, 0x94d, 0x937, 0x93e) + '/' + u(0xd, 0xa, 'q') + '/' + u(' ', 0x3000) + '/z', u('/tab', 0x9, 'x/b', 0x1b, '[31mc/d')]
    for index, path in enumerate(paths):
        variants = [{}, {'fishStyle': 'true'}, {'abbreviateHome': 'true'}, {'segments': '2'}, {'abbreviateHome': 'true', 'segments': '1'}, {'linkTo': 'file'}, {'linkTo': 'vscode', 'fishStyle': 'true'}]
        cases.append(case(f'unicode/cwd/{index}', [[item('current-working-dir', id=f'c{position}', rawValue=True, metadata=metadata) for position, metadata in enumerate(variants)]], payload={'cwd': path}, width='400'))
        cases.append(case(f'unicode/cwd/{index}/narrow', [[item('current-working-dir', metadata={'fishStyle': 'true'}), flex(), item('current-working-dir', id='b', metadata={'linkTo': 'file'})]], payload={'cwd': path}, width='24'))

    branches = {'wide': wide + '/' + accent + '/tail', 'emoji': 'feat/' + face + family + '/' + flag + 'x', 'marks': u('e', 0x301, 'x/', 0x915, 0x94d, 0x937, '/z'), 'spaces': u('a', 0xa0, 'b/c', 0x3000),
                'edge-spaces': u(0xfeff, 'lead/trail', 0xa0), 'percent': 'a%b/c#d/' + u(0xe9)}
    for name, branch in branches.items():
        setup = REPO + f'\ngit checkout -q -b "{branch}" && git remote add origin "git@github.com:{wide}/r' + u(0xe9) + 'po.git"'
        line = [item('git-branch'), sep(), item('git-branch', id='fish', metadata={'fishStyle': 'true'}), sep(), item('git-branch', id='link', metadata={'linkToRepo': 'true'}), sep(),
                item('git-branch', id='cut', maxWidth=6), sep(), item('git-branch', id='cut-link', maxWidth=5, rawValue=True, character=icon, metadata={'linkToRepo': 'true', 'fishStyle': 'true'}), sep(),
                item('git-branch', id='symbol', character=face), sep(), item('git-branch', id='zero', maxWidth=0), sep(), item('git-branch', id='tiny', maxWidth=2.5)]
        cases.append(case(f'unicode/git-branch/{name}', [line], payload={'cwd': '__HOME__/repo'}, setup=setup, width='400'))
    bad = REPO + '\n' + r'''git checkout -q -b "$(printf 'bad\377name/x\303')"'''
    cases.append(case('unicode/git-branch/invalid-utf8', [[item('git-branch'), sep(), item('git-branch', id='fish', metadata={'fishStyle': 'true'}), sep(), item('git-branch', id='link', metadata={'linkToRepo': 'true'})]],
                      payload={'cwd': '__HOME__/repo'}, setup=bad + ' && git remote add origin https://example.com/o/r.git', width='200'))
    cases.append(case('unicode/git-branch/symbols', [[item('git-ahead-behind', metadata={'symbolAhead': face, 'symbolBehind': wide}), sep(), item('git-changes', metadata={'symbolInsertions': accent, 'symbolDeletions': icon})]],
                      payload={'cwd': '__HOME__/repo'}, setup=GIT_SETUPS['upstream-diverged'], width='200'))

    invalid = {'lone-bytes': r"printf 'a\377b\376c'", 'cut-sequence': r"printf 'a\303'", 'overlong': r"printf '\300\257x\340\200\257y'", 'surrogate': r"printf '\355\240\200x\355\277\277'",
               'too-large': r"printf '\364\220\200\200x\370\210\200\200\200y'", 'continuations': r"printf '\200\277\200x'", 'cut-four': r"printf '\360\237\230x\360\237'"}
    for name, shell in invalid.items():
        cases.append(case(f'unicode/invalid-utf8/{name}', [[command(shell), sep(), command(shell, id='b', maxWidth=3)]]))
    return cases


def block_cases():
    """The 5-hour block read from every transcript, when no reset time is reported."""
    cases = []
    now_s = NOW_MS // 1000 - 1_796_230_000  # ts() counts from a base 10,000 s before now

    def rows(*seconds_ago, **extra):
        return jsonl([assistant(now_s - ago, f'm{index}', usage(1, 2), **extra) for index, ago in enumerate(seconds_ago)])

    def transcript(path, content, age_s=0):
        return {f'.claude/projects/{path}': {'content': content, 'age_s': age_s}}

    hour = 3600
    trees = {
        'none': {},
        'empty-projects': transcript('p/readme.txt', 'x'),
        'recent': transcript('p/a.jsonl', rows(40 * 60, 30, 10)),
        'on-the-hour': transcript('p/a.jsonl', rows(NOW_MS // 1000 % hour, 5)),
        'long-session': transcript('p/a.jsonl', rows(*range(9 * hour, 0, -1500))),
        'gap-then-work': transcript('p/a.jsonl', rows(9 * hour, 8 * hour + 5, 2 * hour + 100, 60)),
        'gap-exactly-five-hours': transcript('p/a.jsonl', rows(7 * hour, 2 * hour, 60)),
        'gap-just-under': transcript('p/a.jsonl', rows(7 * hour - 1, 2 * hour, 60)),
        'stale': transcript('p/a.jsonl', rows(5 * hour + 1), age_s=5 * hour + 1),
        'at-the-edge': transcript('p/a.jsonl', rows(5 * hour), age_s=5 * hour),
        'old-file-not-read': {**transcript('p/a.jsonl', rows(90 * 60, 30)), **transcript('p/old.jsonl', rows(11 * hour, 6 * hour + 60), age_s=11 * hour)},
        'old-file-fills-gap': {**transcript('p/a.jsonl', rows(60)), **transcript('q/b.jsonl', rows(12 * hour, 9 * hour, 6 * hour, 4 * hour), age_s=15 * hour)},
        'two-day-marathon': {**transcript('p/a.jsonl', rows(*range(47 * hour, 0, -4 * hour))), **transcript('p/older.jsonl', rows(49 * hour), age_s=49 * hour)},
        'nested-and-hidden': {**transcript('p/s1/subagents/agent-1.jsonl', rows(3 * hour + 10)), **transcript('p/.hidden/x.jsonl', rows(4 * hour)), **transcript('.q/y.jsonl', rows(4 * hour)),
                              **transcript('p/.z.jsonl', rows(4 * hour)), **transcript('p/dir.jsonl/inner.txt', rows(2 * hour)), **transcript('p/dir.jsonl/.git/x', rows(4 * hour)),
                              **transcript('top.jsonl', rows(600)), **transcript('p/notes.txt', rows(4 * hour + 30))},
        'rows-that-do-not-count': transcript('p/a.jsonl', '\n'.join([
            rows(4 * hour, isSidechain=True).strip(), rows(4 * hour - 1, isApiErrorMessage=True).strip(), json.dumps({'timestamp': ts(now_s - 4 * hour + 5), 'message': {'usage': {'input_tokens': 1}}}),
            json.dumps({'timestamp': ts(now_s - 4 * hour + 6), 'message': {'usage': {'input_tokens': '1', 'output_tokens': 2}}}), json.dumps({'timestamp': 5, 'message': {'usage': usage(1, 2)}}),
            json.dumps({'timestamp': '', 'message': {'usage': usage(1, 2)}}), json.dumps({'message': {'usage': usage(1, 2)}}), json.dumps({'timestamp': ts(now_s - 4 * hour + 9), 'message': {'usage': 'usage'}}),
            json.dumps({'timestamp': ts(now_s - 2 * hour), 'message': {'usage': usage(0, 0)}, 'isSidechain': 'true', 'isApiErrorMessage': 1}), rows(30 * 60).strip()])),
        'offset-timestamps': transcript('p/a.jsonl', json.dumps({'timestamp': iso(-3 * hour), 'message': {'usage': usage(1, 2)}}) + '\n' + json.dumps({'timestamp': iso(-60, 'z'), 'message': {'usage': usage(1, 2)}})),
        'crlf-and-bom': transcript('p/a.jsonl', chr(0xfeff) + rows(70 * 60, 20).replace('\n', '\r\n')),
    }
    payload = limits(40, None, 11, 250_000)
    fresh = cache_file(30, sessionUsage=40, weeklyUsage=11, weeklyResetAt=iso(250_000))
    show = 'cat "$HOME"/.cache/ccstatusline/block-cache-*.json'
    line = [item('session-usage', metadata={'display': 'progress', 'cursor': 'true'}), sep(), item('session-usage', id='inverted', metadata={'display': 'slider-only', 'cursor': 'true', 'invert': 'true'}), sep(),
            item('reset-timer'), sep(), item('reset-timer', id='compact', rawValue=True, metadata={'compact': 'true'}), sep(), item('reset-timer', id='bar', metadata={'display': 'slider', 'invert': 'true'}), sep(),
            item('reset-timer', id='hidden', metadata={'hide': 'no-data'}), sep(), command(show)]
    for name, tree in trees.items():
        cases.append(case(f'blocks/scan/{name}', [line], payload=payload, files={**fresh, **tree}, width='400'))
    links = ('mkdir -p elsewhere/deep .claude/projects/p .claude/projects/q && ln -s "$PWD/elsewhere" .claude/projects/p/linked && ln -s "$PWD/.claude/projects/p" .claude/projects/p/loop'
             ' && ln -s ../p .claude/projects/q/sibling && ln -s "$PWD/nowhere" .claude/projects/p/dangling.jsonl && ln -s "$PWD/elsewhere/deep/far.jsonl" .claude/projects/q/file-link.jsonl'
             ' && ln -s "$PWD/elsewhere" .claude/projects/.hidden-link && ln -s "$PWD/elsewhere/deep" .claude/projects/q/named.jsonl')
    for name, tree in {'through-directory-link': {'elsewhere/c.jsonl': rows(200 * 60)}, 'through-file-link': {'elsewhere/deep/far.jsonl': rows(100 * 60)}, 'nothing-behind-links': {},
                       'in-and-behind': {'.claude/projects/p/a.jsonl': rows(30 * 60), 'elsewhere/c.jsonl': rows(4 * hour + 60), 'elsewhere/deep/notes.txt': rows(3 * hour)}}.items():
        cases.append(case(f'blocks/links/{name}', [line], payload=payload, files={**fresh, **tree}, setup=links, width='400'))
    seed_file = 'mkdir -p .cache/ccstatusline && cat > ".cache/ccstatusline/block-cache-$(printf %s "$PWD/.claude" | sha256sum | cut -c1-16).json" <<EOF\n{}\nEOF'
    seeds = {
        'valid-start': json.dumps({'startTime': iso(-2 * hour, 'z'), 'configDir': '__DIR__'}),
        'start-at-now': json.dumps({'startTime': iso(0, 'z'), 'configDir': '__DIR__'}),
        'start-ahead': json.dumps({'startTime': iso(1, 'z'), 'configDir': '__DIR__'}),
        'start-expired': json.dumps({'startTime': iso(-5 * hour - 1, 'z'), 'configDir': '__DIR__'}),
        'start-ends-now': json.dumps({'startTime': iso(-5 * hour, 'z'), 'configDir': '__DIR__'}),
        'empty-fresh': json.dumps({'emptyUntil': iso(30, 'z'), 'configDir': '__DIR__'}),
        'empty-at-limit': json.dumps({'emptyUntil': iso(60, 'z'), 'configDir': '__DIR__'}),
        'empty-too-far': json.dumps({'emptyUntil': iso(61, 'z'), 'configDir': '__DIR__'}),
        'empty-passed': json.dumps({'emptyUntil': iso(0, 'z'), 'configDir': '__DIR__'}),
        'other-directory': json.dumps({'startTime': iso(-2 * hour, 'z'), 'configDir': '/elsewhere'}),
        'no-directory': json.dumps({'startTime': iso(-2 * hour, 'z')}),
        'offset-form': json.dumps({'startTime': iso(-2 * hour), 'configDir': '__DIR__'}),
        'both-keys': json.dumps({'startTime': iso(-6 * hour, 'z'), 'emptyUntil': iso(20, 'z'), 'configDir': '__DIR__', 'extra': 1}),
        'not-an-object': '"text"',
        'null': 'null',
    }
    for name, seed in seeds.items():
        setup = seed_file.replace('{}', seed.replace('__DIR__', '$PWD/.claude'))
        cases.append(case(f'blocks/cache/{name}', [line], payload=payload, files={**fresh, **trees['recent']}, setup=setup, width='400'))
    return cases


def token_hash(token):
    import hashlib
    return hashlib.sha256(token.encode()).hexdigest()[:16]


def credentials(access='access-token-1', refresh='refresh-token-1', **oauth):
    fields = {key: value for key, value in (('accessToken', access), ('refreshToken', refresh)) if value != 'ABSENT'}
    return {'.claude/.credentials.json': {'claudeAiOauth': {**fields, **oauth}}}


def usage_state(suffix, content, age_s=0):
    return {f'.cache/ccstatusline/__USAGE__.{suffix}': {'content': content if isinstance(content, str) else json.dumps(content), 'age_s': age_s}}


USAGE_FILES = 'cd "$HOME/.cache/ccstatusline" 2>/dev/null && for f in usage-*; do printf "%s=" "$(echo "$f" | cut -c24-)"; cat "$f"; printf " "; done'
FETCH_LINE = [item('session-usage'), sep(), item('weekly-usage', metadata={'display': 'slider', 'cursor': 'true'}), sep(), item('reset-timer'), sep(), item('session-usage', id='hidden', metadata={'hide': 'no-data,at-limit'}),
              sep(), item('reset-timer', id='limit', metadata={'hide': 'under-limit', 'compact': 'true'}), sep(), command(USAGE_FILES)]


def usage_fetch_cases():
    """The usage fetch with a login but no way to the API: locks, backoffs and what the last good cache still offers."""
    cases = []
    now_s = NOW_MS // 1000
    good = {'sessionUsage': 61.5, 'sessionResetAt': iso(7200), 'weeklyUsage': 12, 'weeklyResetAt': iso(300_000), 'weeklySonnetUsage': 3, 'extraUsageEnabled': False, 'tokenHash': token_hash('refresh-token-1')}

    def add(name, files, payload=None, **extra):
        cases.append(case(f'usage-fetch/{name}', [FETCH_LINE], payload=payload or {}, files=files, width='600', **extra))

    logins = {
        'refresh-and-access': credentials(), 'access-only': credentials(refresh='ABSENT'), 'null-refresh': credentials(refresh=None), 'empty-refresh': credentials(refresh=''),
        'no-access': credentials(access='ABSENT'), 'null-access': credentials(access=None), 'empty-access': credentials(access=''), 'numeric-access': credentials(access=5),
        'numeric-refresh': credentials(refresh=5), 'extra-keys': credentials(expiresAt=1, scopes=['a']), 'no-oauth': {'.claude/.credentials.json': {}}, 'null-oauth': {'.claude/.credentials.json': {'claudeAiOauth': None}},
        'array-file': {'.claude/.credentials.json': []}, 'no-file': {},
    }
    for name, login in logins.items():
        add(f'login/{name}', login)
        add(f'login/{name}/stale-cache', {**login, **usage_state('json', good, age_s=400)})
        add(f'login/{name}/fresh-cache', {**login, **usage_state('json', good, age_s=20)})

    caches = {
        'access-hash': {**good, 'tokenHash': token_hash('access-token-1')}, 'other-login': {**good, 'tokenHash': token_hash('someone-else')}, 'no-hash': {key: value for key, value in good.items() if key != 'tokenHash'},
        'numeric-hash': {**good, 'tokenHash': 5}, 'with-error': {**good, 'error': 'timeout'}, 'unknown-error': {**good, 'error': 'weird'}, 'numeric-error': {**good, 'error': 5},
        'session-reset-passed': {**good, 'sessionResetAt': iso(-10)}, 'weekly-reset-passed': {**good, 'weeklyResetAt': iso(-10)}, 'both-reset-passed': {**good, 'sessionResetAt': iso(0), 'weeklyResetAt': iso(-1)},
        'session-only': {'sessionUsage': 40, 'tokenHash': good['tokenHash']}, 'weekly-only': {'weeklyUsage': 40, 'weeklyResetAt': iso(9000), 'tokenHash': good['tokenHash']},
        'resets-only': {'sessionResetAt': iso(3000), 'weeklyResetAt': iso(9000), 'tokenHash': good['tokenHash']}, 'nulls': {**good, 'sessionUsage': None, 'weeklyResetAt': None},
        'text-percent': {**good, 'sessionUsage': '61'}, 'numeric-reset': {**good, 'sessionResetAt': 5}, 'empty-object': {}, 'array': [], 'at-limit': {**good, 'sessionUsage': 100}, 'z-reset': {**good, 'sessionResetAt': iso(7200, 'z')},
    }
    for name, cache in caches.items():
        for age in (20, 179, 180, 209, 210, 4000, -100, -200):
            add(f'cache/{name}/age{age}', {**credentials(), **usage_state('json', cache, age_s=age)})
    add('cache/not-json/fresh', {**credentials(), **usage_state('json', '{broken', age_s=20)})
    add('cache/not-json/stale', {**credentials(), **usage_state('json', '{broken', age_s=400)})
    add('cache/idle-session', {**credentials(), **usage_state('json', {**good, 'sessionUsage': 70, 'sessionResetAt': iso(9000)}, age_s=400)}, payload=limits(25, 9000, 11, 250_000))

    locks = {
        'timeout': {'blockedUntil': now_s + 20, 'error': 'timeout'}, 'rate-limited': {'blockedUntil': now_s + 3000, 'error': 'rate-limited'}, 'parse-error': {'blockedUntil': now_s + 5, 'error': 'parse-error'},
        'no-error': {'blockedUntil': now_s + 5}, 'expired': {'blockedUntil': now_s, 'error': 'rate-limited'}, 'one-second-left': {'blockedUntil': now_s + 1, 'error': 'timeout'},
        'day-ahead': {'blockedUntil': now_s + 86_400, 'error': 'rate-limited'}, 'too-far-ahead': {'blockedUntil': now_s + 86_401, 'error': 'rate-limited'}, 'fractional': {'blockedUntil': now_s + 0.5, 'error': 'timeout'},
        'unknown-error': {'blockedUntil': now_s + 20, 'error': 'api-error'}, 'null-error': {'blockedUntil': now_s + 20, 'error': None}, 'text-deadline': {'blockedUntil': str(now_s + 20)},
        'extra-keys': {'blockedUntil': now_s + 20, 'error': 'timeout', 'owner': 'x'}, 'array': [], 'empty': '', 'not-json': 'locked',
    }
    for name, lock in locks.items():
        for age in (0, 29, 30, 31):
            add(f'lock/{name}/age{age}', {**credentials(), **usage_state('lock', lock, age_s=age)})
        add(f'lock/{name}/stale-cache', {**credentials(), **usage_state('lock', lock, age_s=10), **usage_state('json', good, age_s=400)})
        add(f'lock/{name}/no-login', usage_state('lock', lock, age_s=10))

    source = json.dumps([None, '__HOME__/.claude'], separators=(',', ':'))
    backoffs = {
        'active': {'blockedUntil': now_s + 10, 'source': source}, 'at-limit': {'blockedUntil': now_s + 30, 'source': source}, 'too-far': {'blockedUntil': now_s + 31, 'source': source},
        'expired': {'blockedUntil': now_s, 'source': source}, 'other-source': {'blockedUntil': now_s + 10, 'source': json.dumps([None, '/elsewhere'], separators=(',', ':'))},
        'spaced-source': {'blockedUntil': now_s + 10, 'source': json.dumps([None, '__HOME__/.claude'])}, 'no-source': {'blockedUntil': now_s + 10}, 'text-deadline': {'blockedUntil': 'soon', 'source': source}, 'not-json': 'x',
    }
    for name, backoff in backoffs.items():
        add(f'backoff/{name}/login', {**credentials(), **usage_state('credentials.lock', backoff)})
        add(f'backoff/{name}/no-login', usage_state('credentials.lock', backoff))
        add(f'backoff/{name}/login-stale-cache', {**credentials(), **usage_state('credentials.lock', backoff), **usage_state('json', good, age_s=400)})
    profile = '__HOME__/profile'
    add('profile/config-dir', {'profile/.credentials.json': {'claudeAiOauth': {'accessToken': 'access-token-1'}}}, env={'CLAUDE_CONFIG_DIR': profile})
    add('profile/config-dir-no-login', {}, env={'CLAUDE_CONFIG_DIR': profile})
    add('profile/secure-storage-dir', {}, env={'CLAUDE_CONFIG_DIR': profile, 'CLAUDE_SECURESTORAGE_CONFIG_DIR': 'other-name'})
    add('profile/empty-secure-storage-dir', {}, env={'CLAUDE_CONFIG_DIR': profile, 'CLAUDE_SECURESTORAGE_CONFIG_DIR': ''})

    proxies = {'excluded-host': {'NO_PROXY': 'example.com, api.anthropic.com:443'}, 'excluded-domain': {'no_proxy': '.anthropic.com'}, 'excluded-star': {'NO_PROXY': '*'}, 'wrong-port': {'NO_PROXY': 'api.anthropic.com:80'},
               'other-domain': {'NO_PROXY': 'thropic.com,*.example.com'}, 'bare-host-port': {'HTTPS_PROXY': '127.0.0.1:9'}, 'trailing-slash': {'HTTPS_PROXY': ' http://127.0.0.1:9/ '}}
    for name, proxy_env in proxies.items():
        # An excluded host would go straight to the real API, so these have no login to go with.
        login = {} if name.startswith('excluded') else credentials()
        add(f'proxy/{name}', login, env=proxy_env)
    return cases


API_ENV = {'HTTPS_PROXY': '__API_PROXY__', 'NODE_EXTRA_CA_CERTS': '__API_CA__'}


def usage_api_scenarios():
    """What the fake usage API answers, by the name a case's access token starts with."""
    from fake_api import chunked_answer, json_answer

    def http_date(seconds):
        import datetime
        return datetime.datetime.fromtimestamp(seconds, datetime.timezone.utc).strftime('%a, %d %b %Y %H:%M:%S GMT')

    def api_time(seconds):
        import datetime
        return datetime.datetime.fromtimestamp(seconds, datetime.timezone.utc).strftime('%Y-%m-%dT%H:%M:%S.632601+00:00')

    now_s = NOW_MS / 1000
    session, weekly = {'utilization': 37.5, 'resets_at': iso(7200)}, {'utilization': 12, 'resets_at': iso(300_000)}
    flat = {'five_hour': session, 'seven_day': weekly, 'seven_day_sonnet': None, 'seven_day_opus': {'utilization': 4.25, 'resets_at': iso(200_000)}, 'seven_day_oauth_apps': None, 'iguana_necktie': None,
            'extra_usage': {'is_enabled': True, 'monthly_limit': 5000, 'used_credits': 1234.5, 'utilization': 24.69, 'currency': 'USD'}}
    limits_shape = {'limits': [{'kind': None}, {'kind': 'other', 'percent': 1}, {'kind': 'session', 'percent': 55, 'resets_at': iso(4000)}, {'kind': 'session', 'percent': 99, 'resets_at': iso(1)},
                               {'kind': 'weekly_all', 'percent': 20.5, 'resets_at': iso(90_000)}, {'kind': 'weekly_scoped', 'percent': 0, 'resets_at': None, 'scope': {'model': {'display_name': 'Claude Fable'}}},
                               {'kind': 'weekly_scoped', 'percent': 7, 'resets_at': iso(80_000), 'scope': {'model': {'display_name': 'SONNET 5'}}}, {'kind': 'weekly_scoped', 'percent': 9, 'scope': 5},
                               {'kind': 'weekly_scoped', 'percent': 3, 'scope': {'model': {'display_name': 5}}}, {'kind': 'weekly_scoped', 'percent': 2, 'scope': {'model': None}}]}
    bodies = {
        'flat': flat,
        'limits': limits_shape,
        'limits-over-nulls': {'five_hour': None, 'seven_day': None, **limits_shape},
        'placeholders': {'limits': [{'kind': 'session', 'percent': 0, 'resets_at': None}, {'kind': 'weekly_all', 'percent': 3, 'resets_at': None}]},
        'reset-from-bucket': {'five_hour': {'resets_at': iso(5000)}, 'seven_day': {'utilization': None, 'resets_at': None}, 'limits': [{'kind': 'session', 'percent': 31}, {'kind': 'weekly_all', 'percent': 0, 'resets_at': iso(7000)}]},
        'null-buckets': {'five_hour': None, 'seven_day': None},
        'session-only': {'five_hour': {'utilization': 100, 'resets_at': iso(600)}},
        'weekly-only': {'seven_day': {'utilization': 64.449}},
        'no-windows': {'extra_usage': {'is_enabled': False}},
        'text-percent': {'five_hour': {'utilization': '37'}, 'seven_day': weekly},
        'numeric-reset': {'five_hour': {'utilization': 37, 'resets_at': 5}, 'seven_day': weekly},
        'array-bucket': {'five_hour': [], 'seven_day': weekly},
        'bad-limit': {**flat, 'limits': [5]},
        'bad-limit-kind': {**flat, 'limits': [{'kind': 5}]},
        'bad-limits': {**flat, 'limits': {}},
        'bad-extra': {**flat, 'extra_usage': {'is_enabled': 'yes'}},
        'bad-opus': {**flat, 'seven_day_opus': 5},
        'array': [],
        'null': None,
        'odd-values': {'five_hour': {'utilization': 1e21, 'resets_at': 'tomorrow'}, 'seven_day': {'utilization': 0.1 + 0.2, 'resets_at': iso(9000, 'z')}, 'extra_usage': {'currency': chr(0x20ac) + chr(0x1f600), 'used_credits': -0.0}},
        'negative': {'five_hour': {'utilization': -5, 'resets_at': iso(-10)}, 'seven_day': {'utilization': 250, 'resets_at': iso(-1)}},
    }
    scenarios = {name: (lambda _, body=body: json_answer(body)) for name, body in bodies.items()}
    scenarios.update({
        'chunked': lambda _: chunked_answer(flat),
        'not-json': lambda _: json_answer(b'<html>not json</html>'),
        'empty': lambda _: json_answer(b''),
        'invalid-utf8': lambda _: json_answer(b'{"five_hour":{"utilization":5},"extra_usage":{"currency":"\xff\xfe"}}'),
        '429-seconds': lambda _: json_answer({'error': 'slow down'}, '429 Too Many Requests', ['Retry-After: 120']),
        '429-padded': lambda _: json_answer(b'', '429 Too Many Requests', ['Retry-After:   045  ']),
        '429-zero': lambda _: json_answer(b'', '429 Too Many Requests', ['Retry-After: 0']),
        '429-none': lambda _: json_answer(b'', '429 Too Many Requests'),
        '429-words': lambda _: json_answer(b'', '429 Too Many Requests', ['Retry-After: soon']),
        '429-fraction': lambda _: json_answer(b'', '429 Too Many Requests', ['Retry-After: 1.5']),
        '429-date': lambda _: json_answer(b'', '429 Too Many Requests', [f'Retry-After: {http_date(now_s + 90)}']),
        '429-date-passed': lambda _: json_answer(b'', '429 Too Many Requests', [f'Retry-After: {http_date(now_s - 90)}']),
        '429-iso-date': lambda _: json_answer(b'', '429 Too Many Requests', [f'Retry-After: {iso(75.5, "z")}']),
        '429-twice': lambda _: json_answer(b'', '429 Too Many Requests', ['Retry-After: 40', 'Retry-After: 900']),
        '500': lambda _: json_answer(flat, '500 Internal Server Error'),
        '401': lambda _: json_answer({'error': {'type': 'authentication_error'}}, '401 Unauthorized'),
        '204': lambda _: b'HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n',
        '302': lambda _: b'HTTP/1.1 302 Found\r\nLocation: https://api.anthropic.com/api/oauth/usage2\r\nContent-Length: 0\r\nConnection: close\r\n\r\n',
        'hangup': lambda _: b'',
        'silent': 7,
        'now': lambda arrived: json_answer({'five_hour': {'utilization': 37.5, 'resets_at': api_time(arrived + 7200)}, 'seven_day': {'utilization': 12, 'resets_at': api_time(arrived + 300_000)}}),
        '429-now': lambda _: json_answer(b'', '429 Too Many Requests', ['Retry-After: 120']),
    })
    return scenarios


def usage_api_cases():
    """The usage fetch reaching an API: what each answer becomes on screen and in the cache and lock files."""
    cases = []
    stale = usage_state('json', {'sessionUsage': 61.5, 'sessionResetAt': iso(7200), 'weeklyUsage': 12, 'weeklyResetAt': iso(300_000), 'tokenHash': token_hash('refresh-token-1')}, age_s=400)
    for name in usage_api_scenarios():
        if name in ('now', '429-now'):
            continue
        login = credentials(access=f'{name}~__ASKER__')
        cases.append(case(f'usage-api/{name}', [FETCH_LINE], files=login, env=API_ENV, width='900'))
        cases.append(case(f'usage-api/{name}/stale-cache', [FETCH_LINE], files={**login, **stale}, env=API_ENV, width='900'))
    idle = {'transcripts/t.jsonl': jsonl([assistant(-2000, 'm1', usage(1, 2))])}
    for name in ('flat', 'limits', 'negative', 'session-only', '500', '429-seconds'):
        login = credentials(access=f'{name}~__ASKER__')
        cases.append(case(f'usage-api/{name}/idle-session', [FETCH_LINE], payload={**limits(25, 7200, 11, 300_000), 'transcript_path': '__HOME__/transcripts/t.jsonl'}, files={**login, **idle}, env=API_ENV, width='900'))
        cases.append(case(f'usage-api/{name}/only-session', [[item('session-usage'), sep(), command(USAGE_FILES)]], files=login, env=API_ENV, width='900'))
        cases.append(case(f'usage-api/{name}/only-timer', [[item('reset-timer'), sep(), command(USAGE_FILES)]], files=login, env=API_ENV, width='900'))
    cases.append(case('usage-api/untrusted', [FETCH_LINE], files=credentials(access='flat~__ASKER__'), env={'HTTPS_PROXY': '__API_PROXY__'}, width='900'))
    cases.append(case('usage-api/unverified', [FETCH_LINE], files=credentials(access='flat~__ASKER__'), env={'HTTPS_PROXY': '__API_PROXY__', 'NODE_TLS_REJECT_UNAUTHORIZED': '0'}, width='900'))
    cases.append(case('usage-api/missing-authority-file', [FETCH_LINE], files=credentials(access='flat~__ASKER__'), env={'HTTPS_PROXY': '__API_PROXY__', 'NODE_EXTRA_CA_CERTS': '/nonexistent/ca.pem'}, width='900'))
    cases.append(case('usage-api/empty-authority-file', [FETCH_LINE], files={**credentials(access='flat~__ASKER__'), 'empty.pem': 'nothing here'}, env={'HTTPS_PROXY': '__API_PROXY__', 'NODE_EXTRA_CA_CERTS': '__HOME__/empty.pem'}, width='900'))
    line = [item('session-usage'), sep(), item('weekly-usage'), sep(), item('reset-timer')]
    dead = {'HTTPS_PROXY': 'http://127.0.0.1:9'}
    for name in ('now', '429-now'):
        cases.append({**case(f'usage-shared/{name}', [line], files=credentials(access=f'{name}~__ASKER__')), 'shared_cache': True, 'realtime': True, 'shared_env': (API_ENV, dead)})
    return cases


def payload_widget_cases():
    """Widgets that print one field of the status payload."""
    cases = []
    def u(*parts):
        return ''.join(part if isinstance(part, str) else chr(part) for part in parts)

    labels = [{}, {'rawValue': True}, {'metadata': {'label': 'L='}}, {'metadata': {'label': ''}, 'color': 'red', 'bold': True}]
    styles = ['default', 'Explanatory', '', u(0x1f600, ' style'), None, 'ABSENT', 'NO-OBJECT']
    for index, style in enumerate(styles):
        payload = {} if style == 'NO-OBJECT' else {'output_style': None} if style is None else {'output_style': {} if style == 'ABSENT' else {'name': style}}
        line = [item('output-style', id=f'o{position}', **options) for position, options in enumerate(labels + [{'metadata': {'hide': 'default-value'}}, {'metadata': {'hide': 'zero, default-value', 'label': 'S:'}, 'rawValue': True}])]
        cases.append(case(f'payload/output-style/{index}', [line], payload=payload, width='200'))
    for index, version in enumerate(['2.1.300', '', None, 'ABSENT', u('v', 0x4e2d), ' 1 ']):
        payload = {} if version == 'ABSENT' else {'version': version}
        cases.append(case(f'payload/version/{index}', [[item('version', id=f'v{position}', **options) for position, options in enumerate(labels)], [item('version', id='min')]], payload=payload, settings={'minimalistMode': index % 2 == 1}))
    formats = [None, 'icon-dash-letter', 'icon-letter', 'icon', 'letter', 'word', 'bogus', '']
    for index, mode in enumerate(['NORMAL', 'INSERT', 'VISUAL', 'visual', 'normal', '', u(0xe9, 'x'), 'V-LINE', 'ABSENT', 'NO-OBJECT', None]):
        payload = {} if mode == 'NO-OBJECT' else {'vim': None} if mode is None else {'vim': {} if mode == 'ABSENT' else {'mode': mode}}
        line = []
        for position, format_name in enumerate(formats):
            for nerd in ('', 'true', 'false'):
                metadata = {key: value for key, value in (('format', format_name), ('nerdFont', nerd)) if value not in (None, '') or (key == 'format' and value == '')}
                line += [item('vim-mode', id=f'm{position}{nerd}', metadata=metadata, rawValue=position % 2 == 0), sep()]
        cases.append(case(f'payload/vim-mode/{index}', [line[:-1]], payload=payload, width='400'))
    for index, fast in enumerate([True, False, None, 'ABSENT', 'yes', 1, 0]):
        payload = {} if fast == 'ABSENT' else {'fast_mode': fast}
        line = []
        for position, format_name in enumerate([None, 'icon-text', 'icon', 'text', 'word', 'bogus']):
            for raw in (False, True):
                for nerd in ('', 'true'):
                    metadata = {key: value for key, value in (('format', format_name), ('nerdFont', nerd)) if value}
                    line += [item('fast-mode', id=f'f{position}{raw}{nerd}', metadata=metadata, rawValue=raw), sep()]
        cases.append(case(f'payload/fast-mode/{index}', [line[:-1], [item('fast-mode', metadata={'hide': 'off'}), sep(), item('fast-mode', id='b', metadata={'hide': 'off', 'format': 'word'}, rawValue=True), text('|')]], payload=payload, width='500'))
        cases.append(case(f'payload/fast-mode/{index}/narrow', [line[:9]], payload=payload, width='30'))
    worktrees = [{'name': 'feature-x', 'path': '/w/x', 'branch': 'wt-feature-x', 'original_cwd': '/repo', 'original_branch': 'main'}, {}, {'name': '', 'branch': u(0x4e2d, '/', 0x1f600)}, None, 'ABSENT']
    for index, worktree in enumerate(worktrees):
        payload = {} if worktree == 'ABSENT' else {'worktree': worktree}
        line = [item('worktree-mode'), sep(), item('worktree-mode', id='raw', rawValue=True), sep(), item('worktree-mode', id='symbol', character='WT'), sep(), item('worktree-mode', id='none', character=''), sep(),
                item('worktree-name'), sep(), item('worktree-name', id='raw-name', rawValue=True, metadata={'label': 'x'}), sep(), item('worktree-branch'), sep(), item('worktree-original-branch'), text('|end')]
        cases.append(case(f'payload/worktree/{index}', [line], payload=payload, width='200'))
        cases.append(case(f'payload/worktree/{index}/minimalist', [line], payload=payload, width='200', settings={'minimalistMode': True}))
    width_line = [item('terminal-width'), sep(), item('terminal-width', id='raw', rawValue=True), sep(), item('terminal-width', id='label', metadata={'label': 'W'})]
    for width in ('80', '1', '0', '-5', '300', 'abc', ' 120 ', '12.9'):
        cases.append(case(f'payload/terminal-width/{width!r}', [width_line], width=width))
        cases.append(case(f'payload/terminal-width/columns/{width!r}', [width_line], width=None, env={'COLUMNS': width}))
    cases.append(no_terminal('payload/terminal-width/no-terminal', [width_line]))
    return cases


def context_cache_cases():
    """The context size widgets, the cache widgets, the Nerd Font compaction
    icon, and items whose color is the empty string."""
    cases = []
    labels = [{}, {'rawValue': True}, {'metadata': {'label': 'L='}}]
    size_line = [item(kind, id=f'{kind}{position}', **options) for kind in ('context-length', 'context-window') for position, options in enumerate(labels)]
    cache_options = [{}, {'rawValue': True}, {'metadata': {'hide': 'empty'}}, {'metadata': {'cacheScopeSession': 'true'}},
                     {'rawValue': True, 'metadata': {'cacheScopeSession': 'true', 'hide': 'zero, empty'}}, {'metadata': {'cacheScopeSession': 'false', 'label': 'C '}},
                     {'metadata': {'cacheScopeSession': 'yes', 'hide': 'zero'}}]
    cache_line = [item(kind, id=f'{kind}{position}', **options) for kind in ('cache-read', 'cache-write') for position, options in enumerate(cache_options)]
    transcripts = ('simple', 'big-numbers', 'compaction-last', 'compaction', 'empty', 'odd-shapes', 'in-flight', 'sidechain')
    files = {f'transcripts/{name}.jsonl': {'content': TRANSCRIPTS[name]} for name in transcripts}
    payloads = {
        **CONTEXT_PAYLOADS,
        'object-zero': {'context_window': {'context_window_size': 200_000, 'current_usage': usage(0, 0, 0, 0)}},
        'object-empty': {'context_window': {'context_window_size': 200_000, 'current_usage': {}}},
        'object-read-only': {'context_window': {'context_window_size': 1_000_000, 'current_usage': {'cache_read_input_tokens': 85_000}}},
        'object-write-only': {'context_window': {'context_window_size': 200_000, 'current_usage': usage(0, 7, 0, 999)}},
        'object-thirds': {'context_window': {'context_window_size': 200_000, 'current_usage': usage(1, 0, 1, 1)}},
        'object-millions': {'context_window': {'context_window_size': 2_000_000, 'current_usage': usage(999_949, 1, 999_950, 1_534_000)}},
        'object-negative': {'context_window': {'context_window_size': 200_000, 'current_usage': usage(-5, 0, 1200, -1)}},
        'object-fraction': {'context_window': {'context_window_size': 200_000, 'current_usage': usage(1000.5, 0, 2000.25, 0)}},
        'window-fraction': {'context_window': {'context_window_size': 200_000.5, 'current_usage': 5}},
        'window-small': {'context_window': {'context_window_size': 999, 'current_usage': 5}},
        'window-million': {'context_window': {'context_window_size': 999_950, 'current_usage': 999_949}},
        'model-only': {'model': {'id': 'claude-fable-5-2', 'display_name': 'Fable 5.2'}},
        'model-1m': {'model': {'display_name': 'Opus 4.1 (1M context)'}},
    }
    for payload_name, payload in payloads.items():
        for transcript in (None,) + transcripts:
            full = dict(payload) if transcript is None else {**payload, 'transcript_path': f'__HOME__/transcripts/{transcript}.jsonl'}
            cases.append(case(f'context-size/{payload_name}/{transcript}', [size_line, cache_line], payload=full, files=files, width='300', settings={'defaultSeparator': '|'}))
    for name, extra in (('minimalist', {'minimalistMode': True}), ('padding', {'defaultPadding': ' ', 'inheritSeparatorColors': True}), ('level0', {'colorLevel': 0}), ('level3', {'colorLevel': 3})):
        full = {**payloads['object'], 'transcript_path': '__HOME__/transcripts/simple.jsonl'}
        cases.append(case(f'context-size/settings/{name}', [size_line, cache_line], payload=full, files=files, width='300', settings={'defaultSeparator': '|', **extra}))
    cases.append(case('context-size/missing-transcript', [size_line, cache_line], payload={'transcript_path': '__HOME__/transcripts/nope.jsonl'}, width='300'))
    cases.append(case('context-size/env-override', [size_line], payload=payloads['object'], width='300', env={'CCSTATUSLINE_CONTEXT_WINDOW_SIZE': '1m'}))
    # The layout these widgets were ported for.
    mine = [[item('context-bar', color='brightBlue', bold=True, metadata={'display': 'slider-only'}), sep(character=' '), item('context-length', rawValue=True, merge=True, color='brightBlue'),
             text('/', color='brightBlue', merge=True), item('context-window', rawValue=True, color='brightBlue'), flex(),
             item('compaction-counter', color='brightCyan', bold=True, metadata={'showReclaimed': 'false', 'showTriggers': 'false', 'nerdFont': 'true', 'hide': 'zero'})],
            [text('Cache:   ', color='green', bold=True), item('cache-read', bold=True, rawValue=True, metadata={'hide': 'empty'}), sep(character='|'),
             item('cache-write', color='brightGreen', bold=True, rawValue=True, metadata={'cacheScopeSession': 'false', 'hide': 'empty'}), flex(),
             item('current-working-dir', color='', bold=True, rawValue=True, metadata={'fishStyle': 'true'})]]
    for payload_name in ('object', 'number', 'percent', 'none', 'object-zero', 'object-millions'):
        for transcript in ('simple', 'compaction'):
            full = {**payloads[payload_name], 'cwd': '/home/user/work/WebApp', 'transcript_path': f'__HOME__/transcripts/{transcript}.jsonl'}
            for width in ('200', '40'):
                cases.append(case(f'context-size/layout/{payload_name}/{transcript}/{width}', mine, payload=full, files=files, width=width, settings={'flexMode': 'full', 'colorLevel': 2}))

    nerd = [{'nerdFont': 'true'}, {'nerdFont': 'true', 'showTriggers': 'true', 'showReclaimed': 'true'}, {'nerdFont': 'true', 'hide': 'zero'}, {'nerdFont': 'true', 'format': 'number'},
            {'nerdFont': 'true', 'format': 'text-and-number'}, {'nerdFont': 'true', 'format': 'bogus'}, {'nerdFont': 'true', 'format': ''}, {'nerdFont': 'true', 'metric': 'auto'},
            {'nerdFont': 'true', 'metric': 'reclaimed'}, {'nerdFont': 'false'}, {'nerdFont': 'TRUE'}, {'nerdFont': 'true', 'format': 'icon-space-number'}]
    nerd_line = [item('compaction-counter', id=f'n{index}', metadata=metadata, rawValue=index % 2 == 1) for index, metadata in enumerate(nerd)]
    for name in ('empty', 'simple', 'compaction', 'compaction-last', 'odd-shapes'):
        payload = {'transcript_path': f'__HOME__/transcripts/{name}.jsonl'}
        for padding, default_separator in itertools.product((None, ' '), (None, '|', ' ')):
            settings = {key: value for key, value in (('defaultPadding', padding), ('defaultSeparator', default_separator)) if value is not None}
            cases.append(case(f'compaction-nerd/{name}/pad={padding!r}/sep={default_separator!r}', [nerd_line], payload=payload, files=files, width='300', settings=settings))
        icon = item('compaction-counter', metadata={'nerdFont': 'true'})
        for width in ('1', '6', '7', '8', '9', '12', '30'):
            cases.append(case(f'compaction-nerd/{name}/width/{width}', [[icon, sep(character=' '), text('after', merge=True), icon, flex(), {**icon, 'id': 'end', 'backgroundColor': 'bgBlue', 'bold': True}]], payload=payload, files=files, width=width))
    cases.append(no_terminal('compaction-nerd/no-terminal', [[item('compaction-counter', metadata={'nerdFont': 'true'}), flex(), text('z')]]))

    effort = {'effort': {'level': 'high'}, 'model': 'opus'}
    empty_line = [text('alpha', color=''), sep(color=''), text('beta', color='', bold=True), sep(), item('model', color=''), sep(character='-', color='', bold=True), text('(p) q', color='', dim='parens'),
                  sep(character=','), item('thinking-effort', color='', metadata={'levelColors': 'true'}), flex(), text('end', color='', backgroundColor='bgCyan'), text('m', color='', merge=True), text('n', color='', dim=True)]
    overrides = [{}, {'inheritSeparatorColors': True}, {'defaultSeparator': '|'}, {'defaultSeparator': '|', 'inheritSeparatorColors': True}, {'overrideForegroundColor': 'green'},
                 {'overrideBackgroundColor': 'bgMagenta', 'defaultPadding': ' '}, {'defaultPadding': ' ', 'inheritSeparatorColors': True, 'defaultSeparator': '-'}, {'globalBold': True}, {'minimalistMode': True}]
    for level, (index, override) in itertools.product((0, 1, 2, 3), enumerate(overrides)):
        cases.append(case(f'empty-color/level{level}/{index}', [empty_line, [text('only', color='')]], payload=effort, width='120', settings={'colorLevel': level, **override}))
    cases.append(no_terminal('empty-color/no-terminal', [empty_line], payload=effort))
    cases.append(case('empty-color/command', [[command('printf "\\033[31mred\\033[0m plain"', color='', preserveColors=True), sep(), command('echo out', id='c2', color='')]]))
    for index, override in enumerate(({}, {'overrideBackgroundColor': 'bgBlue'}, {'overrideForegroundColor': 'red', 'defaultPadding': ' '}, {'globalBold': True})):
        cases.append(case(f'empty-color/command-background/{index}', [[command('printf "\\033[31mred\\033[0m plain"', color='', backgroundColor='', preserveColors=True, bold=True), sep(),
                                                                     command('printf "\\033[32mgreen\\033[0m tail"', id='c2', backgroundColor='', preserveColors=True, maxWidth=7), sep(), command('echo out', id='c3', backgroundColor='')]], settings=override))
    background_line = [text('alpha', backgroundColor=''), sep(backgroundColor=''), text('beta', color='', backgroundColor=''), sep(color='', backgroundColor=''), item('model', backgroundColor='', bold=True), flex(), text('end')]
    for index, override in enumerate(overrides):
        cases.append(case(f'empty-color/background/{index}', [background_line], payload=effort, width='120', settings=override))
    return cases


def all_cases():
    cases = layout_cases() + widget_cases() + transcript_cases() + effort_cases() + git_cases() + usage_cases() + command_cases() + unicode_cases() + block_cases() + usage_fetch_cases() + usage_api_cases() + payload_widget_cases() + context_cache_cases()
    names = [entry['name'] for entry in cases]
    assert len(names) == len(set(names)), 'duplicate case names'
    return cases
