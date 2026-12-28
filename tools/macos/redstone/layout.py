#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 bobaknabe (https://github.com/TheHandsomeShr3k). Additional terms: NOTICE
"""layout.py: wo was liegt. Orte im Arbeitspuffer und im Modell, Masse und Abstaende der Schichten. Es sind Tatsachen ueber das Netz, kein Text und kein Gewicht daraus. Aus
derselben Tafel entstehen die Gewichte (weights.py), die Zahlen in unseren Kernen (metal) und der Plan (plan.py). Alles in Bytes.

Orte und Abstaende sind bei jeder Ausgabe dieselben: Der Arbeitspuffer reicht fuer 3840x2160, eine kleinere Ausgabe fuellt von jedem Feld nur die linke obere Ecke. Mit der Ausgabe
aendert sich, wie viele Punkte ein Feld hat, mit der inneren Groesse nur, wie gross Tiefe und Bewegung herein kommen."""
from collections import namedtuple

# Was gezeigt wird. Die erste Ausgabe und die innere Groesse gelten, solange der Uebersetzer nichts anderes hoert, und nur fuer sie gibt es unseren eigenen letzten Schritt.
# Changed for vodka-macos (28 December 2026): more shapes after HybridMac's three. Each passed smoke.sh on an M5 Pro.
# 1280x720, 3456x2234 and 4:3 (1440x1080, 2880x2160) did not, by a little, and are left out.
DISPLAYS = ((1920, 1080), (2560, 1440), (3840, 2160), 
            (1680, 720), (2520, 1080), (2560, 1080), (3440, 1440), (3440, 1444), (3840, 1600), (3840, 1080),  # 21:9 and 32:9
            (1728, 1080), (1920, 1200), (2304, 1440), (2560, 1600), (3024, 1890), (3456, 2160),  # 16:10
            (1728, 1117), (3024, 1964))  # MacBook screens with the notch's strip
RENDER = (1280, 720)
SCRATCH = 58397248


def first(display):
    """Das erste Netz rechnet in Quadraten von 256 Bildpunkten, aufgerundet. Seine Felder haben 2, 4, 8, 16 oder 32 Punkte je Quadrat."""
    return tuple((n+255)//256 for n in display)


def second(display):
    """Das zweite in Quadraten von 16 Bildpunkten, mit 1, 2 oder 4 Punkten je Quadrat"""
    return tuple((n+15)//16 for n in display)


def middle(display):
    """Bewegung und Tiefe zwischen den Bildern"""
    return tuple(n//3 for n in display)


def flow(display):
    """Die Bewegung, die das erste Netz dem zweiten gibt"""
    return tuple((n+7)//8 for n in display)


# Wie ein Feld im Arbeitspuffer liegt: Bytes von Punkt zu Punkt, von Zeile zu Zeile und von je 16 Kanaelen zu den naechsten (0: alle Kanaele beieinander)
Surface = namedtuple('Surface', 'pixel row plane')
S16, S32, S64, S128 = Surface(32, 1088, 21760), Surface(32, 2112, 80256), Surface(32, 4160, 307840), Surface(32, 8256, 1205376)
A64, A128, A256 = Surface(36, 4680, 0), Surface(64, 16512, 0), Surface(64, 30848, 0)

# Eine Schicht mit Gewichten in FP16. taps: 4 = 2x2 mit Schritt 2, 9 = 3x3; up: 2x2 zurueck auf die doppelte Groesse; parts: in wie vielen Teilen die Summe gebildet wird
# (0: keine Abkuerzung um die Schicht herum). each: Punkte je Quadrat (first), die heraus kommen; bei up der doppelten Groesse.
Layer = namedtuple('Layer', 'step each inputs outputs model source target into out taps parts up')


def layers():
    out = []

    def add(step, each, inputs, outputs, model, source, target, into, to, taps, parts=0, up=False):
        out.append(Layer(step, each, inputs, outputs, model, source, target, into, to, taps, parts, up))
    p16, p32, p64, p128, p256 = 2, 4, 8, 16, 32                      # so heissen die Felder nach ihrer Breite bei 1920x1080
    add(20, p32, 32, 96, 91136, 5032080, 5378400, A64, S32, 4)
    add(22, p32, 96, 96, 116096, 5378400, 5859936, S32, S32, 9)
    add(24, p16, 96, 192, 282368, 5859936, 5032080, S32, S16, 4)
    for i in range(8):                                              # 192 Kanaele, hin und her zwischen zwei Feldern
        add(26+3*i, p16, 192, 192, 430592+i*664320, *((5032080, 5293200) if i % 2 == 0 else (5293200, 5032080)), S16, S16, 9, 4)
    add(50, p32, 192, 96, 5745152, 5032080, 5293200, S16, S32, 4, up=True)
    add(57, p64, 32, 64, 5905408, 6082576, 9611568, A128, S64, 4)
    add(59, p64, 64, 64, 5922048, 9611568, 5032080, S64, S64, 9)
    add(61, p32, 64, 128, 5996032, 5032080, 6263440, S64, S32, 4)
    for i in range(8):
        add(63+2*i, p32, 128, 128, 6062080+i*295424, 6263440 if i == 0 else 5032080 if i % 2 else 5674128, 5674128 if i % 2 else 5032080, S32, S32, 9, 2)
    add(79, p64, 128, 64, 8425472, 5674128, 6316176, S32, S64, 4, up=True)
    add(86, p128, 32, 48, 8499584, 9611568, 18557488, A256, S128, 4)
    add(88, p128, 48, 48, 8512128, 18557488, 7355696, S128, S128, 9)
    add(90, p64, 48, 96, 8553856, 7355696, 10971824, S128, S64, 4)
    for i in range(8):
        add(92+2*i, p64, 96, 96, 8591104+i*166272, 10971824 if i == 0 else 7355696 if i % 2 else 9202736, 9202736 if i % 2 else 7355696, S64, S64, 9, 1)
    add(108, p128, 96, 48, 9921280, 9202736, 11049776, S64, S128, 4, up=True)
    add(115, p128, 32, 32, 9964672, 19138864, 6150320, A256, A128, 4)
    add(117, p128, 32, 32, 9972992, 6150320, 8561072, A128, A128, 9)
    add(119, p64, 32, 48, 9991552, 8561072, 6150320, A128, S64, 4)
    for i in range(8):
        add(121+3*i, p64, 48, 48, 10004096+i*41728, 7073840 if i % 2 else 6150320, 6150320 if i % 2 else 7073840, S64, S64, 9, 1)
    add(145, p128, 48, 32, 10337920, 6150320, 7073840, S64, A128, 4, up=True)
    # Die vier, deren Ergebnis die Bewegung schaetzt: 13 Kanaele und drei Nullen
    add(52, p64, 96, 16, 5892992, 5293200, 5774736, S32, S64, 4, up=True)
    add(81, p128, 64, 16, 8491264, 6316176, 5032080, S64, S128, 4, up=True)
    add(110, p256, 48, 16, 9958400, 11049776, 14665904, S128, Surface(32, 15424, 0), 4, up=True)
    add(147, p256, 32, 16, 10350336, 7073840, 9484592, A128, Surface(32, 15424, 0), 4, up=True)
    return sorted(out)


LAYERS = layers()
LIFTS = (52, 81, 110, 147)
BLOCKS = [l for l in LAYERS if l.step not in LIFTS]


def tile(l):
    """Punkte und Kanaele, die eine SIMD-Gruppe auf dem M5 in einem Zug rechnet"""
    if l.step in LIFTS:
        return 16 if l.each < 32 else 32, 32
    if l.parts == 1 and l.outputs == 48:
        return 32, 16
    return 16, 16 if l.parts == 4 else 48 if l.parts == 1 or l.outputs == 48 else 32


def simd_tile(l):
    """Punkte einer SIMD-Gruppe ohne diese Einheiten, und wie viele der vier Plaetze eines 2x2 sie zugleich rechnet"""
    return 8 if l.step in (20, 22) or l.parts > 1 or l.parts == 1 and l.inputs == 48 else 16, 2 if l.up else 1


# Die 92 Felder, deren Groesse AMDs Programme aus einer Tafel lesen: Punkte je Quadrat in den Feldern des ersten Netzes, zweimal die Bewegung, die des zweiten, die Ausgabe
EACH_FIRST = tuple(int(k) for k in ('32 32 16 16 16 32 16 16 16 32 8 4 4 2 2 2 2 2 2 2 2 2 4 8 16 32 8 8 4 4 4 4 4 4 4 4 4 8 16 32 32 16 16 8 8 8 8 8 8 8 8 8 16 32 32 32 16 16 '
                                    '8 8 8 8 8 8 8 8 8 16 32 32').split())
EACH_SECOND = tuple(int(k) for k in '4 4 2 2 2 2 2 1 1 1 1 1 2 2 2 2 2 4 4'.split())


def sizes(display):
    (x, y), (u, v) = first(display), second(display)
    return [(k*x, k*y) for k in EACH_FIRST]+[flow(display)]*2+[(k*u, k*v) for k in EACH_SECOND]+[tuple(display)]


# ---- Raender --------------------------------------------------------------------------------------------------------------------------------------------
# Ein 3x3 am Rand liest einen Punkt daneben. Der muss 0 sein: oben, unten und links ein Punkt, rechts bis zu 34. Wo eine Schicht nur das Innere schreibt, bleibt der Rand
# von da an 0; geleert wird er deshalb nur dort, wo vorher etwas anderes lag. Ein Schritt leert bis zu drei Felder, die sich nicht ueberschneiden.
Field = namedtuple('Field', 'width height pixel row plane planes base')


def field(size, surface, channels, base):
    return Field(size[0], size[1], surface.pixel, surface.row, surface.plane, channels//16 if surface.plane else 1, base)


F8_240, F8_120 = Surface(16, 7712, 2097664), Surface(16, 4128, 565536)
F16_480 = Surface(32, 30784, 16684928)
PICTURES, WARPED, MOTION = Surface(36, 17352, 0), Surface(48, 46176, 0), Surface(8, 3856, 0)


def borders(display):
    """{Schritt: Felder}"""
    (x, y), (u, v) = first(display), second(display)

    def one(each, *where):
        return field((each*x, each*y), *where)

    def two(each, *where):
        return field((each*u, each*v), *where)
    return {
        1: [one(32, PICTURES, 16, 0), one(16, S128, 32, 5032080), one(16, S128, 32, 7442832)],
        19: [one(8, A64, 16, 5032080), one(4, S32, 96, 5378400)],
        25: [one(2, S16, 192, 5032080), one(2, S16, 192, 5293200)],
        58: [one(8, S64, 64, 9611568), one(4, S32, 128, 6263440)],
        64: [one(4, S32, 128, 5032080), one(4, S32, 128, 5674128)],
        87: [one(16, S128, 48, 18557488), one(8, S64, 96, 10971824)],
        93: [one(8, S64, 96, 7355696), one(8, S64, 96, 9202736)],
        116: [one(16, A128, 32, 6150320)],
        120: [one(8, S64, 48, 6150320), one(8, S64, 48, 7073840)],
        153: [two(4, WARPED, 24, 0), two(4, F16_480, 32, 25027392)],
        157: [two(2, F8_240, 48, 0), two(2, F8_240, 48, 6292992)],
        167: [two(1, F8_120, 64, 6292992), two(1, F8_120, 64, 8555136)],
        177: [two(2, F8_240, 48, 8555136)],
        181: [two(2, F8_240, 48, 6292992), two(4, F16_480, 32, 12585984)]}


def border(f):
    """Wie viele Punkte der Rand hat, und wie viele davon rechts und links neben einer Zeile"""
    beside = min(f.row//f.pixel-f.width, 34)
    return 2*(f.width+beside)+f.height*beside, beside
