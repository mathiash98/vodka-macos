#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 bobaknabe (https://github.com/TheHandsomeShr3k). Additional terms: NOTICE
"""plan.py: der Plan eines Zwischenbilds, plan.json: welches Programm mit welchen Bildern, Puffern und Gruppen, in welcher Reihenfolge. Die Bruecke (redstone-net.h) fuehrt ihn
nur aus. Zu jeder Ausgabe (layout.DISPLAYS) steht darin ein ganzer Plan, die Texte sind fuer alle dieselben: ihre Zahlen setzt erst der Uebersetzer ein. Jeder hat drei Wege: m5
(Matrix-Einheiten in den Kernen des M5), simd (M3, M4) und simd32 (M1, M2: ohne 64-Bit-Atomics in Bildern)."""
import struct

import layout
from layout import LAYERS, LIFTS

EIGHT = [8, 8, 1]


def up(size, step):
    """So viele Gruppen, dass sie die ganze Groesse decken. Was darueber hinaus geht, schreiben die Programme nicht."""
    return [-(-n//step) for n in size]


def bind(textures=(), buffers=(), sampler=None):
    out = [list(b) for b in buffers]+[['texture', i, t] for i, t in textures]
    return out+([['sampler', 0, sampler]] if sampler else [])


def splat(amount, back):
    """Um welchen Teil der Bewegung ein Punkt geht und ob sie andersherum gemeint ist (Felder des Programms 392; den Rest weiss es selbst)"""
    return struct.pack('<4ifi4fI5I', 0, 0, 0, 0, amount, back, 0, 0, 1, 1, 1, 0, 0, 0, 0, 0).hex()


def before(way, display):
    """Bewegung und Tiefe in der Mitte zwischen den Bildern"""
    groups = up(layout.middle(display), 8)+[1]
    out = [{'at': '388', 'source': 'picture', 'kernel': 'rs_dilate', 'jitter': 'rs_dilate_jitter', 'groups': groups, 'threads': EIGHT,
            'bind': bind([(0, 'motion'), (1, 'depth'), (3, 'motion_now'), (4, 'depth_now')], [('frame', 0, 'dilate')], 'nearest')}]

    def spread(motion, depth, target, amount):
        step = {'source': 'picture-32' if way == 'simd32' else 'picture-64', 'groups': groups, 'threads': EIGHT}
        inputs = bind([(0, motion), (1, depth)], [('const', 0, amount)], 'nearest')
        if way == 'simd32':
            planes = [['buffer', 1, 'splat32']]
            out.extend([dict(step, at='392 clear', kernel='rs_splat_clear_32', bind=planes), dict(step, at='392 near', kernel='rs_splat_near_32', bind=inputs+planes),
                        dict(step, at='392 motion', kernel='rs_splat_motion_32', bind=inputs+planes),
                        dict(step, at='392 out', kernel='rs_splat_out_32', bind=planes+[['texture', 0, target]])])
        else:
            out.extend([dict(step, at='392 clear', kernel='rs_splat_clear', bind=[['texture', 0, target]]),
                        dict(step, at='392', kernel='rs_splat', bind=inputs+[['texture', 2, target]])])
    spread('motion_now', 'depth_now', 'splat_now', 'splat_full')
    out.append({'at': '391', 'source': 'picture', 'kernel': 'rs_carry', 'groups': groups, 'threads': EIGHT,
                'bind': bind([(0, 'motion_before'), (1, 'depth_before'), (2, 'splat_now'), (3, 'motion_back')], [('buffer', 0, 'camera')])})
    spread('motion_back', 'depth_before', 'splat_before', 'splat_back')
    spread('motion_now', 'depth_now', 'splat_now', 'splat_half')
    return out


def network(way, where, display):
    """Die Schritte 0 bis 188. where: Orte der Baenke in der Datei der Gewichte"""
    (x, y), (u, v) = layout.first(display), layout.second(display)
    m5 = way == 'm5'
    net = 'net-m5' if m5 else 'net-simd'
    steps = {}

    def own(at, kernel, groups, threads, bank):
        steps[at] = {'at': str(at), 'source': net, 'kernel': '%s_%d' % (kernel, at), 'groups': list(groups), 'threads': [threads, 1, 1],
                     'bind': [['buffer', 0, 'weights', where[bank]], ['buffer', 1, 'scratch']]}

    def amd(at, kernel, groups, threads, textures=(), buffers=(), sampler=None):
        steps[at] = {'at': str(at), 'source': 'picture', 'kernel': kernel, 'groups': groups, 'threads': threads,
                     'bind': bind(textures, [('buffer', 0, 'scratch')]+list(buffers), sampler)}
    lane = [32, 1, 1]
    def rows(each, points, deep=1, of=x, high=y):
        """Gruppen von `points` Punkten nebeneinander, eine Zeile hoch"""
        return up((each*of,), points)+[each*high, deep]

    def beside(fields):
        """Raender: ein Faden je Punkt, jedes Feld fuer sich"""
        return [sum(up((layout.border(f)[0],), 32)[0] for f in fields), 1, 1]
    amd(0, 'rs_look', [4*x, 4*y, 1], EIGHT, [(0, 'color_before'), (1, 'color')], [('frame', 1, 'net')], 'color')
    amd(18, 'rs_join', [x, y, 1], EIGHT)
    amd(54, 'rs_warp_64', rows(16, 32), [128, 1, 1])
    amd(83, 'rs_warp_128', rows(32, 32), lane)
    amd(112, 'rs_warp_256', rows(32, 32), lane)
    amd(149, 'rs_flow', rows(32, 32), lane)
    amd(150, 'rs_flow_edge', beside([layout.field((32*x, 32*y), layout.MOTION, 4, 0)]), lane)
    amd(151, 'rs_flow_out', up(layout.flow(display), 8)+[1], EIGHT, [(0, 'flow_before'), (1, 'flow_now')], [('const', 1, 'sizes')])
    amd(152, 'rs_second', up((4*u, 4*v), 8)+[1], EIGHT, [(0, 'color_before'), (1, 'color'), (2, 'flow_before'), (3, 'flow_now'), (4, 'splat_before'), (5, 'splat_now')],
        [('frame', 1, 'net')], 'color')
    for at, fields in layout.borders(display).items():
        steps[at] = {'at': str(at), 'source': net, 'kernel': 'rs_border_%d' % at, 'groups': beside(fields), 'threads': lane, 'bind': [['buffer', 1, 'scratch']]}
    for at in range(2, 17, 2):
        own(at, 'rs_pyramid', rows(16, 32 if m5 and at % 8 else 16), 32, 'pyramid' if m5 else 'model')
    for l in LAYERS:
        lift = l.step in LIFTS
        double = 2 if l.up else 1
        points, deep = layout.tile(l) if m5 else (layout.simd_tile(l)[0], 16*layout.simd_tile(l)[1])
        groups = rows(l.each//double, points, l.outputs*double*double//deep)
        if m5:
            own(l.step, 'rs_lift' if lift else 'rs_block', groups, 32*max(l.parts, 1), 'lift' if lift else 'blocks')
        else:
            own(l.step, 'rs_block', groups, 64 if l.parts == 4 else 32, 'model')

    def small(each, points, deep=1):
        return rows(each, points, deep, u, v)
    own(154, 'rs_edge', small(4, 32), 32 if m5 else 128, 'edge')
    own(188, 'rs_edge', small(4, 32), 32, 'edge')
    for at, groups in ((156, small(2, 32)), (166, small(1, 32)), (176, small(1, 16)), (186, small(2, 16, 2))):
        own(at, 'rs_decode', groups, 32, 'decoder')
    for at in (158, 160, 162, 164, 168, 170, 172, 174, 178, 180, 182, 184):
        own(at, 'rs_small', small(1 if 168 <= at <= 174 else 2, 16), 32, 'residual' if m5 else 'model')
    return [steps[at] for at in sorted(steps)]


def last(display):
    """Das Zwischenbild: AMDs letzter Schritt. Wo es unseren eigenen gibt (clean), rechnet der, sobald ein Bild davor da ist."""
    seen = [(0, 'color_before'), (1, 'color'), (2, 'flow_before'), (3, 'flow_now'), (4, 'splat_before'), (5, 'splat_now')]
    eighth = up(display, 8)+[1]
    out = [{'at': '190', 'source': 'picture', 'kernel': 'rs_blend', 'groups': eighth, 'threads': EIGHT, 'when': 'first',
            'bind': bind(seen+[(7, 'output')], [('buffer', 0, 'scratch'), ('frame', 1, 'net')], 'color')}]
    if display != layout.DISPLAYS[0]:
        return out
    game = [(8, 'depth'), (10, 'motion')]
    lists, tiles, camera, hard = ('buffer', 20, 'clean_lists'), ('buffer', 21, 'clean_tiles'), ('buffer', 22, 'camera'), ('buffer', 23, 'clean_hard')

    def own(kernel, how, threads, textures, buffers, sampler=None):
        # Nur rs_clean_other rechnet mit den Nachbarn in seiner SIMD-Gruppe und braucht sie 32 breit.
        wide = {} if kernel == 'rs_clean_other' else {'any_width': True}
        out.append(dict({'at': 'clean', 'source': 'clean', 'kernel': kernel, 'threads': threads, 'when': 'history', 'bind': bind(textures, buffers, sampler)}, **how, **wide))
    own('rs_clean_begin', {'grid': [8, 1, 1]}, [8, 1, 1], [], [('buffer', 0, 'clean_lists')])
    own('rs_clean_sort', {'grid': eighth}, EIGHT, [(0, 'color_before'), (1, 'color'), (4, 'splat_before'), (5, 'splat_now')]+game, [lists, tiles, camera, hard])
    own('rs_clean_calm', {'indirect': ['clean_lists', 0]}, EIGHT, [(0, 'color_before'), (1, 'color'), (5, 'splat_now'), (7, 'output')]+game, [lists, tiles, camera, hard])
    own('rs_clean_other', {'indirect': ['clean_lists', 12]}, EIGHT, seen+[(7, 'output'), (8, 'depth'), (9, 'depth_before_full'), (10, 'motion')],
        [('buffer', 0, 'scratch'), camera, hard], 'color')
    return out


def sized(display, banks):
    """Der Plan fuer eine Ausgabe"""
    ways = {}
    for way, family, bank in (('m5', 10, 'm5'), ('simd', 9, 'simd'), ('simd32', 7, 'simd')):
        steps = before(way, display)+network(way, banks[bank], display)+last(display)
        ways[way] = {'family': family, 'weights': 'weights-%s.bin' % bank, 'steps': [dict({'when': 'always'}, **s) for s in steps]}
    ways['m5']['check'] = ['net-m5', 'rs_layout']
    middle, flow = layout.middle(display), layout.flow(display)
    textures = {name: {'format': kind, 'size': list(flow if name.startswith('flow') else middle)} for name, kind in (
        ('motion_now', 'RG16Float'), ('motion_before', 'RG16Float'), ('depth_now', 'R32Float'), ('depth_before', 'R32Float'), ('motion_back', 'RG16Float'),
        ('splat_now', 'RG32Uint'), ('splat_before', 'RG32Uint'), ('flow_before', 'RG16Float'), ('flow_now', 'RG16Float'))}
    for name in ('splat_now', 'splat_before'):
        textures[name]['atomic'] = True
    out = {'buffers': {'scratch': layout.SCRATCH, 'splat32': 2*4*middle[0]*middle[1]}, 'textures': textures,
           'constants': {'sizes': b''.join(struct.pack('<4I', w, h, 0, 0) for w, h in layout.sizes(display)).hex(), 'splat_full': splat(1.0, 0), 'splat_back': splat(0.5, 1),
                         'splat_half': splat(0.5, 0)},
           'frame': {'dilate': {'bytes': 80, 'start': bytes(80).hex(), 'fields': {'jitter_fix': 0, 'motion_scale': 32}},
                     'net': {'bytes': 80, 'start': bytes(80).hex(), 'fields': {'reset': 16}}},
           'swap': [['motion_now', 'motion_before'], ['depth_now', 'depth_before']], 'ways': ways}
    if display == layout.DISPLAYS[0]:
        eighth = (display[0]//8)*(display[1]//8)
        out['buffers'].update({'clean_lists': 32, 'clean_tiles': eighth*8, 'clean_hard': eighth*32})
        out['clean'] = list(layout.RENDER)                             # nur von dieser inneren Groesse
    return out


def plan(banks, sources):
    """banks: {'m5': {Bank: Ort}, 'simd': ...}"""
    return {'v': 2, 'sources': sources, 'displays': {'%dx%d' % d: sized(d, banks) for d in layout.DISPLAYS}}
