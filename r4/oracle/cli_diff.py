# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Compare stdout, stderr and status. No generated expected output."""
from pathlib import Path
import itertools, os, subprocess, sys, tempfile, zipfile
ref=Path('build/whole/original').resolve();new=Path(sys.argv[1]).resolve()
assert os.getuid()!=0 and os.environ.get('GITHUB_ACTIONS')=='true'
count=0
def compare(*args, stdin=b''):
    global count
    assert args[0] in {'icon','iconpath','label','labels','score','version','probe_min','ai-active-mode','ai-context-version','status'}
    def run(bin):
        r=subprocess.run([bin,*args],input=stdin,capture_output=True,timeout=4,cwd='build/whole')
        assert r.returncode>=0
        return (r.returncode,r.stdout,r.stderr)
    a=run(ref);b=run(new)
    if a!=b:
        print('different',args,'stdin',stdin[:120])
        for key,x,y in zip(['status','stdout','stderr'],a,b):
            if x!=y:print(key,repr(x)[:400],repr(y)[:400])
        raise AssertionError(args)
    count+=1
for cmd in ('version','ai-context-version','status','probe_min','ai-active-mode','label','labels','icon','iconpath','score'):
    compare(cmd);compare(cmd,'--extra');compare(cmd,'多余 参数')
for line in [b'',b'not-an-apk\n',b'\t\n',b'x\t/nonexistent\n',b'1\t/path\r\n\r\n',b'\x00xx\n',b'x'*1030+b'\ncom.app\t/no.apk']:
    compare('labels',stdin=line)
for n in (0,1,2,23,126,200,248,253,254,255,256,257,511,8192):
    compare('score',stdin=b'A'*n+b'\nres/mipmap-xxxhdpi/ic_launcher.png\n')
corpus=[]
for kind,stem,ext in itertools.product(['mipmap','drawable','assets'],['ic_launcher','ic_logo','icon','test','foreground','silent_round','a.ic_emoji','library_x'],['png','gif','webp','jpg','jpeg','xml','raw']):
    for folder in ['','-hdpi','-xhdpi','-xxxhdpi-v26','-anydpi','-nodpi','-xxhdpi','-xxhdpiz']:
        corpus.append(f'101\tres/{kind}{folder}/{stem}.{ext}\r\n'.encode())
compare('score',stdin=b''.join(corpus))
with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp)
    for j in range(6):
        apk=root/f'{j}-样本.apk'
        if j<2:apk.write_bytes(b'' if j==0 else b'PK\x03\x04bad archive')
        else:
            with zipfile.ZipFile(apk,'w',compression=(zipfile.ZIP_STORED if j%2==0 else zipfile.ZIP_DEFLATED)) as z:
                z.writestr('AndroidManifest.xml',b'not a manifest')
                if j>=4:z.writestr('res/mipmap-xxhdpi/ic_launcher.png',b'\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x90\0\0\0\x90'+bytes(2048))
        for cmd in ('icon','iconpath','label'):compare(cmd,apk)
        compare('icon',apk,'res/mipmap-xxhdpi/ic_launcher.png')
        compare('labels',stdin=f'com.demo\t{apk}\n'.encode())
print('PASS',count,'R3/R4 command processes;',len(corpus),'resource names; exact stdout + stderr + exit')

# Do not normalize the real elapsed time or accept placeholders. The native
# replay only masks the three volatile counters after this numerical check.
import re, time, difflib
for program in (ref,new):
    with tempfile.TemporaryDirectory() as cwd:
        a=time.monotonic()
        value=subprocess.check_output([program,'monotonic'],timeout=3,cwd=cwd)
        assert int(a)<=int(value)<=int(time.monotonic()),value
        a=time.monotonic()
        raw=subprocess.check_output([program,'cap-probe','poll','1'],timeout=6,cwd=cwd)
        seconds=time.monotonic()-a
        match=re.fullmatch(rb'requested=poll backend=poll errno=0 ms=(\d+) seen=0 lost=0 mask=0 event_wakes=0 checks=\d+ poll_changes=\d+ task_us=(\d+) vcsw=(\d+)\n',raw)
        assert match and 0.95<=seconds<=5 and 999<=int(match[1])<=int(seconds*1000)+3,raw
        print('PASS',program.name,raw.decode().strip())
# Compare read-only commands in fresh directories, preserving exact status and output.
for cmd in ('export','probe','gpu_boost_info','ktune_info','cores'):
    def observe(prog):
        with tempfile.TemporaryDirectory() as cwd:
            return subprocess.run([prog,cmd],cwd=cwd,timeout=4,capture_output=True)
    a=observe(ref);b=observe(new)
    print('protocol',cmd,'same' if (a.returncode,a.stdout,a.stderr)==(b.returncode,b.stdout,b.stderr) else 'different')
    if a.stdout!=b.stdout:
        print('\n'.join(difflib.unified_diff(a.stdout.decode().splitlines(),b.stdout.decode().splitlines(),n=0))[:2400])
    assert (a.returncode,a.stdout,a.stderr)==(b.returncode,b.stdout,b.stderr),cmd
