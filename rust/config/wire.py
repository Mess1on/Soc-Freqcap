# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Wire the pure config parser into a disposable socfreqd build copy.

`root` is the pathlib.Path of the already prepared copy of ``src``.  Nothing in
this module edits the checkout or generated Rust files.  The Rust crate includes
this module with ``#[path="../config/mod.rs"] mod config;`` and exposes only the
prefixed ``rs_cfg_*`` ABI below.
"""

from pathlib import Path

RUST_INCLUDE = '#[path="../config/mod.rs"] mod config;'

_EXTERN = r'''
extern int rs_cfg_lookup(const char *, const char *, char *);
extern int rs_cfg_smart_decimal(const char *, int, int);
extern int rs_cfg_tune_option(const char *, int, int, int);
extern int rs_cfg_ai_fixed_parse(const char *, int, int);
extern int rs_cfg_profile_known(const char *);
extern int rs_cfg_profile_decimal(const char *, int);
struct fas_tuning;
extern int rs_cfg_fas_read_config(const char *, struct fas_tuning *);
'''


def _once(text: str, marker: str, replacement: str) -> str:
    if text.count(marker) != 1:
        raise ValueError(f"config wire marker is missing or ambiguous: {marker!r}")
    return text.replace(marker, replacement, 1)


def _slice(text: str, start: str, stop: str, replacement: str) -> str:
    if text.count(start) != 1 or text.count(stop) != 1:
        raise ValueError(f"config wire anchors are missing or ambiguous: {start!r} {stop!r}")
    begin = text.index(start)
    end = text.index(stop, begin + len(start))
    if end <= begin:
        raise ValueError("config wire anchors are reversed")
    return text[:begin] + replacement + text[end:]


def wire(root: Path) -> None:
    """Replace only the checked pure-parser definitions in ``root``."""
    root = Path(root)
    source = root / "socfreqd.c"
    profile = root / "kin_profile.h"
    text = source.read_text(encoding="utf-8")

    lookup = '''static int cfg_lookup(const char *text, const char *key, char *out) {
  return rs_cfg_lookup(text, key, out);
}
'''
    text = _slice(
        text,
        'static int cfg_lookup(const char *text, const char *key, char *out) {',
        'static int cfg_get(const char *key, char *out) {',
        _EXTERN + lookup,
    )

    text = _slice(
        text,
        'static int smart_decimal(const char *s, int lo, int fallback) {',
        '/* The shared manual cap is the guard, not the destination.',
        '''static int smart_decimal(const char *s, int lo, int fallback) {
  return rs_cfg_smart_decimal(s, lo, fallback);
}
''',
    )

    text = _slice(
        text,
        'static int ai_fixed_value(const char *key, int saved, int low) {',
        '/* 只接受规范的十进制整数，配置文件被手工写坏时按项使用推荐值。 */',
        '''static int ai_fixed_value(const char *key, int saved, int low) {
  char text[512];
  if (cfg_get(key, text)) return 0;
  return rs_cfg_ai_fixed_parse(text, saved, low);
}
''',
    )

    text = _slice(
        text,
        'static int tune_option(const char *p,int lo,int hi,int fallback) {',
        '/* 一次快照同时核对开关、策略与高级项。旧版固定 FPS 偏移和可调冷却不作新参数。 */',
        '''static int tune_option(const char *p,int lo,int hi,int fallback) {
  return rs_cfg_tune_option(p, lo, hi, fallback);
}
''',
    )

    text = _slice(
        text,
        'static int fas_read_config(struct fas_tuning *tune) {',
        'static void load_cfg(void) {',
        '''static int fas_read_config(struct fas_tuning *tune) {
  char *text = cfg_snapshot();
  *tune = fas_defaults;
  if (!text) return 0;
  int rc = rs_cfg_fas_read_config(text, tune);
  free(text);
  return rc;
}
''',
    )
    source.write_text(text, encoding="utf-8")

    ptext = profile.read_text(encoding="utf-8")
    ptext = _slice(
        ptext,
        'static int profile_known(const char *s) {',
        'static int profile_decimal(const char *s, int gpu) {',
        '''extern int rs_cfg_profile_known(const char *);
extern int rs_cfg_profile_decimal(const char *, int);
static int profile_known(const char *s) {
  return rs_cfg_profile_known(s);
}
''',
    )
    ptext = _slice(
        ptext,
        'static int profile_decimal(const char *s, int gpu) {',
        'static void profile_load(void) {',
        '''static int profile_decimal(const char *s, int gpu) {
  return rs_cfg_profile_decimal(s, gpu);
}
''',
    )
    profile.write_text(ptext, encoding="utf-8")


if __name__ == "__main__":
    raise SystemExit("import wire(root) from the build orchestrator")
