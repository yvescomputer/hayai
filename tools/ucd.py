#!/usr/bin/env python3
"""Packs the Unicode properties text layout needs into src/text/ucd.bin and src/text/ucd.rs.

usage: tools/ucd.py <folder with the Unicode Character Database files>
Files: Scripts LineBreak EastAsianWidth DerivedCoreProperties BidiBrackets DerivedBidiClass DerivedGeneralCategory
GraphemeBreakProperty WordBreakProperty emoji-data PropertyValueAliases (.txt, from unicode.org/Public/<version>/ucd)."""
import re, struct, sys, os
D = sys.argv[1]
N = 0x110000

def rows(f):
    for l in open(f'{D}/{f}.txt', encoding='utf8'):
        l = l.split('#')[0].strip()
        if l:
            yield [x.strip() for x in l.split(';')]

def span(s):
    a, _, b = s.partition('..')
    return range(int(a, 16), int(b or a, 16) + 1)

def prop(f, default, pick=lambda r: r[1], missing=False):
    out = [default] * N
    if missing:
        for l in open(f'{D}/{f}.txt', encoding='utf8'):
            m = re.match(r'# @missing: (\S+); (\S+)', l)
            if m:
                v = missing.get(m[2], m[2]) if isinstance(missing, dict) else m[2]
                for c in span(m[1]):
                    out[c] = v
    for r in rows(f):
        v = pick(r)
        if v is not None:
            for c in span(r[0]):
                out[c] = v
    return out

LB = 'AL BK CR LF NL SP ZW WJ GL CM ZWJ OP OPe CL CP CPe EX SY IS QU QUi QUf BA HH HY NS BB B2 CB HL NU PR PO IN ID EB EM JL JV JT H2 H3 RI AK AP AS VF VI DC'.split()
GCB = 'Other CR LF Control Extend ZWJ Regional_Indicator Prepend SpacingMark L V T LV LVT'.split()
WB = 'Other CR LF Newline Extend ZWJ Format Katakana Hebrew_Letter ALetter Single_Quote Double_Quote MidNumLet MidLetter MidNum Numeric ExtendNumLet Regional_Indicator WSegSpace'.split()
BIDI = 'L R AL EN ES ET AN CS NSM BN B S WS ON LRE LRO RLE RLO PDF LRI RLI FSI PDI'.split()

names = {}
long_bidi = {}
for r in rows('PropertyValueAliases'):
    if r[0] == 'sc':
        names[r[2]] = r[1]
    if r[0] == 'bc':
        long_bidi[r[2]] = r[1]
gc = prop('DerivedGeneralCategory', 'Cn')
lb = prop('LineBreak', 'XX', missing=True)
# What the file's header says about characters that do not exist yet.
for a, b, v in [(0x3400, 0x4DBF, 'ID'), (0x4E00, 0x9FFF, 'ID'), (0xF900, 0xFAFF, 'ID'), (0x20000, 0x2FFFD, 'ID'), (0x30000, 0x3FFFD, 'ID'),
                (0x1F000, 0x1F7FF, 'ID'), (0x1F900, 0x1FAFF, 'ID'), (0x1FC00, 0x1FFFD, 'ID'), (0x20A0, 0x20CF, 'PR')]:
    for c in range(a, b + 1):
        if lb[c] == 'XX': lb[c] = v
ea = prop('EastAsianWidth', 'N', missing={'Wide': 'W', 'Neutral': 'N'})
gcb = prop('GraphemeBreakProperty', 'Other')
wb = prop('WordBreakProperty', 'Other')
bidi = prop('DerivedBidiClass', 'L', missing=long_bidi)
script = prop('Scripts', 'Unknown')
emoji = {k: prop('emoji-data', False, lambda r, k=k: True if r[1] == k else None) for k in ['Emoji', 'Emoji_Presentation', 'Extended_Pictographic']}
conj = prop('DerivedCoreProperties', '', lambda r: r[2] if r[1] == 'InCB' else None)

scripts = ['Common', 'Inherited', 'Unknown'] + sorted(set(script) - {'Common', 'Inherited', 'Unknown'})
def record(c):
    l, wide = lb[c], ea[c] in 'FWH' and ea[c] != 'N'
    if l in ('AI', 'SG', 'XX'): l = 'AL'
    if l == 'SA': l = 'CM' if gc[c] in ('Mn', 'Mc') else 'AL'
    if l == 'CJ': l = 'NS'
    if l == 'QU': l = {'Pi': 'QUi', 'Pf': 'QUf'}.get(gc[c], 'QU')
    if l in ('OP', 'CP') and wide: l += 'e'
    if c == 0x25CC: l = 'DC'
    f = (wide * 1 | emoji['Emoji_Presentation'][c] * 2 | emoji['Extended_Pictographic'][c] * 4
         | (conj[c] == 'Linker') * 8 | (conj[c] == 'Consonant') * 16 | (conj[c] == 'Extend') * 32 | emoji['Emoji'][c] * 64
         | (emoji['Extended_Pictographic'][c] and gc[c] == 'Cn') * 128)
    return bytes([LB.index(l), GCB.index(gcb[c]), WB.index(wb[c]), BIDI.index(bidi[c]), scripts.index(script[c]), f])

records, ids, s3, blocks, s2, tops, s1 = [], {}, [], {}, [], {}, []
flat = []
for c in range(N):
    r = record(c)
    if r not in ids:
        ids[r] = len(records); records.append(r)
    flat.append(ids[r])
def dedupe(src, size, out, seen):
    index = []
    for i in range(0, len(src), size):
        b = tuple(src[i:i + size])
        if b not in seen:
            seen[b] = len(out) // size; out.extend(b)
        index.append(seen[b])
    return index
mid = dedupe(flat, 64, s3, blocks)
s1 = dedupe(mid, 16, s2, tops)
assert max(s1) < 256
blob = bytes(s1) + struct.pack(f'<{len(s2)}H', *s2) + struct.pack(f'<{len(s3)}H', *s3) + b''.join(records)
here = os.path.join(os.path.dirname(os.path.abspath(__file__)), '../src/text/')
open(here + 'ucd.bin', 'wb').write(blob)

pairs = [(int(r[0], 16), int(r[1], 16)) for r in rows('BidiBrackets') if r[2] == 'o']
def enum(name, vals):
    fix = {'Other': 'Other'}
    vals = [v.replace('_', '') for v in vals]
    return f'    #[repr(u8)]\n    #[derive(Clone, Copy, PartialEq, Eq, Debug)]\n    pub enum {name} {{ {", ".join(vals)} }}\n'
out = '// Written by tools/ucd.py from Unicode 17. Do not edit.\n#[allow(clippy::upper_case_acronyms, non_camel_case_types, dead_code)]\nmod classes {\n'
out += enum('Lb', LB) + enum('Gcb', GCB) + enum('Wb', WB) + enum('Bidi', BIDI) + '}\npub use classes::*;\n'
out += f'pub const STAGE2: usize = {len(s1)};\npub const STAGE3: usize = {len(s1) + 2 * len(s2)};\npub const RECORDS: usize = {len(s1) + 2 * len(s2) + 2 * len(s3)};\n'
def tag(n): return {'Common': 'Zyyy', 'Inherited': 'Zinh', 'Unknown': 'Zzzz'}.get(n, names[n])
out += f'/// ISO 15924 names; the first three are common, inherited and unknown.\npub static SCRIPTS: [[u8; 4]; {len(scripts)}] = [' + ', '.join(f'*b"{tag(s)}"' for s in scripts) + '];\n'
out += f'/// Opening bracket, closing bracket.\npub static BRACKETS: [(u16, u16); {len(pairs)}] = [' + ', '.join(f'({a:#x}, {b:#x})' for a, b in pairs) + '];\n'
open(here + 'ucd.rs', 'w').write(out)
print(len(records), 'records', len(s3), len(s2), 'bytes', len(blob))
