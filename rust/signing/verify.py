# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Validate signed preview. No signing material is read by this tool."""
import subprocess, re, json, base64, hashlib, sys, os
from pathlib import Path
HERE=Path(__file__).resolve().parent

def channel():
    c=json.loads((HERE/'channel.json').read_text(encoding='utf8'))
    pem=(HERE/c['certificate']).read_text(encoding='ascii').strip()
    assert pem.startswith('-----BEGIN CERTIFICATE-----') and pem.endswith('-----END CERTIFICATE-----')
    b=base64.b64decode(''.join(pem.splitlines()[1:-1]),validate=True)
    assert hashlib.sha256(b).hexdigest()==c['cert_sha256']
    return c

def verify(apk,sdk,code,version):
    config=channel()
    ext='.exe' if os.name=='nt' else ''
    def run(args):return subprocess.check_output([str(x) for x in args],encoding='utf8',errors='replace',stderr=subprocess.STDOUT)
    badge=run([sdk/('aapt2'+ext),'dump','badging',apk]).splitlines()[0]
    assert ("name='%s' versionCode='%s' versionName='%s'"%(config['applicationId'],code,version)) in badge, badge
    run([sdk/('zipalign'+ext),'-c','4',apk])
    sign=run(['java','-jar',sdk/'lib/apksigner.jar','verify','--verbose','--print-certs',apk])
    certs=re.findall(r'Signer #\d+ certificate SHA-256 digest: ([0-9a-fA-F]{64})',sign)
    assert [v.lower() for v in certs]==[config['cert_sha256']]
    assert 'Verified using v2 scheme (APK Signature Scheme v2): true' in sign
    print(badge);print('cert_sha256='+certs[0]);print('aligned=4; apksigner verified; v2=true')
    print('apk_sha256='+hashlib.sha256(apk.read_bytes()).hexdigest())
if __name__=='__main__':
    if len(sys.argv)==1:print(channel()['cert_sha256'])
    else:verify(Path(sys.argv[1]),Path(sys.argv[2]),sys.argv[3],sys.argv[4])
