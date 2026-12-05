#!/usr/bin/env node
// Derives the Unicode tables and golden vectors the Rust text-width code is
// checked against, from the code and Unicode data the original itself runs
// on: its bundled string-width, emoji-regex and get-east-asian-width, and
// this Node's ICU.
//
//   node tools/gen-width.cjs <dist/ccstatusline-*.js bundle> <tables.rs> <vectors.tsv>
'use strict';
const fs = require('fs');
const vm = require('vm');

const [bundlePath, tablesPath, vectorsPath] = process.argv.slice(2);
const bundle = fs.readFileSync(bundlePath, 'utf8');
const between = (from, to) => {
    const start = bundle.indexOf(from);
    const end = bundle.indexOf(to, start);
    if (start < 0 || end < 0) {
        throw new Error('bundle section not found: ' + from);
    }
    return bundle.slice(start, end);
};
const context = vm.createContext({
    __commonJS: (define) => { let module; return () => { if (!module) { module = { exports: {} }; define(module.exports, module); } return module.exports; }; },
    __toESM: (module) => ({ default: module }),
    Intl, RegExp, String, Number, Map, Set, Array, Math, Object, TypeError
});
vm.runInContext(between('var require_emoji_regex', '\n});') + '\n});', context);
vm.runInContext(between('// node_modules/ansi-regex/index.js', '// src/utils/claude-service-status.ts'), context);
const emojiRegex = vm.runInContext('require_emoji_regex()', context);
const { eastAsianWidth, getVisibleWidth, truncateStyledText } = context;

const cp = String.fromCodePoint;
const TICK = String.fromCharCode(96);
const segmenter = new Intl.Segmenter();
const segments = (text) => { let count = 0; for (const _ of segmenter.segment(text)) { count++; } return count; };
const ZWJ = cp(0x200d), ACUTE = cp(0x301), KA = cp(0x915), VIRAMA = cp(0x94d), FACE = cp(0x1f600);
const CHOSEONG = cp(0x1100), JUNGSEONG = cp(0x1161), JONGSEONG = cp(0x11a8);
const properties = {
    MARK: /^\p{M}$/u, EXTENDED_PICTOGRAPHIC: /^\p{Extended_Pictographic}$/u, EMOJI_PRESENTATION: /^\p{Emoji_Presentation}$/u,
    DEFAULT_IGNORABLE: /^\p{Default_Ignorable_Code_Point}$/u
};
const FLAGS = ['MARK', 'EXTENDED_PICTOGRAPHIC', 'EMOJI_PRESENTATION', 'DEFAULT_IGNORABLE', 'WIDE', 'EMOJI', 'ATTACHES', 'EXTEND', 'CONTROL', 'PREPEND', 'CONSONANT', 'LINKER', 'CONJUNCT_EXTEND',
    'HANGUL_L', 'HANGUL_V', 'HANGUL_T', 'HANGUL_LV', 'HANGUL_LVT'];
const bit = Object.fromEntries(FLAGS.map((name, index) => [name, 1 << index]));

function flagsOf(code) {
    const character = cp(code);
    let flags = 0;
    for (const [name, regex] of Object.entries(properties)) {
        if (regex.test(character)) { flags |= bit[name]; }
    }
    if (eastAsianWidth(code) === 2) { flags |= bit.WIDE; }
    if (emojiRegex().test(character)) { flags |= bit.EMOJI; }
    const control = segments(character + ACUTE) === 2;
    const attaches = segments('a' + character) === 1;
    if (control) { flags |= bit.CONTROL; }
    if (attaches) { flags |= bit.ATTACHES; }
    if (attaches && segments(FACE + character + ZWJ + FACE) === 1) { flags |= bit.EXTEND; }
    if (!control && !attaches && segments(character + 'a') === 1) { flags |= bit.PREPEND; }
    if (!control && !attaches && segments(KA + VIRAMA + character) === 1) { flags |= bit.CONSONANT; }
    if (attaches && segments(KA + character + KA) === 1) { flags |= bit.LINKER; }
    if (attaches && segments(KA + VIRAMA + character + KA) === 1) { flags |= bit.CONJUNCT_EXTEND; }
    if (!control && !attaches && !(flags & bit.PREPEND)) {
        // Hangul syllable parts, told apart by which neighbours they join.
        const afterL = segments(CHOSEONG + character) === 1, beforeV = segments(character + JUNGSEONG) === 1;
        if (segments(character + CHOSEONG) === 1) {
            flags |= bit.HANGUL_L;
        } else if (afterL && beforeV && segments(JUNGSEONG + character) === 1) {
            flags |= bit.HANGUL_V;
        } else if (segments(JUNGSEONG + character) === 1) {
            flags |= bit.HANGUL_T;
        } else if (afterL) {
            flags |= beforeV ? bit.HANGUL_LV : bit.HANGUL_LVT;
        }
    }
    return flags;
}

const ranges = [];
for (let code = 0; code <= 0x10ffff; code++) {
    if (code >= 0xd800 && code <= 0xdfff) { continue; }
    const flags = flagsOf(code);
    const last = ranges[ranges.length - 1];
    if (last && last[2] === flags && last[1] === code - 1) { last[1] = code; } else if (flags) { ranges.push([code, code, flags]); }
}

// Flags: which pairs of regional indicators the emoji pattern accepts.
const RI = 0x1f1e6;
const flagRows = [];
for (let first = 0; first < 26; first++) {
    let row = 0;
    for (let second = 0; second < 26; second++) {
        if (emojiRegex().test(cp(RI + first) + cp(RI + second))) { row |= 1 << second; }
    }
    flagRows.push(row >>> 0);
}

// The Rust code tests a grapheme for an emoji by its parts: one EMOJI
// character, a keycap sequence, or a flag pair. Check that reading against
// the pattern itself before trusting it.
const hasFlag = (code, flag) => ranges.some(([start, end, flags]) => code >= start && code <= end && (flags & flag));
function emojiByParts(text) {
    const codes = Array.from(text, (character) => character.codePointAt(0));
    return codes.some((code, index) => {
        const next = codes[index + 1], afterNext = codes[index + 2];
        const keycapBase = code === 0x23 || code === 0x2a || (code >= 0x30 && code <= 0x39);
        const isIndicator = (value) => value >= RI && value < RI + 26;
        return hasFlag(code, bit.EMOJI) || (keycapBase && (next === 0x20e3 || (next === 0xfe0f && afterNext === 0x20e3)))
            || (isIndicator(code) && isIndicator(next) && Boolean(flagRows[code - RI] & (1 << (next - RI))));
    });
}

// GEN_WIDTH_SEED and GEN_WIDTH_SCALE make a different, larger set for a one-off soak.
let seed = Number(process.env.GEN_WIDTH_SEED || 20261205);
const scale = Number(process.env.GEN_WIDTH_SCALE || 1);
const random = () => { seed = (Math.imul(seed, 1103515245) + 12345) & 0x7fffffff; return seed / 0x80000000; };
const pick = (list) => list[Math.floor(random() * list.length)];
const scalar = () => { for (;;) { const code = Math.floor(random() * 0x110000); if (code < 0xd800 || code > 0xdfff) { return code; } } };
const pools = {
    ascii: [0x20, 0x41, 0x62, 0x7e, 0x23, 0x2a, 0x30, 0x39, 0x28, 0x29],
    wide: [0x4e2d, 0x6587, 0x3042, 0xff21, 0xac00, 0x3000, 0x1100, 0x20000, 0x16fe4, 0x1f004, 0x3250],
    emoji: [0x1f600, 0x2764, 0xa9, 0xae, 0x2122, 0x2600, 0x261d, 0x270a, 0x1f44d, 0x1f468, 0x1f469, 0x1f466, 0x1f3f4, 0x26d3, 0x1f525, 0x2640, 0x1f9d1, 0x1f91d, 0x23e9, 0x2b50, 0x3030, 0x1f170, 0x1f1e6, 0x1fae0, 0x1f6dc],
    joiners: [0x200d, 0xfe0f, 0xfe0e, 0x20e3, 0x1f3fb, 0x1f3ff, 0xe0067, 0xe007f, 0xe0100, 0xfe00],
    indicators: [0x1f1fa, 0x1f1f8, 0x1f1e9, 0x1f1ea, 0x1f1ff, 0x1f1e6, 0x1f1fd],
    marks: [0x301, 0x308, 0x20d0, 0x903, 0x102b, 0xbbe, 0x94d, 0x93c, 0xe31, 0xe33, 0xf71, 0xf7f, 0x17d2, 0x17b6, 0x1ab0, 0xfe20, 0x1d165, 0x302e, 0x9be, 0xd4d, 0x1038, 0x11720],
    indic: [0x915, 0x937, 0x94d, 0x200d, 0x200c, 0x995, 0x9cd, 0xb95, 0xbcd, 0xd15, 0xd4d, 0xa95, 0xacd, 0xc15, 0xc4d, 0x1b13, 0x1b44],
    hangul: [0x1100, 0x1161, 0x11a8, 0xac00, 0xac01, 0x115f, 0x1160, 0x3164, 0xffa0, 0xa960, 0xd7b0, 0xd7cb, 0x16d63, 0x16d67, 0xd7a3],
    prepend: [0x600, 0xd4e, 0x110bd, 0x6dd, 0x70f],
    controls: [0x9, 0xa, 0xd, 0x1, 0x7f, 0x85, 0x9c, 0x90, 0x2028, 0xe0001],
    zero: [0x200b, 0x200c, 0x200e, 0xfeff, 0x2060, 0xad, 0x34f, 0x61c, 0x180e, 0xfff0, 0xe0020],
    private: [0xe0b0, 0xe0a0, 0xe0d8, 0xf101, 0xf0001, 0x100000, 0xe0af, 0xe0d7, 0xf8ff],
    narrow: [0xa1, 0x2500, 0x2387, 0x2191, 0x21bb, 0xff71, 0x627, 0xe01, 0xf40, 0x1780, 0x2591, 0xe9, 0x3b1, 0x44f, 0x5d0, 0x2014, 0x2026, 0xfffd, 0x1f100, 0x24c2]
};
const poolNames = Object.keys(pools);
const escapes = ['\x1b[31m', '\x1b[0m', '\x1b[1;38;5;196m', '\x1b]8;;https://example.com\x1b\\', '\x1b]8;;\x1b\\', '\x1b]8;;https://e.com\x07', '\x1b]8;;\x07', '\x1b(B', '\x1b[2K', cp(0x9b) + '1m'];
function randomText(length, withEscapes) {
    let text = '';
    const favourite = pick(poolNames);
    for (let index = 0; index < length; index++) {
        const roll = random();
        if (withEscapes && roll < 0.12) { text += pick(escapes); continue; }
        text += cp(roll < 0.45 ? pick(pools[favourite]) : roll < 0.9 ? pick(pools[pick(poolNames)]) : scalar());
    }
    return text;
}
const hex = (text) => Buffer.from(text, 'utf8').toString('hex');

for (let index = 0; index < 20000; index++) {
    const text = randomText(1 + Math.floor(random() * 5), false);
    if (emojiRegex().test(text) !== emojiByParts(text)) {
        throw new Error('the emoji pattern is not the sum of its parts for ' + hex(text));
    }
}

const vectors = [];
for (let index = 0; index < 9000 * scale; index++) {
    const text = randomText(1 + Math.floor(random() * 9), index % 3 === 0);
    vectors.push(['W', hex(text), getVisibleWidth(text)].join('\t'));
}
for (let index = 0; index < 4000 * scale; index++) {
    const text = randomText(2 + Math.floor(random() * 10), index % 2 === 0);
    const maxWidth = pick([1, 2, 3, 4, 5, 6, 8, 2.5, 4.5, 11]);
    const ellipsis = random() < 0.6;
    vectors.push(['T', hex(text), maxWidth, ellipsis ? 1 : 0, hex(truncateStyledText(text, maxWidth, { ellipsis }))].join('\t'));
}
for (let index = 0; index < 6000 * scale; index++) {
    const text = randomText(1 + Math.floor(random() * 10), false);
    vectors.push(['G', hex(text), Array.from(segmenter.segment(text), (part) => Buffer.byteLength(part.segment)).join(',')].join('\t'));
}
fs.writeFileSync(vectorsPath, vectors.join('\n') + '\n');

function chunk(list, size) { const rows = []; for (let index = 0; index < list.length; index += size) { rows.push(list.slice(index, index + size)); } return rows; }
const descriptions = {
    MARK: 'General category Mark.', EXTENDED_PICTOGRAPHIC: 'Extended_Pictographic.', EMOJI_PRESENTATION: 'Emoji_Presentation.', DEFAULT_IGNORABLE: 'Default_Ignorable_Code_Point.',
    WIDE: 'East Asian wide or fullwidth: two columns.', EMOJI: 'Matches the emoji pattern on its own.', ATTACHES: 'Never starts a grapheme after an ordinary character (Extend, ZWJ, SpacingMark).',
    EXTEND: 'Grapheme_Cluster_Break=Extend.', CONTROL: 'A grapheme of its own (Control, CR, LF).', PREPEND: 'Grapheme_Cluster_Break=Prepend.',
    CONSONANT: 'Indic_Conjunct_Break=Consonant.', LINKER: 'Indic_Conjunct_Break=Linker.', CONJUNCT_EXTEND: 'Indic_Conjunct_Break=Extend or Linker.',
    HANGUL_L: 'Hangul leading consonant.', HANGUL_V: 'Hangul vowel.', HANGUL_T: 'Hangul trailing consonant.', HANGUL_LV: 'Hangul syllable without a trailing consonant.',
    HANGUL_LVT: 'Hangul syllable with a trailing consonant.'
};
const version = bundle.match(/PACKAGE_VERSION = "([^"]+)"/)[1];
const lines = [
    '//! Unicode properties as the original sees them. Generated by',
    '//! ' + TICK + 'tools/gen-width.cjs' + TICK + ' from the ccstatusline ' + version + ' bundle on Node ' + process.version + ' (Unicode ' + process.versions.unicode + ', ICU ' + process.versions.icu + ');',
    '//! do not edit by hand.',
    '',
    ...FLAGS.map((name, index) => '/// ' + descriptions[name] + '\npub const ' + name + ': u32 = 1 << ' + index + ';'),
    '',
    '/// Inclusive code point ranges and the properties every code point in each has.',
    '#[rustfmt::skip]',
    'pub static RANGES: [(u32, u32, u32); ' + ranges.length + '] = [',
    ...chunk(ranges.map(([start, end, flags]) => '(0x' + start.toString(16) + ', 0x' + end.toString(16) + ', ' + flags + '),'), 6).map((row) => '    ' + row.join(' ')),
    '];',
    '',
    '/// For each first regional indicator, a bit per second one that completes a flag.',
    '#[rustfmt::skip]',
    'pub const FLAG_PAIRS: [u32; 26] = [' + flagRows.map((row) => '0x' + row.toString(16)).join(', ') + '];',
    ''
];
fs.writeFileSync(tablesPath, lines.join('\n'));
console.log('ranges', ranges.length, 'vectors', vectors.length, 'version', version);
