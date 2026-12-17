/* 独立重放合成数据，不访问 Android 设备节点或运行守护。 */
#define _POSIX_C_SOURCE 200809L
#include <stdio.h>
#include "fas_plan.h"

static unsigned passed, failed;
static void sf_check(int ok, const char *name, const char *detail) {
  if (ok) { passed++; return; }
  failed++;
  fprintf(stderr, "FAIL %s %s\n", name, detail ? detail : "");
}

#define FAS_REPLAY_ONLY
#include "test_fas.h"

int main(void) {
  sf_fas_tuning_checks();
  sf_fas_plan_checks();
  sf_fas_window_checks();
  printf("FAS: %u passed, %u failed\n", passed, failed);
  return failed != 0;
}
