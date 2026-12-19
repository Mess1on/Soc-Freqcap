# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Make a compact edition of the signed 26016 release, without rebuilding the APK or ELF.
Legacy: python3 rust/ci/compact.py FULL.zip COMPACT.zip
R2: python3 rust/ci/bundle.py --compact payload.bin signed.apk SDK_BUILD_TOOLS COMPACT.zip
The input, original resources, flags and package identities are verified before export.
"""
from pathlib import Path
import hashlib,io,re,stat,sys,zipfile

BASE='a3f64e5cf3f8101cc7a2b63718ab8f3eb1a614873aaaae4e1e0c19f25d5458a7'
PIN={'socfreqd':'654d3b3082c0e1ac19c7882d62acd1baabff4612d7e33ecaf09911e9c01fd5f7',
     'ktufps':'619d12431f7ee70c413505bdf64bbcf4149d468526cd5f51af0e3bf5244395b8',
     'soc_freqcap.apk':'87fd9bb8953cec63f476b0890fb983303a660053a75c680470db9007cfa3338f',
     'module.prop':'d134012352b98ce0e5252c4d20f042f70dcf525a67e40ece13c951abb381985b'}
SEEDS=['socfreq.conf','app_modes.conf','app_categories.conf','games.txt','vendors.txt','scripts/builtin_modes.txt']
CATALOG='scripts/defaults.ini'
TAG=b'#@sf '

def sha(b):return hashlib.sha256(b).hexdigest()

def checked(test,why):
    if not test:raise ValueError(why)

def once(s,old,new):
    checked(s.count(old)==1,'anchor '+repr(old[:88]));return s.replace(old,new,1)

def span(s,start,end,new):
    i=s.index(start);j=s.index(end,i+len(start));return s[:i]+new+s[j:]

def manifest(items):
    return ''.join(sha(v)+'  '+p+'\n' for p,v in sorted(items.items())
        if not p.startswith('META-INF/') and p not in ('module.prop','customize.sh','payload.sha256')).encode()

def selector(s):
    # Preserve soc_key, aliases, chip detection, match scores and the tie order verbatim.
    prefix=s[:s.index('# Prints the most specific match.')]
    match=s[s.index('    /^#match /'):s.index('    END { finish(); print best }')]
    return prefix+r'''# A section is data only. No interpolation, execution or extraction of path names.
sf_section() {
  LC_ALL=C awk -v key="$2" '
    /^#@sf / { emit=($2==key); if (emit) count++; next }
    emit { print; rows++ }
    END { if (count!=1 || !rows) exit 1 }
  ' "$1"
}

soc_preset_key() {
  local db="$1" soc="$2" cores="$3" brand model
  brand=$(soc_upper "$(getprop ro.product.brand 2>/dev/null)")
  model=$(soc_upper "$(getprop ro.product.model 2>/dev/null)")
  LC_ALL=C awk -v soc="$soc" -v cores="$cores" -v brand="$brand" -v model="$model" '
    function finish() { if (file!="" && !bad && n > score) { score=n; best=file } }
    /^#@sf / {
      finish(); n=bad=0; file=""
      if ($2 ~ /^adapt\/[a-zA-Z0-9_]+[.]conf$/) file=substr($2,7)
      next
    }
    file=="" {next}
'''+match+r'''    END {finish();print (best=="" ? "_generic.conf" : best)}
  ' "$db"
}
'''


def installer(s):
    # Keep generic migration, defaults/backup paths and SoC provenance intact.
    s=once(s,'set_perm "$MODPATH/post-fs-data.sh" 0 0 0755\n','')
    s=once(s,'set_perm "$MODPATH/scripts/hotinstall.sh" 0 0 0755\n','')
    s=span(s,'# 配置文件用户可写','# 后端 api.sh','')
    s=span(s,'# 名单统一成 LF','# 可变状态搬到模块目录之外',r'''# Inflate only the installation inputs and the selected profile in a private directory.
_SF_DB="$MODPATH/scripts/defaults.ini"
_SF_TMP=$(mktemp -d "$MODPATH/.seed.XXXXXX") || abort '无法创建预设临时目录'
for _sf_file in socfreq.conf app_modes.conf app_categories.conf games.txt vendors.txt scripts/builtin_modes.txt; do
  sf_section "$_SF_DB" "$_sf_file" > "$_SF_TMP/${_sf_file##*/}" || abort '内置默认数据缺失'
done

''')
    s=span(s,'_adapt_match() {','# 全新安装时把命中文件',r'''_adapt_match() {
  ADAPT_SOC=$(soc_detect)
  local key
  key=$(soc_preset_key "$_SF_DB" "$ADAPT_SOC" "${SF_TEST_CORES:-$(_cpu_count)}") || abort '芯片适配表不可读'
  case "$key" in ''|*[!A-Za-z0-9_.]*|*..*) abort '芯片适配表名称无效';; esac
  ADAPT_FILE="$_SF_TMP/$key"
  sf_section "$_SF_DB" "adapt/$key" > "$ADAPT_FILE" || abort '芯片预设不完整'
}

''')
    s=once(s,'  [ -d "$MODPATH/adapt" ] || return 0\n','')
    for name,count in [('$_f',4),('socfreq.conf',3),('games.txt',1)]:
        old='"$MODPATH/'+name+'"';checked(s.count(old)==count,name)
        s=s.replace(old,'"$_SF_TMP/'+name+'"')
    s=once(s,'B_NEW="$MODPATH/scripts/builtin_modes.txt"','B_NEW="$_SF_TMP/builtin_modes.txt"')
    s=once(s,'# 安装期自检：',r'''case "$_SF_TMP" in "$MODPATH"/.seed.??????) rm -rf "$_SF_TMP" || abort '无法清理安装临时数据';; *) abort '无效的安装路径';; esac
unset _SF_TMP _SF_DB _sf_file

# 安装期自检：''')
    return s


def api(s):
    # No shared selected_preset.conf: concurrent API calls must not truncate or
    # replace one another's selection. The installer still writes DATA/adapt.conf.
    s=span(s,'_preset_match() {','# 某档（sav/bal）',r'''_preset_match() {
  local db="$ROOT/scripts/defaults.ini"
  [ -r "$db" ] || return 1
  [ -r "$ROOT/scripts/soc_preset.sh" ] || return 2
  . "$ROOT/scripts/soc_preset.sh"
  PRESET_SOC=$(soc_detect)
  PRESET_FILE=$(soc_preset_key "$db" "$PRESET_SOC" "${SF_TEST_CORES:-$(_cpu_count)}") || return 1
  PRESET_BODY=$(sf_section "$db" "adapt/$PRESET_FILE") || return 1
  [ -n "$PRESET_BODY" ]
}

_preset_val() {
  printf '%s\n' "$PRESET_BODY" | sed -n "s/^$1=//p" | head -n 1 | tr -d ' \r\t'
}

''')
    s=once(s,'''_title=$(sed -n 's/^# *//p' "$PRESET_FILE" | head -n 1)''',r'''_title=$(printf '%s\n' "$PRESET_BODY" | sed -n 's/^# *//p' | head -n 1)''')
    s=once(s,'CAT_DEFAULT="$ROOT/app_categories.conf"','CAT_DEFAULT="$DATA/defaults/app_categories.conf"')
    s=span(s,'# 首次（或迁移漏了）','# run/ 由守护写',r'''# Recover missing installation seeds without changing user overrides or doing
# any work in a normal status poll. Kin, AI and FAS remain non-migrating paths.
_sf_seed() {
  local key="$1" dst="$2" tmp
  [ ! -e "$dst" ] || return 0
  [ ! -L "$dst" ] || return 1
  tmp=$(mktemp "$dst.seed.XXXXXX") || return 1
  if sf_section "$ROOT/scripts/defaults.ini" "$key" > "$tmp" && [ -s "$tmp" ] &&
      chmod 0644 "$tmp" && ln "$tmp" "$dst" 2>/dev/null; then
    rm -f "$tmp"; return 0
  fi
  rm -f "$tmp"; [ -s "$dst" ] && [ ! -L "$dst" ]
}
case "${1:-}" in
  fas_*|kin_*|ai_*) ;;
  *)
    if [ ! -f "$CONF" ] || [ "${1:-}" = reset_all ]; then
      [ ! -L "$DATA" ] && [ ! -L "$DATA/defaults" ] || exit 5
      mkdir -p "$DATA/defaults" && chmod 0700 "$DATA" || exit 5
      . "$ROOT/scripts/soc_preset.sh"
      for _f in socfreq.conf app_modes.conf app_categories.conf; do
        _sf_seed "$_f" "$DATA/defaults/$_f" || exit 5
      done
      if [ ! -f "$CONF" ]; then
        for _f in games.txt vendors.txt app_modes.conf app_categories.conf socfreq.conf; do
          _sf_seed "$_f" "$DATA/$_f" || exit 5
        done
      fi
    fi ;;
esac
''')
    s=once(s,'  [ -f "$_def_conf" ] || _def_conf="$ROOT/socfreq.conf"\n','')
    s=once(s,'  [ -f "$_def_modes" ] || _def_modes="$ROOT/app_modes.conf"\n','')
    s=once(s,'  [ -f "$_def_cat" ] || _def_cat="$ROOT/app_categories.conf"\n','')
    s=once(s,'  [ -f "$_cat" ] || _cat="$ROOT/app_categories.conf"\n','')
    return s


def compact(original, pins=PIN):
    data=dict(original)
    checked(len(data)==65 and manifest(data)==data['payload.sha256'],'base manifest')
    checked(set(pins)==set(PIN),'identity set')
    for p,d in pins.items():checked(sha(data[p])==d,p)
    names=sorted(n for n in data if n.startswith('adapt/') and n.endswith('.conf'))
    checked(len(names)==30 and all(re.fullmatch('adapt/[a-zA-Z_0-9]+[.]conf',n) for n in names),'profiles')
    segments=[]
    for name in names+SEEDS:
        value=data.pop(name)
        checked(value.endswith(b'\n') and b'\r' not in value and TAG not in value,'section '+name)
        segments.append(TAG+name.encode()+b'\n'+value)
    data[CATALOG]=b''.join(segments)
    checked(data.pop('post-fs-data.sh').rstrip().endswith(b'exit 0'),'early boot stub')
    checked(data.pop('scripts/hotinstall.sh').rstrip().endswith(b'exit 0'),'unused hotinstall stub')
    for name,fn in [('scripts/soc_preset.sh',selector),('customize.sh',installer),('api.sh',api)]:
        data[name]=fn(data[name].decode()).encode()
    for name in ['LICENSE','NOTICE.md']:
        data['licenses/'+name]=data.pop(name)
    profile=data.pop('scripts/kin_profiles.sh')
    p='scripts/kin_strategy.sh'
    data[p]=once(data[p],b'. "$ROOT/scripts/kin_profiles.sh" || die KIN_UNAVAILABLE 4',profile.rstrip())
    data['payload.sha256']=manifest(data)
    checked(len(data)==27 and len(data['payload.sha256'].splitlines())==22,'layout')
    for p in PIN:checked(data[p]==original[p],p)
    return data


def archive(items):
    buf=io.BytesIO()
    with zipfile.ZipFile(buf,'w') as z:
        for n,b in sorted(items.items()):
            i=zipfile.ZipInfo(n,(2026,12,19,0,0,0));i.create_system=3
            exe=n.endswith(('.sh','/update-binary')) or n in ('socfreqd','ktufps')
            i.external_attr=(stat.S_IFREG|(0o755 if exe else 0o644))<<16
            z.writestr(i,b,compress_type=zipfile.ZIP_DEFLATED,compresslevel=9)
    return buf.getvalue()


def build(raw):
    checked(sha(raw)==BASE,'not original 26016 ZIP')
    with zipfile.ZipFile(io.BytesIO(raw)) as z:
        checked(not z.testzip() and len(z.namelist())==65,'source archive')
        original={n:z.read(n) for n in z.namelist()}
    files=compact(original);out=archive(files)
    checked(out==archive(compact(original)),'nonreproducible')
    with zipfile.ZipFile(io.BytesIO(out)) as z:
        checked(not z.testzip() and z.namelist()==sorted(files),'compact archive')
        for n,b in files.items():checked(z.read(n)==b,n)
    return out

if __name__=='__main__':
    raw=Path(sys.argv[1]).read_bytes();blob=build(raw)
    with Path(sys.argv[2]).open('xb') as f:f.write(blob)
    print('Compact 65 -> 27',len(blob),sha(blob))
