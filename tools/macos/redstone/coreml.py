#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 bobaknabe (https://github.com/TheHandsomeShr3k). Additional terms: NOTICE
"""coreml.py: schreibt ein kleines Netz als Core-ML-Paket (.mlpackage), nur mit der Standardbibliothek. Uebersetzt wird es auf demselben Mac von CoreML.framework selbst
(MLModel.compileModel), dazu braucht es weder Xcode noch coremltools.

Ein Paket sind drei Dateien: Manifest.json, das Modell als Protobuf (hier ein ML Program der Fassung 7, macOS 13) und weight.bin mit den Gewichten. Apple beschreibt alle drei
offen in seinen coremltools (mlmodel/format/*.proto, MILBlob/Blob/StorageFormat.hpp). Hier steht nur, was die Netze in neural.py brauchen: FP16, feste Groessen, wenige
Schichten. Alle Felder liegen als (1, Kanaele, Zeilen, Spalten)."""
from array import array
import json
from pathlib import Path
import struct
import uuid

VERSION, OPSET = 7, 'CoreML6'
BOOL, STRING, HALF, INT = 1, 2, 10, 23                                  # MIL.proto, DataType
ARRAY_HALF = 65552                                                      # FeatureTypes.proto, ArrayDataType.FLOAT16
BLOB_HALF = 1                                                           # BlobDataType.Float16


# ---- Protobuf: Nummer des Feldes und Art, dann der Wert ----------------------------------------------------------------------------------------------------
def varint(n):
    n &= (1 << 64)-1
    out = bytearray()
    while n > 127:
        out.append(n & 127 | 128)
        n >>= 7
    out.append(n)
    return bytes(out)


def number(field, n):
    return varint(field << 3)+varint(n)


def part(field, *data):
    """Ein Text oder eine Nachricht in einem Feld"""
    data = b''.join(d.encode() if isinstance(d, str) else d for d in data)
    return varint(field << 3 | 2)+varint(len(data))+data


def entry(field, name, value):
    """Ein Eintrag einer map<string, ...>"""
    return part(field, part(1, name), part(2, value))


# ---- MIL ---------------------------------------------------------------------------------------------------------------------------------------------------
def kind(data, shape=()):
    """ValueType: ein Feld aus Zahlen"""
    return part(1, number(1, data), number(2, len(shape)), *[part(3, part(1, number(1, n))) for n in shape])


def value(data, shape, field, packed):
    """Value mit den Zahlen darin. field: welche Liste in TensorValue"""
    return part(2, kind(data, shape))+part(3, part(1, part(field, part(1, packed))))


def constant(v):
    """Value zu einem Text, einem Ja oder Nein, einer ganzen Zahl, einer Bruchzahl (FP16) oder einer Liste ganzer Zahlen"""
    if isinstance(v, str):
        return value(STRING, (), 4, v)
    if isinstance(v, bool):
        return value(BOOL, (), 3, varint(v))
    if isinstance(v, int):
        return value(INT, (), 2, varint(v))
    if isinstance(v, float):
        return value(HALF, (), 7, struct.pack('<e', v))
    return value(BOOL if isinstance(v[0], bool) else INT, (len(v),), 3 if isinstance(v[0], bool) else 2, b''.join(map(varint, v)))


class Net:
    """Ein Netz. Jede Schicht gibt den Namen ihres Ergebnisses; shape sagt dessen Groesse."""

    def __init__(self, **inputs):
        self.shape = {n: tuple(s) for n, s in inputs.items()}
        self.inputs, self.outputs, self.steps, self.count = list(inputs), [], [], 0
        self.weights, self.blobs = bytearray(64), 0                     # vorn steht, wie viele Stuecke folgen

    # ---- Bausteine
    def name(self, what):
        self.count += 1
        return '%s_%d' % (what, self.count)

    def step(self, op, shapes, arguments, attributes=b'', names=None):
        names = names or [self.name(op) for _ in shapes]
        self.shape.update(zip(names, shapes))
        binds = b''.join(entry(2, key, b''.join(part(1, part(1, n)) for n in ([v] if isinstance(v, str) else v))) for key, v in arguments.items())
        self.steps.append(part(3, part(1, op), binds, *[part(3, part(1, n), part(2, kind(HALF, s))) for n, s in zip(names, shapes)], entry(5, 'name', constant(names[0])), attributes))
        return names

    def const(self, v):
        """Eine Zahl, eine Liste oder ein Text als eigener Schritt"""
        name, listed = self.name('c'), isinstance(v, (list, tuple))
        data = STRING if isinstance(v, str) else BOOL if isinstance(v[0] if listed else v, bool) else HALF if isinstance(v, float) else INT
        self.steps.append(part(3, part(1, 'const'), part(3, part(1, name), part(2, kind(data, (len(v),) if listed else ()))), entry(5, 'name', constant(name)), entry(5, 'val', constant(v))))
        return name

    def blob(self, halves, shape):
        """Gewichte in weight.bin: 64 Bytes Beschreibung, dahinter die Zahlen, beides auf 64 Bytes"""
        data = halves.tobytes()
        want = 2
        for n in shape:
            want *= n
        if len(data) != want:
            raise ValueError('%d bytes of weights instead of %d' % (len(data), want))
        self.weights += bytes(-len(self.weights) % 64)
        at = len(self.weights)
        self.weights += struct.pack('<IIQQQ32x', 0xDEADBEEF, BLOB_HALF, len(data), at+64, 0)+data
        self.blobs += 1
        name = self.name('w')
        where = part(2, kind(HALF, shape))+part(5, part(1, '@model_path/weights/weight.bin'), number(2, at))
        self.steps.append(part(3, part(1, 'const'), part(3, part(1, name), part(2, kind(HALF, shape))), entry(5, 'name', constant(name)), entry(5, 'val', where)))
        return name

    # ---- Schichten
    def conv(self, x, weights, shape, bias=None, stride=1, before=0, after=0, groups=1):
        """weights: (Ausgaenge, Eingaenge je Gruppe, Zeilen, Spalten). before, after: Nullen vor und hinter Zeilen und Spalten"""
        _, _, h, w = self.shape[x]
        size = [(n+before+after-k)//stride+1 for n, k in zip((h, w), shape[2:])]
        a = {'x': x, 'weight': self.blob(weights, shape), 'strides': self.const([stride]*2), 'pad_type': self.const('custom'), 'pad': self.const([before, after]*2),
             'dilations': self.const([1, 1]), 'groups': self.const(groups)}
        if bias is not None:
            a['bias'] = self.blob(bias, (shape[0],))
        return self.step('conv', [(1, shape[0], *size)], a)[0]

    def double(self, x, weights, shape, bias):
        """2x2 zurueck auf die doppelte Groesse. weights: (Eingaenge, Ausgaenge, 2, 2)"""
        _, _, h, w = self.shape[x]
        return self.step('conv_transpose', [(1, shape[1], 2*h, 2*w)], {
            'x': x, 'weight': self.blob(weights, shape), 'bias': self.blob(bias, (shape[1],)), 'strides': self.const([2, 2]), 'pad_type': self.const('valid'),
            'pad': self.const([0]*4), 'dilations': self.const([1, 1]), 'groups': self.const(1)})[0]

    def leaky(self, x, slope):
        return self.step('leaky_relu', [self.shape[x]], {'x': x, 'alpha': self.const(slope)})[0]

    def relu(self, x):
        return self.step('relu', [self.shape[x]], {'x': x})[0]

    def add(self, x, y):
        return self.step('add', [self.shape[x]], {'x': x, 'y': y})[0]

    def softmax(self, x):
        """Ueber die Kanaele"""
        return self.step('softmax', [self.shape[x]], {'x': x, 'axis': self.const(1)})[0]

    def join(self, *xs):
        """Kanaele hintereinander"""
        shape = self.shape[xs[0]]
        return self.step('concat', [(1, sum(self.shape[x][1] for x in xs), *shape[2:])], {'values': list(xs), 'axis': self.const(1), 'interleave': self.const(False)})[0]

    def channels(self, x, first, end):
        """Ein Teil der Kanaele"""
        _, c, h, w = self.shape[x]
        return self.step('slice_by_index', [(1, end-first, h, w)], {'x': x, 'begin': self.const([0, first, 0, 0]), 'end': self.const([1, end, h, w]),
                                                                    'end_mask': self.const([True, False, True, True])})[0]

    def output(self, x, name):
        """Was herauskommt, unter diesem Namen"""
        self.outputs += self.step('identity', [self.shape[x]], {'x': x}, names=[name])

    # ---- Schreiben
    def model(self):
        def told(name):                                                 # FeatureDescription
            return part(1, name)+part(3, part(5, part(1, b''.join(map(varint, self.shape[name]))), number(2, ARRAY_HALF)))
        block = b''.join(part(2, n) for n in self.outputs)+b''.join(self.steps)
        function = b''.join(part(1, part(1, n), part(2, kind(HALF, self.shape[n]))) for n in self.inputs)+part(2, OPSET)+entry(3, OPSET, block)
        about = b''.join(part(1, told(n)) for n in self.inputs)+b''.join(part(10, told(n)) for n in self.outputs)
        return number(1, VERSION)+part(2, about)+part(502, number(1, 1), entry(2, 'main', function))

    def write(self, folder):
        """Das Paket. Derselbe Inhalt gibt dieselben Bytes."""
        folder = Path(folder)
        data = folder/'Data/com.apple.CoreML'
        (data/'weights').mkdir(parents=True)
        struct.pack_into('<II', self.weights, 0, self.blobs, 2)
        (data/'model.mlmodel').write_bytes(self.model())
        (data/'weights/weight.bin').write_bytes(self.weights)
        ids = [str(uuid.uuid5(uuid.NAMESPACE_URL, 'com.apple.CoreML/'+n)).upper() for n in ('model.mlmodel', 'weights')]
        items = [{'author': 'com.apple.CoreML', 'description': 'CoreML Model '+what, 'name': n, 'path': 'com.apple.CoreML/'+n}
                 for what, n in (('Specification', 'model.mlmodel'), ('Weights', 'weights'))]
        (folder/'Manifest.json').write_text(json.dumps({'fileFormatVersion': '1.0.0', 'itemInfoEntries': dict(zip(ids, items)), 'rootModelIdentifier': ids[0]}, indent=1)+'\n')


def halves(values):
    """Bruchzahlen als FP16"""
    return array('H', struct.pack('<%de' % len(values), *values))
