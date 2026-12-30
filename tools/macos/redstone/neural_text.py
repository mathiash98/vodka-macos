# SPDX-License-Identifier: GPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 bobaknabe (https://github.com/TheHandsomeShr3k). Additional terms: NOTICE
"""neural_text.py: was die Karte tut, wenn die beiden Netze auf der Neural Engine rechnen (neural.py): vier kleine Kerne, die Zahlen zwischen dem Arbeitspuffer und den Flaechen
der Neural Engine umlegen, und die Schritte in drei Akten, dazwischen rechnet jemand anderes. Idee und erste Fassung, die lief: 6e656f73, issue 73."""
import layout
import plan

SOURCE = {'file': 'neural.metal', 'std': [3, 1]}

TEXT = r'''// Kernels of our own between the graphics chip's working memory and the surfaces the Neural Engine reads and writes (redstone-neural.h). Nothing of AMD's is in here.
// SPDX-License-Identifier: GPL-3.0-or-later
#include <metal_stdlib>
using namespace metal;
#ifndef RS_W
#define RS_W 1920
#define RS_H 1080
#endif
// The first network works in squares of 256 pixels shown, the second in squares of 16. A surface has one channel's rows below the other's.
// Whoever moves numbers in or out of a surface runs 32 points of a row at once: so each of its writes is one piece of a row, and what it reads of a point lies side by side.
constant constexpr uint2 FIRST = uint2((RS_W + 255) / 256 * 32, (RS_H + 255) / 256 * 32), SECOND = uint2((RS_W + 15) / 16 * 4, (RS_H + 15) / 16 * 4), WAY = uint2((RS_W + 7) / 8, (RS_H + 7) / 8);

// Both pictures as step 0 leaves them, into the first network
kernel void rs_neural_pictures(const device half *s [[buffer(0)]], texture2d<half, access::write> to [[texture(0)]], uint2 p [[thread_position_in_grid]]) {
    if (any(p >= FIRST)) return;
    const device half2 *from = (const device half2 *)(s + (p.y + 1) * (17352 / 2) + (p.x + 1) * (36 / 2));
    for (uint c = 0; c < 6; c += 2) {
        const half2 v = from[c / 2];
        to.write(half4(v.x, 0.0h, 0.0h, 0.0h), uint2(p.x, p.y + c * FIRST.y));
        to.write(half4(v.y, 0.0h, 0.0h, 0.0h), uint2(p.x, p.y + (c + 1) * FIRST.y));
    }
}
// The way it has found, as step 151 leaves it: in shares of the picture
kernel void rs_neural_way(texture2d<half, access::read> way [[texture(0)]], texture2d<half, access::write> before [[texture(1)]], texture2d<half, access::write> now [[texture(2)]],
                          uint2 p [[thread_position_in_grid]]) {
    if (any(p >= WAY)) return;
    float v[4];
    for (uint c = 0; c < 4; c++) v[c] = float(way.read(uint2(p.x, p.y + c * FIRST.y)).x);
    before.write(half4(half2(float2(v[0], v[1]) / float2(WAY)), 0.0h, 0.0h), p);
    now.write(half4(half2(float2(v[2], v[3]) / float2(WAY)), 0.0h, 0.0h), p);
}
// What step 152 makes, into the second network
kernel void rs_neural_warped(const device half *s [[buffer(0)]], texture2d<half, access::write> to [[texture(0)]], uint2 p [[thread_position_in_grid]]) {
    if (any(p >= SECOND)) return;
    const device half4 *from = (const device half4 *)(s + (p.y + 1) * (46176 / 2) + (p.x + 1) * (48 / 2));
    for (uint c = 0; c < 24; c += 4) {
        const half4 v = from[c / 4];
        for (uint k = 0; k < 4; k++) to.write(half4(v[k], 0.0h, 0.0h, 0.0h), uint2(p.x, p.y + (c + k) * SECOND.y));
    }
}
// Its five shares, where step 190 reads them
kernel void rs_neural_shares(device half *s [[buffer(0)]], texture2d<half, access::read> from [[texture(0)]], uint2 p [[thread_position_in_grid]]) {
    if (any(p >= SECOND)) return;
    device half *to = s + (p.y + 1) * (11544 / 2) + (p.x + 1) * (12 / 2);
    for (uint c = 0; c < 5; c++) to[c] = from.read(uint2(p.x, p.y + c * SECOND.y)).x;
    to[5] = 0.0h;
}
'''


def surfaces(display):
    """Was die Neural Engine liest und schreibt: Kanaele, Breite, Hoehe. Die Karte sieht es als Bild mit einem FP16-Wert je Punkt, alle Kanaele untereinander."""
    (x, y), (u, v) = layout.first(display), layout.second(display)
    return {'pictures': (6, 32*x, 32*y), 'way': (4, 32*x, 32*y), 'warped': (24, 4*u, 4*v), 'shares': (5, 4*u, 4*v)}


def acts(display, way='simd'):
    """Drei Listen von Schritten in der Sprache von plan.py. Nach der ersten rechnet das erste Netz (samt dem Verschieben dazwischen, redstone-moves.h), nach der zweiten das zweite."""
    net = {s['at']: s for s in plan.network(way, {'model': 0, 'decoder': 0, 'edge': 0}, display) if s['at'] in ('0', '152')}

    def own(kernel, size, textures, scratch=False):
        groups, threads = (plan.up(size[:1], 32)+[size[1], 1], [32, 1, 1]) if scratch else (plan.up(size, 8)+[1], plan.EIGHT)
        return {'at': 'neural', 'source': 'neural', 'kernel': kernel, 'groups': groups, 'threads': threads, 'any_width': True, 'when': 'always',
                'bind': plan.bind(textures, [('buffer', 0, 'scratch')] if scratch else [])}
    size = {name: s[1:] for name, s in surfaces(display).items()}
    out = [plan.before(way, display)+[net['0'], own('rs_neural_pictures', size['pictures'], [(0, 'neural_pictures')], True)],
           [own('rs_neural_way', layout.flow(display), [(0, 'neural_way'), (1, 'flow_before'), (2, 'flow_now')]), net['152'],
            own('rs_neural_warped', size['warped'], [(0, 'neural_warped')], True)],
           [own('rs_neural_shares', size['shares'], [(0, 'neural_shares')], True)]+plan.last(display)]
    return [[dict({'when': 'always'}, **s) for s in act] for act in out]


def written(display, of):
    """neural/BREITExHOEHE/plan.json: die drei Akte einer Ausgabe. of: die Pruefsumme der plan.json, zu der sie gehoeren. Bilder, Puffer und Zahlen, die sie nennen, stehen dort;
    hier kommen nur die vier Flaechen der Neural Engine dazu. Die Bruecke liest das nur, wenn jemand diesen Weg will (redstone-net.h, rs_neural_open)."""
    return {'v': 1, 'display': list(display), 'of': of, 'sources': {'neural': SOURCE},
            'surfaces': {'neural_'+name: [w, c*h] for name, (c, w, h) in surfaces(display).items()}, 'acts': acts(display)}
