# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Isolated api.sh/compact.api contract, optionally compared with a trusted old api.sh.

From the repository root: python3 -B rust/ci/test_scene.py [--legacy ../old/api.sh]
Only the library is linked. No production main, Android paths or hardware actions.
"""
from argparse import ArgumentParser
import json
import os
from pathlib import Path
import subprocess as sp
import time
from tempfile import TemporaryDirectory

from compact import api as compact_api


# Only a freshly-created private fixture may run scene-tx. Stop is simulated;
# no lifecycle, deep-sleep, affinity, hardware or real status calls are made.
DRIVER = r'''
use socfreqd_runtime::{dispatch, Paths};
use std::{env,fs,io::Write,path::PathBuf};
fn main() {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    let root = PathBuf::from(env::var_os("SCENE_FIXTURE").unwrap());
    assert_eq!(root.parent(),Some(std::path::Path::new(env!("SCENE_TEST_PARENT"))));
    assert!(root.join("fixture").is_file());
    let p = Paths::at(&root);
    assert_eq!(p.data, PathBuf::from(env::var_os("SOCFREQ_DATA_DIR").unwrap()));
    let cmd = args.first().unwrap().to_str().unwrap();
    writeln!(fs::OpenOptions::new().create(true).append(true).open(root.join("trace")).unwrap(),"{}",cmd).unwrap();
    match cmd {
        "scene-tx" => std::process::exit(dispatch(&p,&args).unwrap()),
        "stop" => (),
        "version" => println!("socfreqd {}",socfreqd_runtime::VERSION),
        "owner-status" => println!("alive=0"),
        _ => panic!("unexpected command"),
    }
}
'''


def build(parent):
    result = sp.run(['cargo', 'build', '--manifest-path', 'r4/runtime/Cargo.toml',
                     '--features', 'preview', '--locked', '--offline', '--lib', '--message-format=json'],
                    stdout=sp.PIPE, text=True, check=True)
    libs = [Path(f) for line in result.stdout.splitlines() for f in json.loads(line).get('filenames', [])
            if f.endswith('.rlib')]
    runtime, = [f for f in libs if f.name == 'libsocfreqd_runtime.rlib']
    driver = parent / 'driver'
    sp.run(['rustc', '--edition=2021', '--extern', f'socfreqd_runtime={runtime}',
            *sorted({f'-Ldependency={f.parent}' for f in libs}), '-o', driver, '-'],
           input=DRIVER, check=True, text=True, env=dict(os.environ, SCENE_TEST_PARENT=str(parent)))
    return driver


FILES = ('app_modes.conf', 'app_categories.conf', 'games.txt')
OLD = (b'# untouched\r\n demo.a =full\r\ndemo.b=55:40\ndemo.other=full',
       b'video_cpu=44\r\n ViDeO = demo.a\r\nTOOL=demo.b\nnews=demo.other',
       b'# note\r\n\tdemo.a \r\ndemo.other\n\ndemo.b')


class Fixture:
    def __init__(self, parent, driver, api):
        self.temp = TemporaryDirectory(dir=parent)
        self.root = Path(self.temp.name)
        (self.root / 'fixture').touch()
        self.data = self.root / 'data/adb/soc_freqcap'
        self.module = self.root / 'data/adb/modules/soc_freqcap'
        self.module.mkdir(parents=True)
        self.data.mkdir(parents=True)
        self.script = self.module / 'api.sh'
        self.script.write_text(api)
        self.bin = self.module / 'socfreqd'
        os.link(driver, self.bin)
        self.pending = self.data / '.scene.pending'
        self.env = dict(PATH=os.environ['PATH'], TMPDIR=str(self.root), LC_ALL='C',
                        SCENE_FIXTURE=str(self.root), SOCFREQ_DATA_DIR=str(self.data))
        (self.data / 'socfreq.conf').write_text('STRATEGY=cap\n')

    def seed(self, inputs):
        for name, value in zip(FILES, inputs):
            if value is not None:
                (self.data / name).write_bytes(value)

    def snapshot(self):
        return tuple((p.read_bytes(), p.stat().st_mode & 0o777) if p.exists() else None
                     for p in (self.data / n for n in FILES))

    def call(self, *args, direct=False):
        command = [self.bin] if direct else ['bash', self.script]
        r = sp.run([*command, *args], env=self.env, cwd=self.root, capture_output=True,
                   timeout=12, stdin=sp.DEVNULL)
        assert not (self.data / '.api-write.lock').exists()
        return r.returncode, r.stdout, r.stderr

    def trace(self):
        f = self.root / 'trace'
        return f.read_text().splitlines() if f.exists() else []


def replay(parent, driver, api, variant):
    outputs = []
    def case(args, expected, old=OLD, defaults=None):
        f = Fixture(parent, driver, api)
        f.seed(old)
        if defaults:
            (f.module / FILES[1]).write_text('news=loose.entry\n')
            if defaults == 'data':
                (f.data / 'defaults').mkdir()
                (f.data / 'defaults' / FILES[1]).write_text('audio=default.entry\n')
        before = f.snapshot()
        result = f.call('app_scene_set', *args)
        assert result == expected, (variant, args[:4], result, expected)
        assert not f.pending.exists()
        after = f.snapshot()
        if result[0] != 0:
            assert after == before
        else:
            assert all(v and v[1] == 0o644 for v in after)
            if old == OLD:
                category = b'' if args[0] in ('game', 'none') else b''.join(
                    f'{args[0]}=demo.{n}\n'.encode() for n in 'ba')
                assert tuple(v[0] for v in after) == (
                    b'# untouched\ndemo.other=full\n', b'video_cpu=44\nnews=demo.other\n' + category,
                    b'# note\ndemo.other\n\n' + (b'demo.b\ndemo.a\n' if args[0] == 'game' else b''))
            if defaults:
                prefix = b'audio=default.entry\n' if defaults == 'data' else (
                    b'' if 'compact' in variant else b'news=loose.entry\n')
                assert after[1][0] == prefix + b'video=demo.a\n'
        outputs.append((result, after))
        f.temp.cleanup()

    for scene in ['game', 'none', 'video', 'news', 'reading', 'social', 'audio']:
        case([scene, 'demo.b', 'demo.a', 'demo.b'], (0, b'OK 3\n', b''))
    for defaults in ['data', 'module']:
        case(['video', 'demo.a'], (0, b'OK 1\n', b''), (None, None, None), defaults)
    for args, reason in [([], 'BAD_CAT'), (['tool', 'demo.a'], 'BAD_CAT'), (['none'], 'BAD_ARGS'),
                         (['none'] + ['a.b'] * 301, 'BAD_ARGS')]:
        case(args, (1, b'', f'E/{reason}\n'.encode()))
    for bad in ['a..b', '.a', 'b.', 'abc', 'a/b.c', 'a.b:sub', 'a.b\n', 'a.' + 'b'*254]:
        case(['game', bad], (1, b'', b'E/BAD_PKG\n'))
    case(['none'] + ['_1.' + '1'*252] * 300, (0, b'OK 300\n', b''), (None, None, None))
    for scene in ['game', 'audio']:
        for n in [511, 512]:
            lines = b''.join(f'demo.app{i}\n'.encode() for i in range(n))
            old = (None, None, lines) if scene == 'game' else (None, b'social=x.y\n'*n, None)
            case([scene, 'demo.end'], (8, b'', b'E/LIMIT\n') if n == 512 else (0, b'OK 1\n', b''), old)
    print(variant, len(outputs), 'scene contracts')
    return outputs


def recovery(parent, driver, api):
    f = Fixture(parent, driver, api)
    f.seed(OLD)
    assert f.call('scene-tx', 'set', 'game', 'demo.a', direct=True) == (5, b'', b'E/WRITE\n')
    assert f.call('scene_recover') == (0, b'OK recovered\n', b'')
    assert f.trace() == ['scene-tx']  # no native call for an absent journal
    f.pending.mkdir()
    (f.pending / 'modes.old').write_text('demo.old=full\r\n')
    (f.pending / 'categories.absent').touch()
    (f.pending / 'games.old').write_text('demo.old\n')
    assert f.call('ping') == (0, b'PONG\n', b'')
    assert f.snapshot() == ((b'demo.old=full\r\n', 0o600), None, (b'demo.old\n', 0o600))
    assert f.call('scene_recover') == (0, b'OK recovered\n', b'')
    assert f.trace() == ['scene-tx']*2
    f.pending.mkdir()
    (f.pending / 'modes.absent').touch()
    before = f.snapshot()
    for args in [('scene_recover',), ('app_scene_set', 'game', 'demo.old'), ('ping',)]:
        assert f.call(*args) == (5, b'', b'E/RECOVERY\n')
        assert f.pending.is_dir() and f.snapshot() == before
    for command in ['stop', 'pause']:
        assert f.call(command) == (0, b'OK paused\n', b'')
        assert (f.data / 'pause').is_file() and f.pending.is_dir() and f.snapshot() == before
    assert f.trace().count('scene-tx') == 5
    f.temp.cleanup()
    f = Fixture(parent, driver, api)
    f.pending.symlink_to('missing')
    assert f.call('scene_recover') == (5, b'', b'E/RECOVERY\n') and f.pending.is_symlink()
    f.temp.cleanup()
    f = Fixture(parent, driver, api)
    f.seed(OLD)
    before = f.snapshot()
    f.bin.unlink()
    f.bin.write_text('#!/bin/sh\necho E/WRITE >&2; exit 5\n')
    f.bin.chmod(0o700)
    assert f.call('app_scene_set', 'game', 'demo.a') == (5, b'', b'E/WRITE\n')
    assert f.snapshot() == before and not f.pending.exists()
    f.temp.cleanup()


def resume_legacy(parent, driver, api, legacy):
    # Stop the old Shell immediately before/after each rename, leaving its real
    # .old and .absent records. Do not carry any fault injection into the API.
    rename = '  mv -f "$SCENE_TX/$k" "$dst" && [ ! -e "$SCENE_TX/$k" ] && [ -f "$dst" ]'
    assert legacy.count(rename) == 1
    for key in ['modes', 'categories', 'games']:
        stop = f'  [ "$k" != {key} ] || exit 93'
        for injection in [stop + '\n' + rename, rename + ' || exit 94\n' + stop]:
            f = Fixture(parent, driver, legacy.replace(rename, injection))
            f.seed((OLD[0], None, OLD[2]))
            before = f.snapshot()
            assert f.call('app_scene_set', 'video', 'demo.a') == (93, b'', b'')
            assert f.pending.is_dir() and not f.trace()
            f.script.write_text(api)
            for _ in range(2):
                assert f.call('scene_recover') == (0, b'OK recovered\n', b'')
                assert not f.pending.exists() and f.snapshot() == before
            assert f.trace() == ['scene-tx']
            f.temp.cleanup()
    print('6 legacy publication interruptions recovered twice')


def concurrent(parent, driver, api):
    f = Fixture(parent, driver, api)
    f.seed((b'demo.a=full\ndemo.b=full\n', b'video=demo.a\n', b'demo.b\n'))
    writers = [sp.Popen(['bash', f.script, 'app_scene_set', scene, package], cwd=f.root, env=f.env,
                        stdout=sp.PIPE, stderr=sp.PIPE, stdin=sp.DEVNULL)
               for scene, package in [('audio', 'demo.b'), ('game', 'demo.a')]]
    for writer in writers:
        output = writer.communicate(timeout=12)
        assert writer.returncode == 0 and output == (b'OK 1\n', b''), output
    assert f.snapshot() == ((b'', 0o644), (b'audio=demo.b\n', 0o644), (b'demo.a\n', 0o644))
    assert not f.pending.exists() and not (f.data / '.api-write.lock').exists()
    f.temp.cleanup()


def benchmark(parent, driver, old, new, variant):
    pairs=[]
    for i in range(12):
        results={}
        for label,script in ([('old',old),('new',new)] if i%2==0 else [('new',new),('old',old)]):
            f=Fixture(parent,driver,script)
            f.seed(OLD)
            start=time.perf_counter_ns()
            response=f.call('app_scene_set','audio','demo.a','demo.b')
            elapsed=time.perf_counter_ns()-start
            assert response==(0,b'OK 2\n',b'')
            results[label]=(response,f.snapshot(),elapsed)
            f.temp.cleanup()
        assert results['old'][:2]==results['new'][:2]
        pairs.append([results[key][2] for key in ['old','new']])
    print(variant, 'identical app_scene_set paired ns',json.dumps(pairs))


def main():
    assert __debug__
    parser = ArgumentParser()
    parser.add_argument('--legacy', type=Path)
    args = parser.parse_args()
    os.umask(0o077)
    with TemporaryDirectory(prefix='scene-api-') as temp:
        parent = Path(temp).resolve()
        driver = build(parent)
        for variant, render in [('source', str), ('compact', compact_api)]:
            api = render(Path('api.sh').read_text())
            sp.run(['bash', '-n'], input=api, text=True, check=True)
            outputs = replay(parent, driver, api, variant)
            if args.legacy:
                legacy = render(args.legacy.read_text())
                assert outputs == replay(parent, driver, legacy, 'old-'+variant)
                resume_legacy(parent, driver, api, legacy)
                benchmark(parent,driver,legacy,api,variant)
            recovery(parent, driver, api)
            concurrent(parent, driver, api)
            print(variant, 'recovery, lock, concurrent writers, stop/pause, no fallback: OK')


if __name__ == '__main__':
    main()
