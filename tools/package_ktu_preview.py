#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Assemble the unofficial KTU test module; never embed an APK or advertise OTA."""
import argparse
import hashlib
import io
from pathlib import Path
import stat
import struct
import subprocess
import zipfile

ROOT = Path(__file__).resolve().parents[1]
BASE_DAEMON_GIT = '4b8527a31b193765225df0d174d00546ffc140cc'  # f5452f6, Git blob.
CORE = ['LICENSE', 'NOTICE.md', 'action.sh', 'api.sh', 'app_categories.conf', 'app_modes.conf', 'customize.sh',
        'games.txt', 'module.prop', 'post-fs-data.sh', 'service.sh', 'socfreq.conf', 'socfreqd', 'uninstall.sh', 'vendors.txt',
        'META-INF/com/google/android/updater-script', 'META-INF/com/google/android/update-binary',
        'tools/collect_crash.sh', 'tools/fix_metamodule.sh', 'tools/safemode.sh']


def elf(body):
    if not (len(body) >= 64 and body.startswith(b'\x7fELF\x02\x01\x01')):
        raise ValueError('not a little endian ELF64 probe')
    e_type, machine = struct.unpack_from('<HH', body, 16)
    offset = struct.unpack_from('<Q', body, 32)[0]
    entsize, count = struct.unpack_from('<HH', body, 54)
    if (e_type, machine, entsize) != (2, 183, 56) or not 1 <= count <= 64 or offset + count * entsize > len(body):
        raise ValueError('unexpected native ELF format')
    segments = [struct.unpack_from('<IIQQQQQQ', body, offset+i*entsize) for i in range(count)]
    if any(p[0] in (2,3) for p in segments):
        raise ValueError('probe must not require an Android linker or shared library')
    loads = [p for p in segments if p[0] == 1]
    if not loads or any(p[-1] < 16384 or (p[2]-p[3]) % 16384 for p in loads):
        raise ValueError('probe must support 16 KiB pages')


def zip_blob(items):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf,'w',zipfile.ZIP_DEFLATED,compresslevel=9) as z:
        for name,(data,exe) in sorted(items.items()):
            info=zipfile.ZipInfo(name,(2026,12,9,0,0,0))
            info.create_system=3
            info.external_attr=(stat.S_IFREG | (0o755 if exe else 0o644)) << 16
            z.writestr(info,data,compress_type=zipfile.ZIP_DEFLATED,compresslevel=9)
    return buf.getvalue()


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--probe', type=Path, required=True)
    p.add_argument('--daemon', type=Path, required=True, help='Build with tools/build_ai_app_caps.sh')
    p.add_argument('--out', type=Path, required=True)
    args=p.parse_args()
    probe=args.probe.read_bytes()
    elf(probe)
    stock=(ROOT/'socfreqd').read_bytes()
    if hashlib.sha1(f'blob {len(stock)}\0'.encode()+stock).hexdigest()!=BASE_DAEMON_GIT:
        raise SystemExit('SoC Beta9 reference daemon does not match pinned upstream')
    core=args.daemon.read_bytes()
    elf(core)
    version=subprocess.check_output([str(args.daemon.resolve()),'ai-context-version'], timeout=5)
    if core == stock or version != b'2\n':
        raise SystemExit('Need the rebuilt device-aware daemon (API level 2), not the original Beta9 ELF')
    paths=CORE+list('adapt/'+p.name for p in (ROOT/'adapt').glob('*.conf'))+list('scripts/'+p.name for p in (ROOT/'scripts').iterdir() if p.is_file())
    items={p:((ROOT/p).read_bytes(),p.endswith('.sh') or p.endswith('update-binary') or p=='socfreqd') for p in paths}
    data=items['module.prop'][0].decode('utf8')
    lines=[]
    for li in data.splitlines():
        if li.startswith('updateJson='): continue
        if li.startswith('name='): li='name=Soc智能限频 · KTU 测试'
        if li.startswith('version='): li='version=V2.5 Beta9 KTU-AI Preview 2'
        if li.startswith('versionCode='): li='versionCode=25020'
        if li.startswith('description='): li='description=基于 Beta9，支持 KTU 帧提交和设备感知 AI；智能/限频及应用档隔离。APK 单独安装，不内置 App 或 OTA。'
        lines.append(li)
    items['module.prop']=(('\n'.join(lines)+'\n').encode(),False)
    items['socfreqd']=(core,True)
    items['ktufps']=(probe,True)
    art=zip_blob(items)
    args.out.parent.mkdir(parents=True,exist_ok=True)
    args.out.write_bytes(art)
    with zipfile.ZipFile(args.out) as z:
        assert z.testzip() is None and set(z.namelist())==set(items)
        assert z.read('socfreqd') == core and z.read('ktufps') == probe
        assert z.getinfo('ktufps').external_attr >> 16 & 0o111
        assert not any(s.endswith('.apk') or s.startswith(('server/','webroot/')) for s in z.namelist())
    print(f'{len(art)} B {hashlib.sha256(art).hexdigest()} {args.out.name} ({len(items)} files)')

if __name__=='__main__': main()
