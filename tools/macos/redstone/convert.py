#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 bobaknabe (https://github.com/TheHandsomeShr3k). Additional terms: NOTICE
"""convert.py: macht auf dem Mac des Spielers aus AMDs Datei den Ordner redstone/, mit dem die Bruecke Zwischenbilder rechnet.

  convert.py --dll DATEI --to ORDNER [--spirv-cross PFAD]     aus amd_fidelityfx_framegeneration_vk.dll
  convert.py --from ORDNER --to ORDNER [--spirv-cross PFAD]   aus dem Ordner amd/ in einem frueheren Ordner redstone/ (ohne Netz)
  convert.py --made-by                                        Pruefsumme dessen, was hier erzeugt
  convert.py --sums DATEI [--spirv-cross PFAD]                schreibt sums.py neu (nur zum Entwickeln: danach ist alles neu zu pruefen)
  convert.py --check ORDNER                                   0 = gut, 3 = von einer anderen Fassung (neu erzeugen), 4 = unvollstaendig oder veraendert

Nichts von AMD liegt in diesem Repository: Gewichte und Programme kommen aus der Datei, spirv-cross macht aus den Programmen Metal-Text, picture.py passt ihn an, unsere
eigenen Kerne fuer die Schichten des Netzes kommen dazu (net_text.py). Die Datei wird nie ausgefuehrt. Der Zielordner darf nicht da sein. Eine Zeile JSON sagt, wie es ausging;
Rueckgabe 5: spirv-cross fehlt, oder es schreibt anderen Text als den, mit dem alles geprueft ist. Nur die Standardbibliothek, Python 3.9."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
PARTS = ('amd.py', 'convert.py', 'clean_text.py', 'layout.py', 'net_text.py', 'picture.py', 'picture_text.py', 'plan.py', 'sums.py', 'weights.py')
OPTIONS = ('--msl', '--msl-version', '31000')


class Stop(Exception):
    def __init__(self, code, why):
        super().__init__(why)
        self.code = code


def made_by():
    """Eine Pruefsumme ueber alles, was den Inhalt des Ordners bestimmt"""
    h = hashlib.sha256()
    for name in PARTS:
        data = (HERE/name).read_bytes()
        h.update(b'%s %d\n' % (name.encode(), len(data))+data)
    return h.hexdigest()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def translate(files, cross, known=True):
    """Metal-Text zu jedem Programm. Er muss Zeichen fuer Zeichen der sein, mit dem geprueft wurde (known)."""
    import amd
    import sums
    tool = cross or shutil.which('spirv-cross') or next((p for p in ('/opt/homebrew/bin/spirv-cross', '/usr/local/bin/spirv-cross') if os.access(p, os.X_OK)), None)
    if not tool:
        raise Stop(5, 'spirv-cross is missing')
    raw = {}
    with tempfile.TemporaryDirectory() as folder:
        jobs = {}
        try:
            for n in amd.PROGRAMS:
                data = files['%d.spv' % n]
                path = os.path.join(folder, '%d.spv' % n)
                Path(path).write_bytes(amd.without_atomics(data) if n == 392 else data)
                jobs[n] = subprocess.Popen((tool, path)+OPTIONS, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            for n, job in jobs.items():
                out, err = job.communicate(timeout=60)
                if job.returncode:
                    raise Stop(5, 'spirv-cross fails at program %d: %s' % (n, err.decode('utf-8', 'replace').strip()[:200]))
                if known and digest(out) != sums.RAW.get(n):
                    raise Stop(5, 'spirv-cross writes another text for program %d than the version all of this was tested with' % n)
                raw[n] = out.decode()
        except (OSError, subprocess.TimeoutExpired) as e:
            raise Stop(5, 'spirv-cross does not run: %s' % e)
        finally:
            for job in jobs.values():
                if job.poll() is None:
                    job.kill()
                for pipe in (job.stdout, job.stderr):
                    pipe.close()
                job.wait()
    return raw


def build(files, cross):
    """{Name im Ordner: Inhalt}"""
    import amd
    import clean_text
    import net_text
    import picture
    import picture_text
    import plan
    import weights
    raw = translate(files, cross)
    entry = {n: 'main0' if name == 'main' else name for n, (_, _, name, _) in amd.PROGRAMS.items()}
    out = {'amd/'+name: data for name, data in files.items()}
    # 392 steht fuer sich: die Fassung mit 64-Bit-Atomics in Bildern soll ein M1 oder M2 nie uebersetzen muessen.
    texts = {'picture.metal': picture.text(raw, entry, [n for n in sorted(amd.PROGRAMS) if n != 392]),
             'picture-64.metal': picture.text(raw, entry, [392]), 'picture-32.metal': picture.text(raw, entry, [392], True),
             'clean.metal': picture_text.HEAD+picture.network(raw[190], entry[190])+clean_text.METAL, 'net-m5.metal': net_text.m5(), 'net-simd.metal': net_text.simd()}
    out.update({name: text.encode() for name, text in texts.items()})
    model, banks = files['model.bin'], {}
    for way, pack in (('m5', weights.m5), ('simd', weights.simd)):
        out['weights-%s.bin' % way], banks[way] = pack(model)
    sources = {name[:-6]: {'file': name, 'std': [4, 1] if name == 'net-m5.metal' else [3, 1]} for name in texts}
    for name in ('picture', 'picture-32', 'picture-64'):
        sources[name]['functions'] = 'fast'
    out['plan.json'] = json.dumps(plan.plan(banks, sources), separators=(',', ':')).encode()+b'\n'
    return out


def new_sums(files, cross):
    raw = translate(files, cross, False)
    text = (HERE/'sums.py').read_text()
    (HERE/'sums.py').write_text(text[:text.index('RAW = {')]+'RAW = {\n%s}\n' % ''.join("    %d: '%s',\n" % (n, digest(raw[n].encode())) for n in sorted(raw)))


def write(out, to):
    """Erst daneben, dann in einem Zug an den Platz"""
    to = Path(to)
    if to.exists():
        raise Stop(2, '%s is already there' % to)
    to.parent.mkdir(parents=True, exist_ok=True)
    temporary = Path(tempfile.mkdtemp(prefix='.'+to.name+'.', dir=str(to.parent)))
    try:
        for name, data in out.items():
            (temporary/name).parent.mkdir(exist_ok=True)
            (temporary/name).write_bytes(data)
        kept = {name: digest(data) for name, data in sorted(out.items()) if name != 'amd/LICENSE.txt'}
        (temporary/'redstone.json').write_text(json.dumps({'v': 1, 'made_by': made_by(), 'files': kept, 'tested': {}}, indent=1)+'\n')
        os.chmod(temporary, 0o755)
        temporary.rename(to)
    except BaseException:
        shutil.rmtree(temporary, ignore_errors=True)
        raise


def check(folder):
    folder = Path(folder)
    try:
        data = json.loads((folder/'redstone.json').read_text())
        files = data['files']
        if data['v'] != 1 or not isinstance(files, dict) or not {'plan.json', 'amd/model.bin'} <= set(files):
            return 4, 'redstone.json is of another kind'
        for name, sha in files.items():
            path = folder/name
            if '..' in Path(name).parts or Path(name).is_absolute() or not path.is_file():
                return 4, '%s is missing' % name
            if digest(path.read_bytes()) != sha:
                return 4, '%s is not as it was written' % name
        return (0, '') if data['made_by'] == made_by() else (3, 'made by another version')
    except (OSError, ValueError, KeyError, TypeError, AttributeError) as e:
        return 4, 'redstone.json: %s' % (e or type(e).__name__)


def main(argv):
    sys.path.insert(0, str(HERE))
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    what = p.add_mutually_exclusive_group(required=True)
    what.add_argument('--dll')
    what.add_argument('--from', dest='old')
    what.add_argument('--sums')
    what.add_argument('--check')
    what.add_argument('--made-by', action='store_true')
    p.add_argument('--to')
    p.add_argument('--spirv-cross', dest='cross')
    a = p.parse_args(argv)
    if a.made_by:
        print(made_by())
        return 0
    if not a.check and not a.sums and not a.to:
        p.error('--to is missing')
    start, code, why = time.monotonic(), 0, ''
    if a.check:
        code, why = check(a.check)
    else:
        import amd
        import picture
        try:
            if a.dll or a.sums:
                files = amd.from_dll(Path(a.dll or a.sums).read_bytes())
            else:
                old = Path(a.old)
                files = amd.from_folder(old/'amd' if (old/'amd').is_dir() else old)
            if a.sums:
                new_sums(files, a.cross)
            else:
                write(build(files, a.cross), a.to)
        except Stop as e:
            code, why = e.code, str(e)
        except picture.Odd as e:
            code, why = 5, str(e)
        except (amd.Wrong, OSError) as e:
            code, why = 1, str(e)
    print(json.dumps({'ok': not code, 'why': why, 'seconds': round(time.monotonic()-start, 2)}))
    return code


if __name__ == '__main__':
    sys.dont_write_bytecode = True
    sys.exit(main(sys.argv[1:]))
