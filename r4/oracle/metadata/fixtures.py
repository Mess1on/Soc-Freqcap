# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Bounded Android metadata inputs only. No expected outputs or phone data."""
import hashlib, json, os, struct, sys, zipfile
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/'resources'))
from generate import chunk, png, string_pool

assert os.environ.get('GITHUB_ACTIONS')=='true' and os.getuid()!=0
out = Path('out/r4').resolve()
root = out/'metadata-fixtures'
root.mkdir(mode=0o700)
assert not root.is_symlink() and root.relative_to(out)==Path('metadata-fixtures')

def attr(name, idx):
    return struct.pack('<IIIHBBI',0xffffffff,name,idx,8,0,3,idx)

def tag(name, attributes, children=b''):
    head=struct.pack('<II6H',0xffffffff,name,20,20,len(attributes),0,0,0)
    end=struct.pack('<II',0xffffffff,name)
    return chunk(0x102,16,head+b''.join(attributes))+children+chunk(0x103,16,end)

def axml(title, icon, utf8, alias):
    words=['label','icon','name','application','activity-alias','intent-filter','action','category',
           'android.intent.action.MAIN','android.intent.category.LAUNCHER',title,icon,'Alias 名称']
    table=string_pool(words,utf8)
    ids=chunk(0x180,8,struct.pack('<3I',0x1010001,0x1010002,0x1010003))
    attrs=([attr(0,10)] if title else [])+([attr(1,11)] if icon else [])
    intent=tag(5,[],tag(6,[attr(2,8)])+tag(7,[attr(2,9)]))
    nested=tag(4,[attr(0,12)],intent) if alias else b''
    return chunk(3,8,table+ids+tag(3,attrs,nested))

def put(z,name,content,method):
    i=zipfile.ZipInfo(name,(2020,1,1,0,0,0)); i.external_attr=0o100644<<16
    z.writestr(i,content,compress_type=method)

files=[]
for j,(label,icon) in enumerate([('Hello','res/logo.png'),('应用🌍','res/logo.xml'),
   ('Only name',''),('','res/logo.png'),('',''),('plain','res/missing.png'),
   ('A'*129,'res/logo.png'),('Beta','res/has space.png'),('Mixed\tName','res/logo.xml')]):
    for enc in (False,True):
        for alias in (False,True):
            path=root/f'case-{j}-{int(enc)}-{int(alias)}.apk'
            with zipfile.ZipFile(path,'x') as z:
                put(z,'AndroidManifest.xml',axml(label,icon,enc,alias),8 if enc else 0)
                put(z,'res/logo.png',png(96,96),0)
                put(z,'res/mipmap-xxhdpi/logo.webp',b'fixture',8)
            files.append(path)
for name,b in [('absent',None),('empty',b''),('invalid',b'PK\x03\x04')]:
    path=root/(name+'.apk')
    if b is not None: path.write_bytes(b)
    files.append(path)
sha=lambda b:hashlib.sha256(b).hexdigest()
(out/'metadata-files.json').write_text(json.dumps({p.name:sha(p.read_bytes()) if p.exists() else None for p in files},indent=2))
with (out/'metadata-inputs.jsonl').open('w') as u, (out/'inputs.jsonl').open('a') as cmds:
    for i,apk in enumerate(files):
        for verb,sizes in [('label',[1,127,128,129,240]),('iconpath',[1,2,8,19,200,320])]:
            for n in sizes:
                # Size zero is *not* valid for iconpath in the C ABI (out[0]=0).
                for init in (n,'a5'*n):
                    print(json.dumps({'fn':'appinfo_'+verb,'args':[str(apk),init]}),file=u)
            if i in (0,4,5,8,12,16,20,24,28,32,36,37,38):
                print(json.dumps({'name':f'meta-{verb}-{i:02d}','args':[verb,str(apk)]}),file=cmds)
print('Metadata: 36 valid synthetic APKs, 3 negative paths; 858 caller-owned buffers')
