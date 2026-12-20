#!/usr/bin/env bash
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
set -euo pipefail
export JAVA_HOME="$JAVA_HOME_21_X64"; export PATH="$JAVA_HOME/bin:$PATH"
if [[ ! -f "$ANDROID_HOME/platforms/android-37.0/android.jar" || ! -x "$ANDROID_HOME/build-tools/37.0.0/aapt2" ]]; then
  manager=$(find "$ANDROID_HOME/cmdline-tools" -name sdkmanager -type f | sort -V | tail -1)
  "$manager" --install 'platforms;android-37.0' 'build-tools;37.0.0'
fi
export GRADLE_OPTS='-Dorg.gradle.jvmargs=-Xmx4096m -Dorg.gradle.internal.http.connectionTimeout=60000 -Dorg.gradle.internal.http.socketTimeout=90000'
python3 rust/signing/verify.py
mkdir -p ui
cd app
[[ ! -f keystore.properties ]]
echo '498495120a03b9a6ab5d155f5de3c8f0d986a449153702fb80fc80e134484f17  gradle/wrapper/gradle-wrapper.jar' | sha256sum -c
cat > ../ui/unsigned.gradle <<'GRADLE'
allprojects { p ->
    p.plugins.withId('com.android.application') {
        p.androidComponents.finalizeDsl { dsl ->
            dsl.buildTypes.release.signingConfig = null
        }
    }
}
GRADLE
bash gradlew --no-daemon --max-workers=2 --console=plain -PsocPreview=true -I ../ui/unsigned.gradle :app:testDebugUnitTest :app:assembleRelease
cp app/build/outputs/apk/release/app-release-unsigned.apk ../ui/preview.apk
python3 - <<'PY'
import glob,xml.etree.ElementTree as ET,zipfile
from pathlib import Path
s=[ET.parse(p).getroot() for p in glob.glob('app/build/test-results/testDebugUnitTest/TEST-*.xml')]
total=sum(int(x.get('tests')) for x in s)
assert total>=150 and all(int(x.get(k,'0'))==0 for x in s for k in ['failures','skipped','errors'])
assert {x.get('name','').split('.')[-1] for x in s} >= {'GlassDockTest','KinStudioTest','ProfileTest','TabsTest','SnapshotTest'}
print('Verified both style and tuning suites:', total, flush=True)
with zipfile.ZipFile('../ui/preview.apk') as z:
 assert not z.testzip();assert not any(n.endswith(('.css','.js','.html','.RSA','.DSA','.EC')) for n in z.namelist())
 dex=[z.read(n) for n in z.namelist() if n.endswith('.dex')]
 assert dex
 allowed_so={'libandroidx.graphics.path.so'}
 assert {n.rsplit('/',1)[-1] for n in z.namelist() if n.endswith('.so')} <= allowed_so
 for data in dex:
  assert b'Landroid/webkit/WebView;' not in data
  assert not any(key in data.lower() for key in (b'ktufps', b'fps_probe', b'buffer_submit', b'framesubmithz', b'fpsasync', '帧提交采样'.encode()))
 assert all(v in b''.join(dex) for v in (b'kin_tune_axes',b'kin_fresh',b'kin_context',b'kin_apply'))
 assert b'/ai/kin-tune' in b''.join(dex)
 for name in z.namelist():
  if name.endswith('.so'):
   assert name in ('lib/arm64-v8a/libandroidx.graphics.path.so','lib/armeabi-v7a/libandroidx.graphics.path.so','lib/x86/libandroidx.graphics.path.so','lib/x86_64/libandroidx.graphics.path.so')
 for name in z.namelist():
  if name.endswith('.so'):
   assert name in ('lib/arm64-v8a/libandroidx.graphics.path.so','lib/armeabi-v7a/libandroidx.graphics.path.so','lib/x86/libandroidx.graphics.path.so','lib/x86_64/libandroidx.graphics.path.so')
Path('../ui/jvm.txt').write_text(f'PASS {total} tests / {len(s)} suites; no failures, skips or errors.\n')
PY
cd ..
sdk="$ANDROID_HOME/build-tools/37.0.0"
if [[ ! -x $sdk/aapt2 ]]; then sdk=$(find "$ANDROID_HOME/build-tools" -mindepth 1 -maxdepth 1 -type d|sort -V|tail -1);fi
"$sdk/aapt2" dump badging ui/preview.apk >ui/badging.txt
grep -F "name='com.mess1on.socfreqcap.prism' versionCode='26017' versionName='2.6.12'" ui/badging.txt
"$sdk/zipalign" -c 4 ui/preview.apk
sha256sum ui/preview.apk >ui/unsigned.sha256
cat ui/jvm.txt
