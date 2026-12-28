#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 bobaknabe (https://github.com/TheHandsomeShr3k). Additional terms: NOTICE
"""picture.py: macht aus dem Metal-Text, den spirv-cross fuer AMDs Bildprogramme schreibt, die Programme, die unsere Bruecke ruft. Es sind eng gefasste Ersetzungen: jede
nennt, wie oft sie passen muss. Passt eine Stelle nicht genau so, bricht der Umwandler ab, statt etwas Falsches zu schreiben. AMDs Text selbst steht hier nirgends."""
import re

from picture_text import HEAD, NETWORK, SPLAT, SPLAT_32, SPLAT_64, WARP

# So heissen die Groessen im Text (HEAD in picture_text.py): was gezeigt und was gerechnet wird, und das Bild von Bewegung und Tiefe dazwischen
DISPLAY, RENDER, MIDDLE = ('RS_W', 'RS_H'), ('RS_RW', 'RS_RH'), ('RS_MW', 'RS_MH')
# Nummer des Schritts: unser Name dafuer
NAMES = {388: 'rs_dilate', 393: 'rs_dilate_jitter', 391: 'rs_carry', 392: 'rs_splat', 0: 'rs_look', 18: 'rs_join', 54: 'rs_warp_64', 83: 'rs_warp_128', 112: 'rs_warp_256',
         149: 'rs_flow', 150: 'rs_flow_edge', 151: 'rs_flow_out', 152: 'rs_second', 190: 'rs_blend'}
# Was in den Konstanten feststeht, sobald uebersetzt wird: die Groessen, das ganze Bild, SDR, Tiefe umgekehrt. Der Rest kommt je Bild von der Bruecke (FRAME).
FIXED = {
    'CsFrameInterpolationConstants': {'renderSize': 'uint2(RS_RW, RS_RH)', 'displaySize': 'uint2(RS_W, RS_H)', 'backBufferTransferFunction': '0u', 'hudlessAttachedFactor': '0',
                                      'dispatchFlags': '0', 'minMaxLuminance': 'float2(0.0, 100.0)', 'generationRectMinUV': 'float2(0.0)', 'generationRectMaxUV': 'float2(1.0)'},
    'CsDilate': {'renderSize': 'int2(RS_RW, RS_RH)', 'displaySize': 'int2(RS_W, RS_H)', 'dispatchSize': 'int2(RS_MW, RS_MH)', 'generationRectMinUV': 'float2(0.0)',
                 'generationRectMaxUV': 'float2(1.0)', 'depthInverted': '1u', 'colorRectMinUV': 'float2(0.0)', 'colorRectMaxUV': 'float2(1.0)'},
    'CsAMDSplatting64Constants': {'dstSize': 'int2(RS_MW, RS_MH)', 'renderSize': 'int2(RS_RW, RS_RH)', 'generationRectMinUV': 'float2(0.0)', 'generationRectMaxUV': 'float2(1.0)',
                                  'depthInverted': '1u'}}


class Odd(Exception):
    """Der Text von spirv-cross sieht anders aus als erwartet."""


class Text:
    """Ein Text und Ersetzungen darin, jede mit der Zahl der Stellen"""

    def __init__(self, number, text):
        self.number, self.text = number, text

    def swap(self, old, new, times=1):
        n = self.text.count(old)
        if n != times:
            raise Odd('step %d: %d places instead of %d for %.60r' % (self.number, n, times, old))
        self.text = self.text.replace(old, new)

    def change(self, pattern, new, times=1):
        self.text, n = re.subn(pattern, new, self.text)
        if n != times:
            raise Odd('step %d: %d places instead of %d for %.60r' % (self.number, n, times, pattern))

    def size(self, texture, width, height, times):
        """Die Groesse eines Bildes als Zahl, die der Uebersetzer kennt, statt einer Frage an die Karte"""
        self.swap('%s.get_width()' % texture, width, times)
        self.swap('%s.get_height()' % texture, height, times)


def program(number, text, entry):
    """Der Text eines Programms: feste Zahlen eingesetzt, Zugriffe begrenzt, unter unserem Namen und in einem eigenen Namensraum"""
    t = Text(number, text)
    t.text = text[text.index('using namespace metal;')+len('using namespace metal;'):].strip('\n')+'\n'
    if 'ScratchBuffer' in t.text:
        # Der Arbeitspuffer ist im Text ein Feld der Laenge 1. Als blosser Zeiger rechnet die Karte ohne falsche Annahme ueber sein Ende.
        t.change(r'struct type_RWByteAddressBuffer\s*\{\s*uint _m0\[1\];\s*\};\s*', '')
        t.swap('device type_RWByteAddressBuffer& ScratchBuffer', 'device uint* ScratchBuffer')
        t.text = t.text.replace('ScratchBuffer._m0[', 'ScratchBuffer[')
        if 'ScratchBuffer.' in t.text or 'RWByteAddressBuffer' in t.text:
            raise Odd('step %d: another use of the arena' % number)
    before = ''
    # 151 teilt durch die Groesse eines Feldes. Durch eine Zahl, die er schon kennt, teilt der Uebersetzer anders, und das letzte Bit wird ein anderes: hier bleibt die Tafel.
    if 'CsTensorSizes' in t.text and number != 151:
        t.change(r'constant type_CsTensorSizes& CsTensorSizes \[\[buffer\(\d+\)\]\], ', '')
        before = 'constant type_CsTensorSizes CsTensorSizes = {{RS_SIZES}};\n'
    inside = ''
    for name, values in FIXED.items():
        if name in t.text:
            t.swap('constant type_%s& %s [[' % (name, name), 'constant type_%s& rs_frame [[' % name)
            for field in values:
                if not re.search(r'struct type_%s\s*\{[^}]*\b%s;' % (name, field), t.text):
                    raise Odd('step %d: no field %s' % (number, field))
            inside += '    type_%s %s = rs_frame;\n' % (name, name)+''.join('    %s.%s = %s;\n' % (name, f, v) for f, v in values.items())
    if number in READS:
        for texture, size in READS[number].items():
            t.text, n = re.subn(r'\b%s\.read\(' % texture, 'rs_read<%s, %s>(%s, ' % (size+(texture,)), t.text)
            if not n:
                raise Odd('step %d: %s is not read' % (number, texture))
    if number in SPECIAL:
        SPECIAL[number](t)
    kernel = 'kernel void %s(' % entry
    t.swap(kernel, before+kernel)
    at = t.text.index('{', t.text.index(kernel))
    t.text = t.text[:at+1]+'\n'+inside+t.text[at+1:].lstrip('\n')
    t.swap(kernel, 'kernel void %s(' % NAMES[number])
    return t


# Bilder, die mit gerechneten Orten gelesen werden, und ihre Groesse: ausserhalb ist 0
READS = {388: {'r_input_mv': RENDER, 'r_input_depth': RENDER}, 393: {'r_input_mv': RENDER, 'r_input_depth': RENDER},
         391: {'r_input_mv0': MIDDLE, 'r_input_depth0': MIDDLE},
         152: {'r_input_packed_splatted0to05': MIDDLE, 'r_input_packed_splatted1to05': MIDDLE},
         190: {'r_input_packed_splatted0to05': MIDDLE, 'r_input_packed_splatted1to05': MIDDLE}}


def dilate(t):
    # Das Bild der Verzerrung ist bei uns immer leer.
    t.change(r'r_distortion_field\.sample\(g_sampler_linear, _\d+, level\(0\.0\)\)\.xy', 'float2(0.0)')
    t.change(r'texture2d<float> r_distortion_field \[\[texture\(\d+\)\]\], ', '')


def carry(t):
    # Zwei Vektoren bekommen ihr letztes Feld erst, nachdem sie einmal als Ganzes gelesen wurden.
    t.change(r'float4 (_\d+);\n(\s+\1\.z = precise::max)', r'float4 \1 = {};\n\2', 2)
    # Das Bild mit 64 Bit je Punkt wird als zweimal 32 Bit gelesen, so geht es auf jedem Chip.
    t.swap('texture2d<ulong> r_packed_splatted1to0', 'texture2d<uint> r_packed_splatted1to0')
    t.change(r'ulong4 (_\d+) = (r_packed_splatted1to0\.read\(.*\));\s+ulong (_\d+) = \1\.x;', r'uint4 \1 = \2; ulong \3 = as_type<ulong>(\1.xy);')
    for texture, times in (('r_input_mv0', 2), ('r_input_depth0', 1)):
        t.size(texture, *MIDDLE, times)


def gather(t):
    # Zahlen ohne Komma lassen sich nicht mischen: der Griff nach vier Punkten nimmt einen Abtaster, der es auch nicht verlangt.
    t.swap('.gather(g_sampler_linear,', '.gather(rs_nearest,', 4)
    for texture in READS[t.number]:
        t.size(texture, *MIDDLE, t.text.count(texture+'.get_width()'))


def second(t):
    gather(t)
    t.size('r_input_rgb0', *DISPLAY, 1)
    # Das Bild des zweiten Netzes ist ein Viertel so gross wie das gezeigte. Bei 1920x1080 sind es 270 Zeilen in einem Feld von 272: AMDs Programm streckt es auf 272 und liegt
    # damit unten bis zu zwei Zeilen daneben. Bei den anderen Ausgaben ist das Feld genau so gross wie das Bild.
    t.change(r'(int2 (_\d+) = int2\(CsTensorSizes\.tensorSizes\[72\]\.xy\);[\s\S]*float2 _\d+ = )float2\(\2\);', r'\1float2(RS_W / 4.0, RS_H / 4.0);')


def blend(t):
    gather(t)
    weights(t)
    t.size('r_input_rgb0', *DISPLAY, 1)
    t.change(r'r_hudless_ui\.read\(uint2\(gl_GlobalInvocationID\.xy\), 0u\)', 'float4(0.0)', t.text.count('r_hudless_ui.read('))
    t.change(r'texture2d<float> r_hudless_ui \[\[texture\(\d+\)\]\], ', '')
    t.change(r'(rw_prediction\.write\(float4\(\w+, )0\.0\)', r'\g<1>1.0)')


def weights(t):
    """Die sechs Gewichte eines Punkts liegen nebeneinander. 190 holt je zwei und rechnet jeden Ort neu; so holt es die sechs von jedem der vier Nachbarn zusammen."""
    n = 0

    def place(m):
        nonlocal n
        n += 1
        return 'const uint %s = 3u * (962u * (uint(%s.y) + 1u) + uint(%s.x) + 1u) + (uint(%s.z) >> 1u);' % (m[4], m[2], m[2], m[3])
    t.text = re.sub(r'uint4 (_\d+) = uint4\((_\d+) \+ (_\d+)\) \+ uint4\(1u, 1u, 0u, 0u\);\s+'
                    r'uint (_\d+) = \(\(\(\(12u \* \1\.x\) \+ \(11544u \* \1\.y\)\) \+ \(2u \* \1\.z\)\) \+ \(6256848u \* \1\.w\)\) >> 2u;', place, t.text)
    if n != 4:
        raise Odd('step 190: %d places in the arena instead of 4' % n)


def pointers(t):
    """Die Programme rechnen zu jedem Wort im Arbeitspuffer einen eigenen Ort aus. Dass Worte nebeneinander liegen, sieht der Uebersetzer dann nicht und holt jedes fuer sich.
    Mit einem Zeiger je Punkt und festen Abstaenden dahinter holt er sie zusammen. Es sind dieselben Orte."""
    names = []

    def pointer(m):
        name, point, z, x, y, more, pixel, row, base = m[8], m[2] or m[4], int(m[3] or 0), m[5], m[6], int(m[7]), m[9], m[10], m[11] or '0'
        if int(pixel) % 4 or int(row) % 4 or int(base) % 4 or (z+more) % 2:
            raise Odd('step %d: a word that does not start at a word' % t.number)
        names.append(name)
        # Der Punkt selbst wird manchmal noch fuer etwas anderes gebraucht.
        kept = m[0][:m[0].index(';')+1]+' ' if len(re.findall(r'\b%s\b' % m[1], t.text)) > 5 else ''
        return kept+'device uint* %s = ScratchBuffer + ((%su * (uint(%s.x) + %su) + %su * (uint(%s.y) + %su) + %su) >> 2u) + %d;' % (name, pixel, point, x, row, point, y, base, (z+more)//2)
    t.text = re.sub(r'uint4 (_\d+) = (?:uint4\((_\d+)(?: \+ int4\(0, 0, (\d+), 0\))?\)|(_\d+)) \+ uint4\((\d)u, (\d)u, (\d+)u, 0u\);\s+'
                    r'uint (_\d+) = \(+(\d+)u \* \1\.x\) \+ \((\d+)u \* \1\.y\)\) \+ \(2u \* \1\.z\)\) \+ \(\d+u \* \1\.w\)\)(?: \+ (\d+)u\))? >> 2u;', pointer, t.text)
    if len(names) != POINTERS[t.number]:
        raise Odd('step %d: %d places in the arena instead of %d' % (t.number, len(names), POINTERS[t.number]))
    known = '|'.join(names)
    t.text = re.sub(r'\buint (_\d+) = (%s) \+ (\d+)u;' % known, lambda m: names.append(m[1]) or 'device uint* %s = %s + %s;' % (m[1], m[2], m[3]), t.text)
    known = '|'.join(names)
    t.text = re.sub(r'\bScratchBuffer\[(%s)\]' % known, r'\1[0]', t.text)
    t.text = re.sub(r'\bScratchBuffer\[(%s) \+ (\d+)u\]' % known, r'\1[\2]', t.text)


def summands(t, text):
    """Die Summanden einer Summe, auch wenn das Programm Zwischensummen in Namen ablegt"""
    while text.startswith('(') and closing(text, 0) == len(text)-1:
        text = text[1:-1]
    depth = 0
    for i, c in enumerate(text):
        depth += (c == '(')-(c == ')')
        if not depth and text.startswith(' + ', i):
            return summands(t, text[:i])+summands(t, text[i+3:])
    if re.fullmatch(r'_\d+', text):
        named = re.search(r'\bhalf %s = (.*);' % text, t.text)
        if named and ' + ' in named[1]:
            return summands(t, named[1])
    return [text]


def closing(text, at):
    """Wo die Klammer zugeht, die bei at aufgeht"""
    depth = 0
    for i in range(at, len(text)):
        depth += (text[i] == '(')-(text[i] == ')')
        if not depth:
            return i
    raise Odd('unbalanced text')


def quarter(t):
    """54 rechnet fuer jeden seiner 128x80 Punkte vier Punkte des feineren Felds und mittelt sie. Das sind zu wenige Faeden mit zu viel Arbeit, um die Karte zu fuellen. Darum rechnet
    ein Faden hier nur noch einen der vier, den mit dem Platz rs_place, und gibt seine Summanden her; WARP in picture_text.py zaehlt sie zusammen, in derselben Reihenfolge."""
    pointers(t)
    t.change(r'(uint4 _\d+ = _\d+ \* uint4\(2u\));(\s+float2)', r'\1 + uint4(rs_place, 0u, 0u);\2')
    value = r'as_type<uint>\(half2\(float2\(float\((.*?)\), 0\.0\)\)\)'
    rows = list(re.finditer(r'\n\s+_\d+\[\d\] = %s \| \(%s << 16u\);' % (value, value), t.text))
    if len(rows) != 24:
        raise Odd('step %d: %d results instead of 24' % (t.number, len(rows)))
    out = []
    for k, text in enumerate(v for row in rows[8:] for v in row.groups()):
        if k >= 28:                                     # die Bewegung selbst, noch einmal halbiert
            text = re.fullmatch(r'\((.*)\) / half\(2\.0\)', text)[1]
        all_four = re.fullmatch(r'(.*) / half\(4\.0\)', text)[1]
        if all_four == '(half(0.5) * half(4.0))':
            four = ['half(0.5)']*4
        else:
            four = summands(t, all_four)
        if len(four) != 4:
            raise Odd('step %d: %d summands instead of 4' % (t.number, len(four)))
        out.append('\n        rs_part[%d] = %s;' % (k, four[0]))
    # Was die drei anderen Punkte schreiben, faellt weg, und damit alles, was nur dafuer gerechnet wird.
    t.text = t.text[:rows[8].start()]+''.join(out)+t.text[rows[-1].end():]
    for row in reversed(rows[2:8]):
        t.text = t.text[:row.start()]+t.text[row.end():]


# Wie viele Orte die Programme so ausrechnen
POINTERS = {54: 112}
SPECIAL = {54: quarter, 388: dilate, 393: dilate, 391: carry, 152: second, 190: blend}


def function(t, name, more):
    """Aus dem Programm wird eine Funktion, die unser eigenes Programm ruft."""
    head = re.search(r'kernel void %s\((.*)\)\n' % NAMES[t.number], t.text)
    t.swap(head[0], 'inline void %s(%s, %s)\n' % (name, re.sub(r' \[\[\w+(\(\d+\))?\]\]', '', head[1]), more))


def splat(t):
    """392 rechnet nur noch, wohin ein Punkt geht und mit welchem Wert; SPLAT in picture_text.py traegt ihn ein."""
    t.change(r'bool (_\d+) = (_\d+)\.x != 65504\.0;', r'bool \1 = \2.x != 65504.0 && !isnan(\2.x);')
    t.change(r'int2 (_\d+) = int2\((\(float2\(0\.5\) \+ float2\(_\d+\)\) \+ \(_\d+ \* _\d+\))\);', r'hit.to = \2; int2 \1 = int2(hit.to);')
    t.change(r'rw_splatted\.write\(as_type<uint2>\((.*)\)\.xyyy, uint2\(uint2\(_\d+\)\)\);', r'hit.word = \1;')
    t.change(r'texture2d<uint, access::write> rw_splatted \[\[texture\(2\)\]\], ', '')
    # Der Wert ist fuer alle vier Punkte derselbe: einmal gerechnet, ohne die Fragen dazwischen. Ob ein Punkt im Bild liegt, fragt SPLAT.
    t.change(r'for \(int (_\d+) = 0; \1 < 2; \1\+\+\)', r'const int \1 = 0;', 2)
    t.change(r'if \(all\((_\d+) < CsAMDSplatting64Constants\.dstSize\)\)', '')
    # Bild und Ziel sind gleich gross: der naechste Punkt ist der eigene.
    t.change(r'(r_input_flow|r_depth)\.sample\(g_sampler_nearest, _\d+, level\(0\.0\)\)', r'\1.read(gl_GlobalInvocationID.xy)', 2)
    function(t, 'splat', 'thread rs_splat_hit &hit')


def text(raw, entries, numbers, words=False):
    """raw: {Nummer: Text von spirv-cross}. Gibt den Text der Bildprogramme zurueck. words: 392 fuer Chips ohne 64-Bit-Atomics in Bildern"""
    out = [HEAD]
    for n in numbers:
        t = program(n, raw[n], entries[n])
        if n == 392:
            splat(t)
        if n == 54:
            function(t, 'warp', 'uint2 rs_place, thread half (&rs_part)[32]')
        out.append('namespace rs_step_%d {\n%s}\n' % (n, t.text if n in (54, 392) else re.sub(r'kernel void (\w+)\(', r'[[host_name("\1")]] kernel void \1(', t.text)))
        if n == 54:
            out.append(WARP)
        if n == 392:
            out.append(SPLAT+(SPLAT_32 if words else SPLAT_64))
    return '\n'.join(out)


def network(raw, entry):
    """AMDs letzter Schritt als Funktion fuer unseren eigenen (clean_text.py): rs_network rechnet einen Punkt."""
    t = program(190, raw, entry)
    t.change(r'rw_prediction\.write\(float4\((\w+), 1\.0\), uint2\(gl_GlobalInvocationID\.xy\)\);', r'rs_color = \1;')
    t.change(r'texture2d<float, access::write> rw_prediction \[\[texture\(\d+\)\]\], ', '')
    t.change(r'constant type_CsFrameInterpolationConstants& rs_frame \[\[buffer\(\d+\)\]\], ', '')
    t.swap('CsFrameInterpolationConstants = rs_frame;', 'CsFrameInterpolationConstants = {};')
    function(t, 'blend', 'thread float3 &rs_color')
    return 'namespace rs_step_190 {\n%s}\n%s' % (t.text, NETWORK)
