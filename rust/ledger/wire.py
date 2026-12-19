"""Wire the build copy of cap_journal.h to the Rust ledger ABI.

wire(root) receives the pathlib.Path for the BUILD copy of src.  The source
checkout remains the oracle; every anchor is pinned so a changed C reference
fails closed rather than silently producing a partial migration.
"""
from hashlib import sha256
from pathlib import Path

_HASH = "14f91ef1164de61b53c20f6a7e4ed1cfc308e2287888253aefec7c439d009557"


def _replace(text: str, start: str, stop: str, replacement: str) -> str:
    if text.count(start) != 1 or text.count(stop) != 1:
        raise ValueError(f"missing or ambiguous ledger anchors: {start!r}, {stop!r}")
    first = text.index(start)
    end = text.index(stop, first + len(start))
    return text[:first] + replacement + text[end:]


def _body(text: str, signature: str, next_signature: str, body: str) -> str:
    return _replace(text, signature, next_signature, body + "\n")


def wire(root: Path) -> None:
    path = root / "cap_journal.h"
    text = path.read_text(encoding="utf-8")
    if sha256(text.encode("utf-8")).hexdigest() != _HASH:
        raise ValueError(f"{path}: unexpected cap_journal.h reference")
    if "rs_ledger_record_parse" in text:
        raise ValueError(f"{path}: ledger already wired")
    bridge = Path(__file__).with_name("bridge.h").read_text(encoding="utf-8")

    marker = "};\nstatic struct cap_record g_cap_records[CAP_TRACK_MAX];"
    if text.count(marker) != 1:
        raise ValueError("cap_record declaration anchor changed")
    text = text.replace(marker, "};\n" + bridge + "\nstatic struct cap_record g_cap_records[CAP_TRACK_MAX];", 1)

    text = _body(
        text,
        "static int cap_record_parse(const char *line, struct cap_record *r) {",
        "static int cap_records_save(",
        """static int cap_record_parse(const char *line, struct cap_record *r) {
  return rs_ledger_record_parse(line, r);
}""",
    )
    text = _body(
        text,
        "static const struct cap_record *cap_record_find(const char *path) {",
        "static int cap_in_window(",
        """static const struct cap_record *cap_record_find(const char *path) {
  return rs_ledger_record_find(g_cap_records, g_cap_records_n, path);
}""",
    )
    text = _body(
        text,
        "static int cap_in_window(long deadline) {",
        "/* 旧账本没有身份字段",
        """static int cap_in_window(long deadline) {
  return rs_ledger_in_window(deadline, mono_ms());
}""",
    )
    text = _body(
        text,
        "static int cpu_floor_allows(const char *path, long want) {",
        "static const struct cap_record *cap_record_find(",
        """static int cpu_floor_allows(const char *path, long want) {
  const char *last = strrchr(path, '/');
  char p[320];
  if (!last || (size_t)(last - path) >= sizeof p - sizeof "/scaling_min_freq") return 0;
  snprintf(p, sizeof p, "%.*s/scaling_min_freq", (int)(last - path), path);
  long min = read_num(p);
  static long last_log = -300;
  long now = mono_sec();
  int allowed = rs_ledger_floor_allows(min, want, now, &last_log);
  if (allowed < 0) {
    log("CPU_FLOOR：下限 %ld 不允许目标 %ld，保留平台值 (%s)", min, want, path);
    return 0;
  }
  return allowed;
}""",
    )
    # cap_record_find was moved above cap_in_window; keep the original
    # declaration order's dependency independent by requiring this anchor to
    # occur only once in the untouched reference.
    text = _body(
        text,
        "static int cap_identity(const struct cap_record *r) {",
        "#ifdef SF_TEST\n/* 隔离夹具模拟写入被拒的同时", 
        """static int cap_identity(const struct cap_record *r) {
  if (!r->ino) return 1;
  struct stat st;
  if (stat(r->path, &st)) return -1;
  return rs_ledger_identity(r, (uint64_t)st.st_dev, (uint64_t)st.st_ino, 1);
}

""",
    )
    text = _body(
        text,
        "static int cap_write_checked(const struct cap_record *r, long current, long want) {",
        "/* scaling_max_freq 读到的是多个 QoS 请求的最小值。",
        """static int cap_write_checked(const struct cap_record *r, long current, long want) {
  int fd = open(r->path, O_WRONLY | O_CLOEXEC);
  if (fd < 0) return CAP_REJECTED;
  struct stat st;
  if (fstat(fd, &st)) { close(fd); return CAP_ERROR; }
  int same = cap_identity(r);
  long observed = same == 1 ? read_num(r->path) : current;
  int floor_ok = 1;
  if (same == 1 && observed == current && r->cpu)
    floor_ok = cpu_floor_allows(r->path, want);
  if (!rs_ledger_write_preflight(r, current, want, 1, (uint64_t)st.st_dev,
                                 (uint64_t)st.st_ino, same, observed, floor_ok)) {
    close(fd); return CAP_ERROR;
  }
#ifdef SF_TEST
  if (cap_test_write) { close(fd); return cap_test_write(r->path, want); }
  if (!strncmp(r->path, TMP_RUN "/", sizeof(TMP_RUN "/") - 1) && ftruncate(fd, 0)) {
    close(fd); return CAP_ERROR;
  }
#endif
  char text[32];
  int n = snprintf(text, sizeof text, "%ld\\n", want);
  ssize_t count = write(fd, text, n);
  close(fd);
  return count == n ? CAP_READY : CAP_REJECTED;
}

""",
    )
    text = _body(
        text,
        "static int cap_cpu_masked(const struct cap_record *r, long cur) {",
        "/* 外部低帽只留证观察",
        """static int cap_cpu_masked(const struct cap_record *r, long cur) {
  return rs_ledger_cpu_masked(r, cur);
}

""",
    )
    text = _body(
        text,
        "static int cap_request_unresolved(const struct cap_record *r, long cur) {",
        "/* A missing read never proves",
        """static int cap_request_unresolved(const struct cap_record *r, long cur) {
  return rs_ledger_request_unresolved(r, cur, mono_ms());
}

""",
    )
    text = _body(
        text,
        "static int cap_observe_record(const char *path, long got) {",
        "/* 可选 expected 是控制器建立基线时的节点；",
        """static int cap_observe_record(const char *path, long got) {
  const struct cap_record *r = cap_record_find(path);
  if (g_cap_records_bad) return CAP_ERROR;
  if (!r) return CAP_READY;
  int same = got < 0 ? 1 : cap_identity(r);
  struct cap_record next;
  int action = rs_ledger_observe(r, got, same, mono_ms(), &next);
  if (action == 0) return CAP_READY;
  if (action == 1) return CAP_SETTLING;
  if (action == 2) {
    if (same == 0)
      log("频率节点已重建，撤销旧归属，不写新节点：%s", path);
    return cap_record_set(path, NULL) ? CAP_ERROR : CAP_READY;
  }
  if (action == 3) return cap_record_set(path, &next) ? CAP_ERROR : CAP_READY;
  return CAP_ERROR;
}

""",
    )
    text = _body(
        text,
        "static int cap_apply_checked(const char *path, long before, long current, long want, int cpu,",
        "static int cap_apply_tracked(",
        """static int cap_apply_checked(const char *path, long before, long current, long want, int cpu,
                             const struct stat *expected) {
  if (read_num(path) != current || (cpu && !cpu_floor_allows(path, want))) return CAP_ERROR;
  int had_record = cap_record_find(path) != NULL;
  int observed = cap_observe_record(path, current);
  if (observed != CAP_READY) return observed;
  const struct cap_record *r = cap_record_find(path);
  /* 上层采样后节点可能重建。二次核对已撤账时，旧 before 和放宽授权一并失效。 */
  if (!r && (had_record || before != current)) return CAP_ERROR;
  struct cap_record prior;
  if (r) { prior = *r; before = r->before; }
  struct stat st;
  if (stat(path, &st) || !st.st_ino ||
      (r && r->ino && (st.st_dev != r->dev || st.st_ino != r->ino)) ||
      (expected && (expected->st_dev != st.st_dev || expected->st_ino != st.st_ino)))
    return CAP_ERROR;
  struct cap_record next;
  if (!rs_ledger_apply_prepare(path, before, current, want, cpu,
                               mono_ms() + CAP_SETTLE_MS, (uint64_t)st.st_dev,
                               (uint64_t)st.st_ino, &next))
    return CAP_ERROR;
  if (cap_record_set(path, &next)) {
    log("WARN 封顶账本写入失败：%s", path);
    return CAP_ERROR;
  }
  int rc = cap_write_checked(&next, current, want);
  if (rc != CAP_READY) {
    /* 未完整提交就不能认领回读，即使厂商刚好写了相同目标。已有归属原样保留。 */
    if (cap_record_set(path, r ? &prior : NULL)) { g_cap_records_bad = 1; return CAP_ERROR; }
    return rc;
  }
  /* 完整 write 才能把意图升级为请求。常见的同步回读直接合并到确认记录，
   * 只有异步回读才需要单独持久化提交状态。 */
  if (cpu) {
    for (int i = 0; i < g_cap_records_n; i++)
      if (!strcmp(g_cap_records[i].path, path)) g_cap_records[i].preparing = 0;
  }
  long got = read_num(path);
  /* 异步 QoS 回执只短暂补读，绝不补写；不同的有效上限立即让位。 */
  if (cpu) for (int i = 0; i < 2 && (got < 0 || got == current); i++) {
    usleep(1000);
    got = read_num(path);
  }
  observed = cap_observe_record(path, got);
  if (cpu && observed != CAP_READY && cap_records_save(g_cap_records, g_cap_records_n)) return CAP_ERROR;
  return rs_ledger_apply_outcome(observed, got, want);
}

""",
    )
    text = _body(
        text,
        "static int cap_record_is_floor(const struct cap_record *r) {",
        "static int cap_restore_stage(",
        """static int cap_record_is_floor(const struct cap_record *r) {
  return rs_ledger_is_floor(r);
}

static int cap_record_is_walt(const struct cap_record *r) {
  return rs_ledger_is_walt(r);
}

""",
    )
    text = _body(
        text,
        "static int cap_restore_stage(const struct cap_record *r) {",
        "static int cap_restore_one(",
        """static int cap_restore_stage(const struct cap_record *r) {
  return rs_ledger_restore_stage(r);
}

""",
    )
    text = _body(
        text,
        "static int cap_restore_one(const struct cap_record *r) {",
        "static void cap_restore_saved(",
        """static int cap_restore_one(const struct cap_record *r) {
  if (r->preparing) return -1;
  long cur = read_num(r->path);
  if (cur < 0) return -1;
  int same = cap_identity(r);
  if (same <= 0) return same;
  long max = 0;
  if (cap_record_is_floor(r)) {
    char max_path[320];
    snprintf(max_path, sizeof max_path, "%.*s/scaling_max_freq",
             (int)(strrchr(r->path, '/') - r->path), r->path);
    max = read_num(max_path);
  }
  int decision = rs_ledger_restore_decision(r, cur, same, mono_ms(), max);
  if (decision != 1) return decision;
  if (cap_write_checked(r, cur, r->before) != CAP_READY) return -1;
  long got = read_num(r->path);
  /* 对齐上游的 35ms 回读窗口：cpufreq 工作线程尚未执行时只读，不重复写。 */
  if (r->cpu) {
    for (int i = 0; i < 7 && got == cur; i++) {
      usleep(5000);
      got = read_num(r->path);
    }
  }
  int readback = rs_ledger_restore_readback(r, cur, got);
  if (r->cpu && readback == 0 && got > 0 && got != cur && got != r->before)
    log("CPU 交还后系统另设上限 %ld，保留平台值 (%s)", got, r->path);
  return readback;
}

""",
    )
    prep_old = """    if (rows[n].preparing) {
      if (rows[n].previous==rows[n].before) continue;
      rows[n].wanted=rows[n].previous;
      rows[n].settle_until=0;
      rows[n].preparing=0;
    }
"""
    prep_new = """    int prep = rs_ledger_restore_prepare(&rows[n]);
    if (prep < 0) { g_cap_records_bad = 1; break; }
    if (prep == 0) continue;
"""
    if text.count(prep_old) != 1:
        raise ValueError("restore preparation anchor changed")
    text = text.replace(prep_old, prep_new, 1)
    path.write_text(text, encoding="utf-8")


if __name__ == "__main__":
    raise SystemExit("import wire(root) with the BUILD src directory")
