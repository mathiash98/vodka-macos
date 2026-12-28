#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 bobaknabe (https://github.com/TheHandsomeShr3k). Additional terms: NOTICE
"""amd.py: liest aus AMDs Datei, was der Umwandler braucht: das Modell und die Programme (SPIR-V). Die Datei wird nie ausgefuehrt. Hier stehen nur Orte,
Groessen und Pruefsummen; alles andere kommt auf dem Mac des Spielers aus seiner eigenen Kopie von AMDs Datei."""
import hashlib
import struct

DLL = (36806928, 'd002dabff8c5e71eaa715fc99438cd4dc81230262a7897b16bc402efec3498b4')
MODEL = (14644400, 10657152, 'e356c70ad53bca39b27751154ddd71546e0a7c4c84003232ec43b9799bc4c748')
# Nummer des Schritts: (Ort in der Datei, Groesse, Name des Programms, Pruefsumme)
PROGRAMS = {
    0: (5069648, 9976, 'mlfi_4k_pass0', '32cfd446da2bf1df007aaf7dea1541223d769b6780c4e649618bb94e162011ba'),
    18: (2323712, 27920, 'mlfi_4k_pass18', 'b886a673c6ee6be62ca06e1167ee23d9a2e90608adf83d47d92c27abf248b14b'),
    54: (31091472, 149612, 'mlfi_4k_pass54', '434a2bc43bea8eca941223ba63d826d07ca4a1e826665c4138cdaa158c8e4a7a'),
    83: (35245504, 45096, 'mlfi_4k_pass83', '7684e3dfb60187ee97a81f32a129aee266eef26da753091511eb201d34f0cc5c'),
    112: (30937024, 31416, 'mlfi_4k_pass112', '73f6cd3af4b4a4ca747be46c2c540da11a5e80ff63b0be9abd2682926ecaad6d'),
    149: (31087184, 4280, 'mlfi_4k_pass149', '5adafdef02f00cd89f4becb6cd7b175365be4d130c05e98f7833dc257b86aae1'),
    150: (29191712, 3288, 'mlfi_4k_pass150', '3b9b12cf01d338030bae0546e5f9b0e47cd2d577a61a51751bb61b6cbe2f4362'),
    151: (7501872, 2648, 'mlfi_4k_pass151', '19f393a5c4a4724f9cef56a0e6c71a6f6477267f7fd782eac660da342f951ace'),
    152: (7483184, 18440, 'mlfi_4k_pass152', '08c2c1e614140d6758820150e184ead044c83ab8ea61f333796d1a6e5076b7ee'),
    190: (5332480, 18264, 'mlfi_4k_pass190', '8aed0215127ae5ddab25647df91c531820dccb3dca64c899b8c99d2f987b96f5'),
    388: (35359488, 9008, 'main', '6884a1de9d4150eaa6354fe45e1e884225024101c630e196b9a2c2b32d39f69d'),
    391: (35376288, 5004, 'main', '2a2a5b6951177669aca87999f86e37186ebd25522f7eccc1b0266869817e32b8'),
    392: (35381360, 4204, 'main', 'c5c6f8bc0950ad7bac3b504150be55b46df5db5945b3f690a1cf709be5a9d256'),
    393: (35385584, 9064, 'main', '9e4b71cb2b133afe529898f262a31702a020f6643b23fd7230511d75c9e224e6'),
}
LICENSE = """The model and the programs (SPIR-V) in this folder, and the texts and weights made from them in the folder above, come from the file
amd_fidelityfx_framegeneration_vk.dll of AMD's FidelityFX SDK 2.4.0 (https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK), which AMD
publishes under this licence:

Copyright (C) Advanced Micro Devices, Inc.

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to
deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or
sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
"""


class Wrong(Exception):
    """AMDs Datei oder ein Teil davon ist nicht die erwartete."""


def digest(data):
    return hashlib.sha256(data).hexdigest()


def part(data, what, sha):
    if digest(data) != sha:
        raise Wrong('%s is not the expected one' % what)
    return data


def from_dll(data):
    """{Name im Ordner amd/: Inhalt}"""
    if len(data) != DLL[0]:
        raise Wrong('the file has %d bytes instead of %d' % (len(data), DLL[0]))
    part(data, 'the file', DLL[1])
    out = {'model.bin': part(data[MODEL[0]:MODEL[0]+MODEL[1]], 'the model', MODEL[2]), 'LICENSE.txt': LICENSE.encode()}
    for n, (at, size, _, sha) in PROGRAMS.items():
        out['%d.spv' % n] = part(data[at:at+size], 'program %d' % n, sha)
    return out


def from_folder(folder):
    """Dasselbe aus einem Ordner amd/, der frueher so entstanden ist"""
    text = folder/'LICENSE.txt'
    out = {'model.bin': part((folder/'model.bin').read_bytes(), 'the model', MODEL[2]), 'LICENSE.txt': text.read_bytes() if text.is_file() else LICENSE.encode()}
    for n, (_, _, _, sha) in PROGRAMS.items():
        out['%d.spv' % n] = part((folder/('%d.spv' % n)).read_bytes(), 'program %d' % n, sha)
    return out


# ---- SPIR-V: Worte zu je 32 Bit, jede Anweisung beginnt mit Laenge << 16 | Nummer -------------------------------------------------------------------------
CAPABILITY, EXTENSION, NAME, TYPE_INT, TYPE_VECTOR, TYPE_IMAGE, VARIABLE, TEXEL_POINTER, ATOMIC_MAX, LOAD, BITCAST, IMAGE_WRITE = 17, 10, 5, 21, 23, 25, 59, 60, 239, 61, 124, 99
RG32UI, R64UI = 35, 40


def words(data):
    w = () if len(data) % 4 else struct.unpack('<%dI' % (len(data)//4), data)
    if len(w) < 5 or w[0] != 0x07230203:
        raise Wrong('no SPIR-V')
    return w


def instructions(w):
    at = 5
    while at < len(w):
        n = w[at] >> 16
        if not n or at+n > len(w):
            raise Wrong('broken SPIR-V')
        yield w[at] & 0xFFFF, w[at:at+n]
        at += n


def without_atomics(data):
    """spirv-cross kennt keine 64-Bit-Atomics in Bildern. Aus dem Bild mit einem 64-Bit-Wert je Punkt wird eines mit zwei 32-Bit-Werten, aus dem Groesser-Werden ein
    einfaches Schreiben beider. picture.py ersetzt dieses Schreiben im Text durch das, was wirklich geschehen soll."""
    w = words(data)
    rows = list(instructions(w))
    ints = {r[1]: r[2:4] for op, r in rows if op == TYPE_INT}
    uint = next(i for i, v in ints.items() if v == (32, 0))
    ulong = next(i for i, v in ints.items() if v == (64, 0))
    pair = next(r[1] for op, r in rows if op == TYPE_VECTOR and r[2:4] == (uint, 2))
    images = [r[1] for op, r in rows if op == TYPE_IMAGE and r[2] == ulong and r[8] == R64UI]
    if len(images) != 1:
        raise Wrong('expected one image of 64 bits')
    out, fresh, pointers, done = [], w[3], {}, 0
    for op, r in rows:
        if op == EXTENSION or op == CAPABILITY and r[1] == 12:              # Int64Atomics
            continue
        if op == CAPABILITY and r[1] == 5016:                               # Int64ImageEXT -> StorageImageExtendedFormats
            r = (r[0], 49)
        elif op == TYPE_IMAGE and r[1] == images[0]:
            r = r[:2]+(uint,)+r[3:8]+(RG32UI,)+r[9:]
        elif op == TEXEL_POINTER:
            pointers[r[2]] = r[3], r[4]
            continue
        elif op == ATOMIC_MAX:
            image, where = pointers[r[3]]
            out += [4 << 16 | LOAD, images[0], fresh, image, 4 << 16 | BITCAST, pair, fresh+1, r[6], 4 << 16 | IMAGE_WRITE, fresh, where, fresh+1]
            fresh, done = fresh+2, done+1
            continue
        out += r
    if done != 1 or len(pointers) != 1:
        raise Wrong('expected one atomic step')
    out = list(w[:3])+[fresh, w[4]]+out
    return struct.pack('<%dI' % len(out), *out)
