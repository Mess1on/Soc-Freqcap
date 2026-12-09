/* 频率帽的启动期账本：只恢复仍等于模块最后一次请求值的节点。
 * 与旧的 nodes.saved 不同，本账本也记录写入值和写前值。 */
#define CAPS_JOURNAL TMP_RUN "/caps.saved"
#define CAP_TRACK_MAX (MAX_POLICY + 4)
struct cap_record { char path[320]; long before, previous, wanted; int cpu; };
static struct cap_record g_cap_records[CAP_TRACK_MAX];
static int g_cap_records_n, g_cap_records_bad;

static int cap_record_parse(const char *line, struct cap_record *r) {
  int end = 0;
  return sscanf(line, "%319s %ld %ld %ld %d%n", r->path, &r->before, &r->previous,
                &r->wanted, &r->cpu, &end) == 5 && line[end] == '\n' && !line[end + 1] &&
         r->before >= 0 && r->previous >= 0 && r->wanted >= 0 && (r->cpu == 0 || r->cpu == 1) &&
         (!r->cpu || (r->before && r->previous && r->wanted));
}

static int cap_records_save(const struct cap_record *rows, int n) {
  if (!n) return unlink(CAPS_JOURNAL) && errno != ENOENT ? -1 : 0;
  FILE *f = fopen(CAPS_JOURNAL ".tmp", "w");
  if (!f) return -1;
  int failed = 0;
  for (int i = 0; i < n; i++)
    if (fprintf(f, "%s %ld %ld %ld %d\n", rows[i].path, rows[i].before,
                rows[i].previous, rows[i].wanted, rows[i].cpu) < 0) failed = 1;
  if (fclose(f)) failed = 1;
  if (failed || rename(CAPS_JOURNAL ".tmp", CAPS_JOURNAL)) {
    unlink(CAPS_JOURNAL ".tmp");
    return -1;
  }
  return 0;
}

static int cap_record_set(const char *path, const struct cap_record *r) {
  if (g_cap_records_bad) return -1;
  struct cap_record rows[CAP_TRACK_MAX];
  int n = g_cap_records_n, idx = 0;
  memcpy(rows, g_cap_records, n * sizeof *rows);
  while (idx < n && strcmp(rows[idx].path, path)) idx++;
  if (r) {
    if (idx == n && n == CAP_TRACK_MAX) return -1;
    rows[idx] = *r;
    if (idx == n) n++;
  } else {
    if (idx == n) return 0;
    rows[idx] = rows[--n];
  }
  if (cap_records_save(rows, n)) return -1;
  memcpy(g_cap_records, rows, n * sizeof *rows);
  g_cap_records_n = n;
  return 0;
}

static int cpu_floor_allows(const char *path, long want) {
  const char *last = strrchr(path, '/');
  char p[320];
  if (!last || (size_t)(last - path) >= sizeof p - sizeof "/scaling_min_freq") return 0;
  snprintf(p, sizeof p, "%.*s/scaling_min_freq", (int)(last - path), path);
  long min = read_num(p);
  if (min > 0 && min < want) return 1;
  static long last_log = -300;
  long now = mono_sec();
  if (now - last_log >= 300) {
    last_log = now;
    log("CPU_FLOOR：下限 %ld 不允许目标 %ld，保留平台值 (%s)", min, want, path);
  }
  return 0;
}

static int cap_apply_tracked(const char *path, long before, long current, long want, int cpu) {
  if (strlen(path) >= sizeof g_cap_records[0].path || strpbrk(path, " \r\n\t")) return -1;
  if (read_num(path) != current || (cpu && !cpu_floor_allows(path, want))) return -1;
  struct cap_record next = {.before = before, .previous = current, .wanted = want, .cpu = cpu};
  snprintf(next.path, sizeof next.path, "%s", path);
  if (cap_record_set(path, &next)) { log("WARN 封顶账本写入失败：%s", path); return -1; }
  int attempted = read_num(path) == current && (!cpu || cpu_floor_allows(path, want));
  int rc = attempted ? write_num(path, want) : -1;
  long got = read_num(path);
  if (attempted && !rc && got == want) return 0;
  if (got >= 0) {
    /* 没写成功且仍保持上一轮模块值：还原旧记录，不吞掉外部新值。 */
    next.wanted = current;
    if (cap_record_set(path, got == current && before != current ? &next : NULL))
      log("WARN 封顶账本清理失败：%s", path);
  }
  static long last_fail = -60;
  long now = mono_sec();
  if (now - last_fail >= 60) { last_fail = now; log("WARN 封顶写入未确认：%s（目标 %ld，读回 %ld）", path, want, got); }
  return -1;
}

static int cap_restore_one(const struct cap_record *r) {
  long cur = read_num(r->path);
  if (cur < 0) return -1;
  if (cur == r->before || (cur != r->wanted && cur != r->previous)) return 0;
  if ((r->cpu && !cpu_floor_allows(r->path, r->before)) || read_num(r->path) != cur ||
      write_num(r->path, r->before)) return -1;
  return read_num(r->path) == r->before ? 0 : -1;
}

static void cap_restore_saved(void) {
  FILE *f = fopen(CAPS_JOURNAL, "r");
  if (!f) return;
  char line[448];
  struct cap_record rows[CAP_TRACK_MAX];
  int n = 0;
  while (fgets(line, sizeof line, f)) {
    if (n == CAP_TRACK_MAX || !cap_record_parse(line, &rows[n])) { g_cap_records_bad = 1; break; }
    n++;
  }
  if (ferror(f)) g_cap_records_bad = 1;
  fclose(f);
  if (g_cap_records_bad) { log("WARN 封顶账本格式不完整，保留且不写频率帽"); return; }
  int keep = 0;
  for (int i = 0; i < n; i++) if (cap_restore_one(&rows[i])) rows[keep++] = rows[i];
  if (cap_records_save(rows, keep)) { g_cap_records_bad = 1; log("WARN 无法更新封顶账本"); return; }
  memcpy(g_cap_records, rows, keep * sizeof *rows);
  g_cap_records_n = keep;
  if (keep) log("WARN 有 %d 个频率帽暂未恢复，保留账本", keep);
}

static int cap_restore_pending(const char *path) {
  for (int i = 0; i < g_cap_records_n; i++) {
    struct cap_record r = g_cap_records[i];
    if (strcmp(path, r.path)) continue;
    if (cap_restore_one(&r) || cap_record_set(path, NULL)) return 1;
    break;
  }
  return 0;
}
