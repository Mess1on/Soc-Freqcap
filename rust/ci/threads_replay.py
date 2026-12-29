# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Run the same test-only probes against a trusted checkout, without editing it."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


def instrument(src, filename, anchor, extra):
    path = src / filename
    body = path.read_text()
    if body.count(anchor) != 1:
        raise ValueError(f'expected one {anchor} in {path}')
    path.write_text(body.replace(anchor, anchor + '\n' + extra))


def run():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('checkout', type=Path, nargs='?', default=Path('.'))
    args = cli.parse_args()
    root = args.checkout.resolve(strict=True)
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix='sf-thread-replay-') as d:
        temp = Path(d).resolve(strict=True)
        for unit in 'runtime device core-crate foreground sensors fas resources events diagnostics'.split():
            crate = Path('r4') / unit
            shutil.copytree(root / crate / 'src', temp / crate / 'src')
            shutil.copyfile(root / crate / 'Cargo.toml', temp / crate / 'Cargo.toml')
        for f in ('r4/runtime/Cargo.lock', 'scripts/thread_profile.conf', 'adapt/_generic.conf'):
            (temp / f).parent.mkdir(exist_ok=True)
            shutil.copyfile(root / f, temp / f)
        src = temp / 'r4/runtime/src'
        shutil.copyfile(Path(__file__).with_suffix('.rs'), src / 'threads/replay.rs')
        instrument(src, 'threads/fixtures.rs', 'use super::*;', '#[path="replay.rs"] pub(super) mod replay;')
        probes = [
            ('threads.rs', 'fn text(path: &Path, limit: usize) -> io::Result<Vec<u8>> {', 'read'),
            ('threads.rs', 'fn discover(&mut self, p: &Paths, cfg: &Config, plan: Plan, input: &Input) -> io::Result<()> {', 'discover'),
            ('threads.rs', 'let mut batch = Vec::new();', 'tasks'),
            ('threads.rs', 'permit: &impl Fn() -> bool,\n    ) -> io::Result<()> {', 'apply'),
            ('threads.rs', 'fn restore_one(&mut self, p: &Paths, tid: i32' +
             (', hint: &mut LeaderHint' if 'struct LeaderHint(' in (src / 'threads.rs').read_text() else '') +
             ') -> io::Result<()> {', 'restore_one'),
            ('threads/journal.rs', 'pub(super) fn save(&mut self, p: &Paths) -> io::Result<()> {', 'journal'),
            ('threads/fixtures.rs', 'fn affinity_get(tid: i32) -> io::Result<Option<Mask>> {', 'get'),
            ('threads/fixtures.rs', 'fn affinity_set(tid: i32, mask: Mask) -> io::Result<bool> {', 'set'),
        ]
        for file, anchor, name in probes:
            cmd = 'count' if name in ('read', 'get', 'set') else 'timer'
            instrument(src, file, anchor, f'let _probe = crate::threads::fixtures::replay::{cmd}("{name}");')
        # Stop the task timer on the successful path before entering apply_batch.
        path = src / 'threads.rs'
        body = path.read_text()
        anchor = 'self.apply_batch(p, batch, &authorized)?;'
        if body.count(anchor) != 1:
            raise ValueError('apply anchor changed')
        path.write_text(body.replace(anchor, 'drop(_probe);\n' + anchor))
        env = dict(os.environ, TMPDIR=str(temp), CARGO_NET_OFFLINE='true')
        subprocess.run(['cargo', 'test', '--offline', '--locked', '--manifest-path',
                        'r4/runtime/Cargo.toml', '--lib', '--features', 'preview', '--',
                        '--ignored', '--exact', 'threads::fixtures::replay::isolated_replay',
                        '--nocapture', '--test-threads=1'], cwd=temp, env=env, check=True)


if __name__ == '__main__':
    run()
