#ifndef SF_THREAD_PLAN_H
#define SF_THREAD_PLAN_H

/* Shared proc-stat adapter. Both the C fixture and the R3 release use the same
 * independent placement kernel; the parser below remains shared with FAS. */
#include "re_thread_policy.h"

struct ta_stat {
  char name[32];
  unsigned long long start, ticks;
  long nice;
  unsigned policy;
};

/* /proc/<pid>/task/<tid>/stat：comm 内可以有空格或右括号，不能从行首按空格数列。 */
static int ta_parse_stat(const char *line, int tid, struct ta_stat *out) {
  const char *a = strchr(line, '('), *b = strrchr(line, ')');
  if (!a || !b || b <= a + 1 || (size_t)(b - a - 1) >= sizeof out->name ||
      strtol(line, NULL, 10) != tid || b[1] != ' ' || !b[2] || b[3] != ' ') return 0;
  memcpy(out->name, a + 1, b - a - 1);
  out->name[b - a - 1] = 0;
  const char *s = b + 4;
  unsigned long long user = 0, sys = 0;
  for (int col = 4; col <= 41; col++) {
    if (col == 14 || col == 15 || col == 19 || col == 22 || col == 41) {
      char *end;
      errno = 0;
      if (col == 19) out->nice = strtol(s, &end, 10);
      else {
        if (!isdigit((unsigned char)*s)) return 0;
        unsigned long long v = strtoull(s, &end, 10);
        if (col == 14) user = v;
        if (col == 15) sys = v;
        if (col == 22) out->start = v;
        if (col == 41) {
          if (v > 0xffffffffU) return 0;
          out->policy = (unsigned)v;
        }
      }
      if (errno || s == end || (*end != ' ' && *end)) return 0;
    }
    if (col == 41) break;
    s = strchr(s, ' ');
    if (!s || !*++s) return 0;
  }
  out->ticks = user + sys;
  return out->start && out->ticks >= user;
}

#endif
