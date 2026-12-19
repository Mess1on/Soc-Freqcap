/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
 * Deterministic pure-parser differential suite.  The included C daemon is the
 * untouched oracle; no config file, device node, clock, or runtime state is
 * consulted by these cases. */
#define _GNU_SOURCE
#include <errno.h>
#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define main original_main
#include "socfreqd.c"
#undef main

extern int rs_cfg_lookup(const char *, const char *, char *);
extern int rs_cfg_smart_decimal(const char *, int, int);
extern int rs_cfg_tune_option(const char *, int, int, int);
extern int rs_cfg_ai_fixed_parse(const char *, int, int);
extern int rs_cfg_profile_known(const char *);
extern int rs_cfg_profile_decimal(const char *, int);
extern int rs_cfg_fas_read_config(const char *, struct fas_tuning *);

static unsigned checks;
static unsigned failures;

#define CHECK(expr) do { \
  ++checks; \
  if (!(expr)) { \
    if (++failures <= 16) fprintf(stderr, "config mismatch line=%d: %s\n", __LINE__, #expr); \
  } \
} while (0)

static void lookup_case(const char *text, const char *key) {
  char a[512], b[512];
  memset(a, 0xa5, sizeof a);
  memset(b, 0xa5, sizeof b);
  int x = cfg_lookup(text, key, a);
  int y = rs_cfg_lookup(text, key, b);
  CHECK(x == y);
  CHECK(!memcmp(a, b, sizeof a));

  x = cfg_lookup(text, key, NULL);
  y = rs_cfg_lookup(text, key, NULL);
  CHECK(x == y);
}

static void lookup_cases(void) {
  static const char *const texts[] = {
    "",
    "X=1\n",
    "X=1\nX=2\n",
    " X=\nX=7\n",
    "\tX=7\r\nX=8\n",
    "X =7\nX=8\n",
    "XY=9\nX=4\n",
    "prefix X=1\nX=2\n",
    "FAS_ENABLED=1\nFAS_ENABLED=0\n",
    "STRATEGY=cap\nSTRATEGY=smart\n",
    " KIN_PROFILE_active=fast\nKIN_PROFILE_active=balance\n",
    "FAS_OBSERVE =1\n",
    "FAS_OBSERVE\t=1\n",
    "FAS_OBSERVE=2\n",
    "FAS_OBSERVE=1\nFAS_OBSERVE=0\n",
    "THREAD_ALLOC=1\nTHREAD_ALLOC_GAME=0\n",
    "X=\nX=second\n",
    "# X=comment\nX=value#tail\n",
    "X=one\rX=two\n",
    "\n\n X=last",
  };
  static const char *const keys[] = {
    "X", "FAS_ENABLED", "STRATEGY", "KIN_PROFILE_active", "FAS_OBSERVE",
    "THREAD_ALLOC", "THREAD_ALLOC_GAME", "MISSING", "# X", "XY",
  };
  for (size_t i = 0; i < sizeof texts / sizeof *texts; ++i)
    for (size_t j = 0; j < sizeof keys / sizeof *keys; ++j)
      lookup_case(texts[i], keys[j]);

  char long_value[520];
  memset(long_value, 'q', sizeof long_value - 1);
  long_value[0] = 'X'; long_value[1] = '='; long_value[sizeof long_value - 1] = 0;
  lookup_case(long_value, "X");

  /* CStr/strlen semantics deliberately stop at the first NUL. */
  char nul_text[] = {'X', '=', '1', 0, 'X', '=', '2', 0};
  lookup_case(nul_text, "X");
}

static void decimal_cases(void) {
  static const char *const values[] = {
    "", "0", "1", "1000", "1001", "-1", "-10", "-1001", "+1",
    " 0", "\t42 ", "42#comment", "42 #comment", "42x", "-1x", "--1",
    "01", "000", "999999999999999999999999", "-999999999999999999999999",
    "1.0", "  7\v#ok", "7\f#ok", "7\r#ok", "7\n#ok", "\xff",
  };
  static const int lows[] = {-1000, -1, 0, 1, 999};
  static const int fallbacks[] = {-77, 0, 80, 1001};
  for (size_t i = 0; i < sizeof values / sizeof *values; ++i)
    for (size_t j = 0; j < sizeof lows / sizeof *lows; ++j)
      for (size_t k = 0; k < sizeof fallbacks / sizeof *fallbacks; ++k) {
        int x = smart_decimal(values[i], lows[j], fallbacks[k]);
        int y = rs_cfg_smart_decimal(values[i], lows[j], fallbacks[k]);
        CHECK(x == y);
      }

  static const char *const options[] = {
    "", "0", "00", "01", "1", "9", "10", "99", "100", "101",
    "-0", "-1", "-9", "-10", "+1", " 1", "1 ", "001", "999", "12x",
    "--1", "-01", "-99", "1234", "\xff",
  };
  for (size_t i = 0; i < sizeof options / sizeof *options; ++i)
    for (int lo = -12; lo <= 2; ++lo)
      for (int hi = lo; hi <= 120; hi += hi < 10 ? 1 : 17) {
        int x = tune_option(options[i], lo, hi, 37);
        int y = rs_cfg_tune_option(options[i], lo, hi, 37);
        CHECK(x == y);
      }
}

static void ai_cases(void) {
  static const char *const values[] = {
    "1:35", "1:35x", " 1:35", "1:35 ", "01:35", "0:35", "101:35",
    "2:35", "2:0", "2:34", "2:100", "2:101", "2:-1", "2:+4",
    "2:35:1", "2", ":35", "2:", "999999999999:35", "-2:35",
  };
  for (size_t i = 0; i < sizeof values / sizeof *values; ++i)
    for (int saved = 0; saved <= 102; ++saved)
      for (int low = 0; low <= 40; low += 5) {
        /* ai_fixed_value's cfg_get is I/O-bound; this is its exact sscanf
         * predicate isolated against the Rust ABI parser. */
        int c = 0, base = 0, value = 0; char trailing = 0;
        if (sscanf(values[i], "%d:%d%c", &base, &value, &trailing) == 2 &&
            base == saved && base >= 1 && base <= 100 && value >= low && value <= 100)
          c = value;
        int r = rs_cfg_ai_fixed_parse(values[i], saved, low);
        CHECK(c == r);
      }
}

static void profile_cases(void) {
  static const char *const ids[] = {
    "balance", "performance", "powersave", "fast", "video", "social",
    "reading", "music", "", "Balance", " performance", "fast ", "fast\n",
    "gaming", "musicx", "\xff",
  };
  for (size_t i = 0; i < sizeof ids / sizeof *ids; ++i)
    CHECK(profile_known(ids[i]) == rs_cfg_profile_known(ids[i]));

  static const char *const values[] = {
    "", "0", "00", "1", "99999", "100000", "4000", "4001", "8000000",
    "8000001", "9999999", "000100", "1234567", "12x", "+100000", " 100000",
  };
  for (size_t i = 0; i < sizeof values / sizeof *values; ++i)
    for (int gpu = 0; gpu <= 1; ++gpu) {
      int x = profile_decimal(values[i], gpu);
      int y = rs_cfg_profile_decimal(values[i], gpu);
      CHECK(x == y);
    }
}

int main(void) {
  lookup_cases();
  decimal_cases();
  ai_cases();
  profile_cases();
  printf("config: checks=%u failures=%u %s\n", checks, failures,
         failures ? "FAIL" : "OK");
  return failures != 0;
}
