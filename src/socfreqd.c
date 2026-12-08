#define _GNU_SOURCE
#include <ctype.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/file.h>
#include <sys/prctl.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <time.h>
#include <stdint.h>
#include <sys/system_properties.h>
#include <unistd.h>
#include <sys/syscall.h>

/* icon.c：取应用图标，与限频逻辑无关，只在 icon 子命令里调用。 */
int icon_from_apk(const char *apk, const char *want);
/* score 子命令：stdin 收条目名，stdout 打 "分数\t名字"，给 api.sh 的 */
int icon_score_stdin(void);
/* appinfo.c：从 APK 里读「应用名」和「声明的桌面图标路径」。 */
int appinfo_label(const char *apk, char *out, size_t osz);
int appinfo_iconpath(const char *apk, char *out, size_t osz);
int appinfo_labels_stdin(void);
#ifdef SF_TEST
int sf_test_pool_str(const uint8_t *p, size_t n, uint32_t idx,
                     char *out, size_t osz);
#endif
/* adapt.c：三个实时传感器（PSI / 温度 / 充电态）合成一个"封顶偏移"。 */
#include "adapt.h"

#ifndef SF_MODDIR
#define SF_MODDIR "/data/adb/modules/soc_freqcap"
#endif
/* 可变状态的家。不能放在模块目录里：管理器升级模块会重建 */
#ifndef SF_DATADIR
#define SF_DATADIR "/data/adb/soc_freqcap"
#endif
#ifndef SF_VERSION
#define SF_VERSION "2.5 Beta8 fix"
#endif

/* policy 的容器目录。里面只有 policyN/ 子目录，没有 cpuN/。 */
#define CPUFREQ "/sys/devices/system/cpu/cpufreq"
/* 核心的容器目录。逐核路径是 CPUBASE "/cpuN/cpufreq/..."。 */
#define CPUBASE "/sys/devices/system/cpu"
#define RUN_DIR   SF_DATADIR "/run"
/* 运行态文件放 /dev 内存盘：心跳/状态/逐核窗口每轮都在写，落在 F2FS */
#define TMP_RUN   "/dev/soc_freqcap"
#define STATE_FILE SF_DATADIR "/state"
#define LOCK_FILE SF_DATADIR "/socfreqd.lock"
#define LOG_FILE  SF_DATADIR "/socfreqd.log"
#define PAUSE_FILE SF_DATADIR "/pause"
#define NODES_JOURNAL RUN_DIR "/nodes.saved"
#define PERM_JOURNAL RUN_DIR "/perms.saved"
#define GOV_JOURNAL RUN_DIR "/govs.saved"
/* 开机满血窗口的截止秒。service.sh 写、守护读并在到点时删除。 */
#define BOOT_BOOST_FILE RUN_DIR "/boot_boost_until"
#define CFG_FILE   SF_DATADIR "/socfreq.conf"
#define GAME_LIST  SF_DATADIR "/games.txt"
/* 分应用档位：pkg=full / pkg=60 / pkg=60:40。优先级 应用专属 > 全局百分比。 */
#define MODE_FILE  SF_DATADIR "/app_modes.conf"
#define CAT_FILE   SF_DATADIR "/app_categories.conf"
#define CAT_DEFAULTS SF_DATADIR "/defaults/app_categories.conf"
#define CAT_FALLBACK SF_MODDIR "/app_categories.conf"
#define STATUS_FILE TMP_RUN "/status"
#define HEARTBEAT_FILE TMP_RUN "/heartbeat"
#define CORE_STATE_FILE TMP_RUN "/cores.state"
#define CORE_STATE_LOCK TMP_RUN "/cores.lock"
/* MTK 天玑（gpufreqv2）：没有 GPU devfreq，上限走 limit_table 的层约束。 */
#define MTK_LIMIT   "/proc/gpufreqv2/limit_table"
#define MTK_OPP     "/proc/gpufreqv2/stack_working_opp_table"
#define MTK_GPU_SNAP RUN_DIR "/gpu_mtk.saved"

/* CPU 封顶的第二道锁（MTK PPM / 高通 msm_performance） */
#define PPM_DIR        "/proc/ppm"
#define PPM_ENABLED    "/proc/ppm/enabled"
#define PPM_MAX_NODE   "/proc/ppm/policy/hard_userlimit_max_cpu_freq"
#define PPM_MIN_NODE   "/proc/ppm/policy/hard_userlimit_min_cpu_freq"
#define PPM_JOURNAL    RUN_DIR "/ppm.saved"
#define PPM_LAST       TMP_RUN "/ppm.last"

#define MSM_MAX_NODE   "/sys/module/msm_performance/parameters/cpu_max_freq"
#define MSM_MAX_ALT    "/sys/kernel/msm_performance/parameters/cpu_max_freq"
#define MSM_MIN_NODE   "/sys/module/msm_performance/parameters/cpu_min_freq"
#define MSM_MIN_ALT    "/sys/kernel/msm_performance/parameters/cpu_min_freq"
#define MSM_JOURNAL    RUN_DIR "/msm.saved"
#define MSM_LAST       TMP_RUN "/msm.last"

/* 老 MTK（无 devfreq max 节点）的 GPU 上限：写的是 OPP index，不是频率。 */
#define MTK_GED_UPBOUND "/sys/kernel/ged/hal/custom_upbound_gpu_freq"
#define MTK_OLD_OPP     "/proc/gpufreq/gpufreq_opp_dump"

enum {
  CAP_BE_AUTO = 0,
  CAP_BE_SYSFS,
  CAP_BE_PPM,
  CAP_BE_MSM,
};

#define MAX_POLICY 16
/* 核心数上限。8 核是当前主流（骁龙 8 Elite 到 8 核，天玑 9400 也 8+1）。 */
#define MAX_CORES 16
#define MAX_NODE 64
#define MAX_PKG 512
#define PKG_LEN 256

/* 配置与全局状态                                                     */

#define SCREEN_KEEP  0   /* 熄屏不改变封顶，但按亮屏全量路径巡检（旧行为） */
#define SCREEN_UNCAP 1   /* 熄屏交还系统，轻巡检 */
#define SCREEN_CAP   2   /* 熄屏保持封顶，轻巡检（只压回被顶高的上限） */
#define FSM_STATES   6

struct cfg {
  int interval;        /* 常态巡检间隔秒 */
  /* 调度策略：0=限频（固定百分比），1=智能（按负载状态给目标）。 */
  int strategy;
  int grace;           /* 游戏退出宽限秒 */
  /* 动态封顶（「Boost 与压制」页，默认关）：一个开关 = 完整压制， */
  int suppress;        /* 1 = 动态封顶（1s 快拍动态天花板） */
  int kernel_tune;     /* 0 关 / 1 均衡 / 2 省电 / 3 自定义 */
  int kt_up[4], kt_dn[4];   /* 调速器升/降频限速（µs），按 超大/大/中/小 四簇 */
  int kt_um[3];             /* uclamp.max：top-app / foreground / dex2oat */
  int sup_style;       /* 0 = 均衡（地板 80%），1 = 省电（地板 70%、降档更快），
                          2 = 轻量（封顶和静置档同省电，但不碰调速器/uclamp/cpuset） */
  /* 辅助调速器（参照 Scene 的 Limiter 思路，默认关）：
     按实测负载给每簇算一个"够用 + 固定余量"的频率上限，自己写 scaling_max_freq。
     和动态封顶互斥：开了它就不再跑动态封顶（两个都在写 max 会互相打架）。 */
  int limiter;          /* 1 = 开 */
  int limiter_apps;     /* 普通应用里启用（默认 1） */
  int limiter_games;    /* 游戏里也启用（默认 0，交还系统） */
  int limiter_sample;   /* 1 = /proc/stat，2 = /proc/schedstat，3 = perf event（对齐 Scene） */
  int limiter_hi;       /* 负载 >= 它收 STEP（默认 85） */
  int limiter_lo;       /* 负载 <= 它放 STEP（默认 45） */
  int limiter_step;     /* 每次收/放几个百分点（默认 5） */
  int limiter_floor;    /* 收紧下限（默认 25） */
  int limiter_dyn_min;  /* 1 = 下限跟着目标走 */
  int limiter_ratio_prime, limiter_ratio_mid, limiter_ratio_little;
  int limiter_ramp_up, limiter_ramp_down;   /* MHz/s */
  int limiter_margin;   /* 手动余量 kHz；0 = 自动（按簇上限的 8%，高频段减半） */
  int limiter_smooth;   /* 平滑窗口样本数（1~16，默认 8） */
  int limiter_prefer;   /* 1 省电 / 2 平衡 / 3 性能（默认 2） */
  int gov_up_us[3];    /* 升频限速 µs：0=BIG 1=MID 2=LITTLE（100~50000） */
  /* uclamp.max 覆盖（0 = 用内置表）。不同 SoC 的"最舒服"值不一样，
     有些机型 top-app 压到 55 就卡、压到 80 又没用，交给用户调。 */
  int uclamp_top, uclamp_fg, uclamp_dex;
  int gov_down_us[3];  /* 降频限速 µs，同上（0=不限速） */
  /* WALT 频率节点跟随封顶：1 = rtg_boost_freq/hispeed_cond_freq 按
     min(原值, 当前封顶) 收；0 = 不碰（默认）。见 walt_follow_apply()。 */
  int gov_walt_follow;
  /* 前台包名从 App 的无障碍服务取（1=允许，默认）。有些 ROM 的 top-app
     cpuset / dumpsys 拿不到真正的游戏包（实测一直报 com.android.incallui），
     游戏里也照常限频；无障碍的 windowStateChanged 是系统直接给的，最可靠。 */
  int fg_acc;
  /* 智能模式切前台首拍预热档：0=关，1=轻载(65%)，2=中载(85%)，3=重载(100%)。 */
  int app_switch_tier;
  /* FSM 六态参数；0 = 用内置默认。group 0=BIG 1=其他核。 */
  int fsm_cpu[FSM_STATES][2];
  int fsm_min[FSM_STATES][2];
  int fsm_gpu[FSM_STATES];
  int fsm_cpu_hi_in, fsm_cpu_hi_out, fsm_cpu_mod_in, fsm_cpu_mod_out;
  int fsm_gpu_game_in, fsm_gpu_game_out, fsm_gpu_hi_in, fsm_gpu_hi_out;
  int fsm_up_s, fsm_down_s, fsm_pair_s;
  int fsm_warmup_s, fsm_dwell_heavy_s, fsm_dwell_game_s;
  int fsm_dwell_sustain_s, fsm_thermal_hold_s;
  int fsm_temp_in, fsm_temp_out;
  int fsm_psi_mod, fsm_psi_hi, fsm_skin_hi, fsm_skin_lo, fsm_adpf_hi;
  int fsm_hr_soft, fsm_hr_hard;
  int pct[4];          /* big / mid2 / mid / little 封顶百分比 */
  /* 进阶最低频：每个簇的 scaling_min_freq 下限，百分比；0 = 跟随系统。 */
  int min_pct[4];
  /* M 簇封顶下限（Hz）：只作用于最低频档（2 簇机型的 LITTLE/M 簇）。 */
  int cap_floor_m;
  /* 窗口守护：下限至少比封顶低几个频点（0 = 关）。见 window_floor()。 */
  int min_window;
  int gpu_pct;         /* GPU 封顶百分比 */
  int gpu_min_lock;    /* 1 = 把 GPU 下限压回最低档（devfreq 一路，非关 boost） */
  int gpu_mod_pct;      /* -1 = 不写 mod_percent；0-100 写入值 */
  int gmu_min_lvl, gmu_max_lvl;   /* -1 = 不写；0..N 档位 */
  int gpu_boost_off;   /* 1 = 关掉 GPU boost 源（dcvs_boost / touch_wake / devfreq_boost） */
  int bg_light;        /* 1 = 后台分组常驻轻压制（与动态封顶无关） */
  int screen_uncap;    /* 旧键：1 = 熄屏时解除限频；仅无 SCREEN_POLICY 时参与映射 */
  int screen_policy;   /* SCREEN_KEEP / SCREEN_UNCAP */
  int soff_interval;   /* 熄屏轻巡检周期秒 */
  char screen_state_path[192]; /* 亮屏信号；空 = 启动时自动挑 */
  /* P0b：深度空闲（电流归一化后判定） */
  int idle_current_ma;
  int idle_hold_cycle;
  int idle_interval;
  int wake_delta_ma;
  char batt_current_path[192];
  int batt_current_ma_unit; /* 1 = 原始值已经是 mA；0 = µA */
  int batt_current_auto;    /* 1 = 按量级自动识别单位 */
  int boot_full_s;     /* 开机后满血秒数，0 = 关 */
  char governor[32];   /* 日常调速器，空 = 不干预 */
  int big_min;         /* 1 = 超大核压到最低频（不关闭核心） */
  int big_offline;     /* 1 = 常态直接关掉超大核，游戏/满血时上线 */
  int cpu_min_lock;    /* 1 = 常态把各簇下限压到 cpuinfo_min（有节流+退避） */
  /* 1 = 前台命中游戏名单时直接判 GAMING（Kin/ASB 的 pkg_agrees），0 = 只看负载 */
  int fsm_game_hint;
  /* 1 = 详细日志（每拍/每状态都打封顶明细）；0 = 精简（只在数值变了才打） */
  int log_verbose;
  /* 1 = 智能模式用 ASB/Kin 频阶模型（包络 + 级别），0 = 旧的百分比查表 */
  int fsm_bounds;
  /* 0..1000：0 = 均衡包络，1000 = 省电包络（ASB alpha） */
  int fsm_alpha;
  /* 放电电流闸门（mA）：HEAVY 需 ≥cur_heavy，读不到 CPU% 时 ≥cur_mod 可判 MODERATE */
  int fsm_cur_heavy, fsm_cur_mod;
  /* 限频模式的"跟随下限"（Scene 式）：上限不变，下限随负载在 hardware_min~cap*N% 之间动 */
  /* CAP_MIN_FOLLOW（跟随封顶的下限）已整体删除：它会把 min 顶到封顶，
     min==max 后整簇没有下降空间，表现为 cpumin 锁死、厂商压不动 max。 */
  /* 智能模式会话学习：1 = 按 ASB 的会话信号漂移 alpha */
  int fsm_learn;
  int fsm_learn_rate;   /* 千分比，默认 100 = 每次只动信号的 10% */
  /* 前台/多窗口探测节流档位（ASB V64 ProbeCadence）：8s/25s/120s */
  int probe_cadence;
  /* 夜间静默轮询：夜间息屏时把巡检间隔拉长到 quiet_night_s */
  int quiet_night, quiet_night_s;
  int night_start, night_end;   /* 夜间安静起止小时（0..23），默认 0 / 7 */
  int auto_batt;                /* 低电自动省电，默认 1 */
  int charge_saver;             /* 充电时也省电，默认 0 */
  int cool_perf;                /* 低温性能，默认 1 */
  int sys_tune, boot_trim, bg_trim, bg_trim_interval;
  int drain_high;               /* 高耗电判定 %/h，默认 14 */
  int tick_s;                   /* 智能决策周期（秒），默认 2 */
  int th_protect;               /* 热保护温度（℃），0 = 关 */
  /* DEEP_IDLE 背景 uclamp 上限（%，0/>=100 = 关） */
  int idle_uclamp;
  /* 未显式配置的应用自动套用「其他」画像档 */
  int app_profile;
  /* Kin 旁路子系统 */
  int camera_hold, camera_hold_pct;   /* 相机前台时把 caps 软钳到 hwmax*pct% */
  char camera_pkgs[256];              /* 额外相机包名，逗号分隔 */
  int fsm_joint;                      /* zTT：热受限 GAMING 且 GPU≥90 时削大核 8% */
  int game_cpuset_fix;                /* 游戏态 top-app cpuset 被收窄后矫正 */
  /* 游戏态自动免打扰（默认关，会改用户可见行为） */
  int game_dnd;
  /* WiFi 省电：0=auto（不动）, 1=on, 2=off */
  int wifi_ps;
  /* CPU 封顶后端：auto=有 PPM/msm 节点就加第二道锁；sysfs=只写 sysfs */
  int cap_backend;
  /* 实时偏移（adapt.c）。都是"百分点"，只加在生效值上，不写回配置。 */
  struct adapt_cfg ad;
};

static struct cfg cfg;

/* 压制风格：0=均衡 1=省电 2=轻量。
   轻量和省电共用同一套封顶策略（地板 70% / 静置档），区别只在
   "动不动调速器、uclamp、cpuset"，轻量一个都不碰，频率怎么走由厂商 governor 决定。
   两个判定放在这里（而不是函数区），是因为调速器、uclamp、cpuset 三处都要用，
   分散定义会变成隐式声明。 */
static int sup_light(void) { return cfg.sup_style == 2; }
static int sup_power(void) { return cfg.sup_style != 0; }
/* 智能模式独占封顶：FSM 开了就不再叠动态封顶。 */
static int suppress_on(void) {
  return cfg.suppress && cfg.strategy != 1;
}
static char g_state[16] = "normal";
/* 交还系统的原因：game / screen / boot / app。 */
static char g_reason[16] = "-";
static char g_game[PKG_LEN];
/* 本轮读到的前台包名（不代表命中游戏名单）。 */
static char g_fg[PKG_LEN];
/* 熄屏轻巡检（SCREEN_POLICY=uncap）。g_screen_off 与封顶状态分开 */
static int g_screen_off;
static char g_scr_path[192];  /* 亮屏信号文件；空 = 没有可用文件 */
static int g_scr_invert;      /* 1 = blank 语义（0=亮）；0 = 亮度（>0=亮） */
static int g_scr_bad;         /* 信号与 dumpsys 不符的次数；连续 3 次就停用 */
static int g_scr_fallback;    /* 1 = 已降级为 dumpsys，配置重载不再重新启用坏节点 */
static char g_scr_cfg_seen[192]; /* 上次 SCREEN_STATE_PATH，区分"配置没变" */
static int g_scr_check;       /* 兜底校验计数 */
static int g_soff_th;         /* 熄屏温控节拍：每 4 拍采一次 */
/* P0b：熄屏深睡。g_deep 只影响周期和电流判定；亮屏信号每轮仍读。 */
static int g_deep;
static long g_idle_ema;
static int g_idle_hold;
static int g_soff_keep;       /* 熄屏瞬间的快照应用是 pkg=keep */
static char g_soff_pkg[PKG_LEN];
static int g_have_lock;
static int g_lock_fd = -1;

static void cpu_min_patrol(void);
static long batt_current_ma_now(void);
static int vendor_headroom(int *valid, int *soft, int *hard);
static void cpu_min_refresh(void);
static void cpu_min_restore_user(void);
static void cpu_min_restore(void);
static void big_offline_apply(void);
static void big_offline_restore(const char *why);
static volatile sig_atomic_t g_stop;

static void load_cfg(void);

static long mono_sec(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return ts.tv_sec;
}

static long mono_ms(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return (long)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

/* 看门狗心跳：每轮巡检写一次 mtime。service.sh 只 stat 这个文件 */
static long g_hb_at;
static void heartbeat(void) {
  long now = mono_sec();
  if (g_hb_at && now - g_hb_at < 60) return;
  char tmp[256];
  snprintf(tmp, sizeof tmp, "%s.tmp", HEARTBEAT_FILE);
  FILE *f = fopen(tmp, "w");
  if (!f) return;
  fprintf(f, "%ld\n", now);
  fclose(f);
  rename(tmp, HEARTBEAT_FILE);
  g_hb_at = now;
}

/* 日志                                                               */

static int g_logfd = -1;
static unsigned g_logcount;

static void log_open(void) {
  
  g_logfd = open(LOG_FILE, O_WRONLY | O_CREAT | O_APPEND, 0644);
}

/* 每 64 次才量一次大小，超 256KB 就砍掉旧的一半，避免长跑撑爆存储。 */
static int g_log_ino_n;
static void log_trim(void) {
  if (++g_logcount % 64) return;
  struct stat st;
  if (fstat(g_logfd, &st) || st.st_size < 256 * 1024) return;
  char tmp[sizeof LOG_FILE + 8];
  snprintf(tmp, sizeof tmp, "%s.trim", LOG_FILE);
  int in = open(LOG_FILE, O_RDONLY);
  if (in < 0) return;
  off_t skip = st.st_size / 2;
  if (lseek(in, skip, SEEK_SET) != skip) { close(in); return; }
  int out = open(tmp, O_WRONLY | O_CREAT | O_TRUNC, 0644);
  if (out < 0) { close(in); return; }
  char buf[4096];
  ssize_t r = 0;
  while ((r = read(in, buf, sizeof buf)) > 0) {
    if (write(out, buf, r) != r) { r = -1; break; }
  }
  close(in);
  if (close(out) != 0 || r < 0) { unlink(tmp); return; }
  if (rename(tmp, LOG_FILE) != 0) { unlink(tmp); return; }
  close(g_logfd);
  g_logfd = -1;
  log_open();
}

static void logf_(const char *fmt, ...) {
  if (g_logfd < 0) return;
  char buf[512];
  time_t t = time(NULL);
  struct tm tm;
  localtime_r(&t, &tm);
  int n = snprintf(buf, sizeof buf, "[%04d/%02d/%02d %02d:%02d:%02d] ",
                   tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday,
                   tm.tm_hour, tm.tm_min, tm.tm_sec);
  if (n < 0) n = 0;
  va_list ap;
  va_start(ap, fmt);
  int r = vsnprintf(buf + n, sizeof buf - n, fmt, ap);
  va_end(ap);
  /* vsnprintf 可能返回负数或"本应写入的长度"，直接累加再加裁剪会把 n 算成
     负数或溢出，buf[n] 越界写、write 的长度被当成巨大的 size_t——往日志里
     灌一大片 0 字节，正是"日志文件里出现 NUL、tail 只显示到某一刻"的来源。 */
  if (r > 0) n += r;
  if (n > (int)sizeof buf - 2) n = sizeof buf - 2;
  if (n < 1) return;
  buf[n++] = '\n';
  ssize_t w = write(g_logfd, buf, (size_t)n);
  (void)w;
  /* 日志文件可能被外部换掉（App 看日志、清理脚本、手动清空都会 rename/truncate）。
     换掉之后 g_logfd 还指着那个已经 unlink 的 inode，之后所有写入都进黑洞——
     表现就是"日志停在某一刻再也不动"。每 32 行核对一次 inode，不一致就重开。 */
  if (++g_log_ino_n >= 32) {
    g_log_ino_n = 0;
    struct stat a, b;
    if (!fstat(g_logfd, &a) && !stat(LOG_FILE, &b) &&
        (a.st_ino != b.st_ino || a.st_dev != b.st_dev)) {
      close(g_logfd);
      g_logfd = -1;
      log_open();
      if (g_logfd >= 0) write(g_logfd, "[log] 文件被替换，已重新接管\n", 46);
    }
  }
  log_trim();
}

#define log(...) logf_(__VA_ARGS__)

/* sysfs 基础读写                                                     */

static int read_file(const char *path, char *buf, size_t len) {
  int fd = open(path, O_RDONLY);
  if (fd < 0) return -1;
  ssize_t n = read(fd, buf, len - 1);
  close(fd);
  if (n <= 0) return -1;
  buf[n] = 0;
  while (n > 0 && strchr(" \t\r\n", buf[n - 1])) buf[--n] = 0;
  return 0;
}

static long read_num(const char *path) {
  char b[64];
  if (read_file(path, b, sizeof b) || !isdigit((unsigned char)b[0])) return -1;
  return strtol(b, NULL, 10);
}

/* 配置文件指纹：秒级 mtime 会让"同一秒连写两次"漏重载；带上纳秒 */
static uint64_t file_stamp(const char *path) {
  struct stat st;
  if (stat(path, &st)) return 0;
  uint64_t ns = (uint64_t)st.st_mtim.tv_sec * 1000000000ULL +
                (uint64_t)st.st_mtim.tv_nsec;
  return ns ^ ((uint64_t)st.st_size << 32) ^ (uint64_t)st.st_ino;
}

/* procfs 命令节点（limit_table）：一次写一整行，不截断。 */
static int write_text(const char *path, const char *s) {
  int fd = open(path, O_WRONLY);
  if (fd < 0) return -1;
  size_t len = strlen(s);
  ssize_t n = write(fd, s, len);
  close(fd);
  return (n == (ssize_t)len) ? 0 : -1;
}

/* 普通文件快照：需要截断旧内容。 */
static int write_text_file(const char *path, const char *s) {
  int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
  if (fd < 0) return -1;
  size_t len = strlen(s);
  ssize_t n = write(fd, s, len);
  close(fd);
  return (n == (ssize_t)len) ? 0 : -1;
}

/* 有符号读数。battery/current_now 在充电时可能是负值（PJZ110 实测 -404） */
static int read_signed(const char *path, long *out) {
  char b[64];
  if (read_file(path, b, sizeof b)) return 0;
  char *p = b;
  while (*p && isspace((unsigned char)*p)) p++;
  if (*p != '-' && !isdigit((unsigned char)*p)) return 0;
  char *end = NULL;
  long v = strtol(p, &end, 10);
  if (end == p) return 0;
  *out = v;
  return 1;
}

/* 这个核心在不在。 */
static int core_path(char *b, size_t n, int c, const char *leaf) {
  return snprintf(b, n, CPUBASE "/cpu%d/cpufreq/%s", c, leaf);
}

static int core_exists(int c) {
  char b[96];
  core_path(b, sizeof b, c, "cpuinfo_max_freq");
  return read_num(b) > 0;
}

/* 这颗核的 cpufreq 是不是符号链接。内核会建 */
static int core_policy_of(int c) {
  char b[96], link[160];
  /* 路径不能带尾斜杠。 */
  snprintf(b, sizeof b, CPUBASE "/cpu%d/cpufreq", c);
  ssize_t k = readlink(b, link, sizeof link - 1);
  if (k <= 0) return -1;
  link[k] = 0;
  const char *s = strrchr(link, '/');
  if (!s) return -1;
  if (strncmp(s + 1, "policy", 6)) return -1;
  return atoi(s + 7);
}

#define CORE_HIST_N 5
struct core_hist {
  long freq[CORE_HIST_N];   /* 旧 → 新 */
  long load[CORE_HIST_N];   /* 0~100 */
  int  n;
  long prev_total, prev_idle;
  int  have_prev;
};
static struct core_hist g_ch[MAX_CORES];

static int core_load_pct(long total, long idle, long pt, long pi) {
  long dt = total - pt, di = idle - pi;
  if (dt <= 0 || di < 0) return 0;
  long v = (dt - di) * 100 / dt;
  if (v < 0) v = 0;
  if (v > 100) v = 100;
  return (int)v;
}

/* 旧样本左移，新样本放最右；第一次直接铺满 5 格 */
static void core_hist_push(struct core_hist *h, long freq, long load) {
  if (h->n <= 0) {
    for (int i = 0; i < CORE_HIST_N; i++) { h->freq[i] = freq; h->load[i] = load; }
    h->n = CORE_HIST_N;
    return;
  }
  int n = h->n < CORE_HIST_N ? h->n : CORE_HIST_N - 1;
  for (int i = 0; i < n; i++) {
    h->freq[i] = h->freq[i + 1];
    h->load[i] = h->load[i + 1];
  }
  h->freq[n] = freq;
  h->load[n] = load;
  if (h->n < CORE_HIST_N) h->n++;
}

static void core_hist_range(const struct core_hist *h, long *lo, long *hi) {
  *lo = 0; *hi = 0;
  for (int i = 0; i < h->n; i++) {
    long f = h->freq[i];
    if (f <= 0) continue;
    if (!*lo || f < *lo) *lo = f;
    if (f > *hi) *hi = f;
  }
}

/* 读 /proc/stat 的 cpuN 行：total（前 8 项和）/ idle（idle+iowait）。 */
static int core_stat_read(long *total, long *idle) {
  FILE *f = fopen("/proc/stat", "r");
  if (!f) return 0;
  char line[256];
  int got = 0;
  while (fgets(line, sizeof line, f)) {
    if (strncmp(line, "cpu", 3) || line[3] < '0' || line[3] > '9') continue;
    int c = atoi(line + 3);
    if (c < 0 || c >= MAX_CORES) continue;
    long v[8] = {0};
    int k = sscanf(line, "cpu%d %ld %ld %ld %ld %ld %ld %ld %ld",
                   &c, &v[0], &v[1], &v[2], &v[3], &v[4], &v[5], &v[6], &v[7]);
    if (k < 5) continue;
    long sum = 0;
    for (int i = 0; i < 8; i++) sum += v[i];
    total[c] = sum;
    idle[c] = v[3] + v[4];
    got++;
  }
  fclose(f);
  return got;
}

/* cores 每秒是一个新进程，内存里的窗口活不过一次调用。 */
/* 运行态文件已迁到 /dev/soc_freqcap；旧路径留软链 */
static void tmp_link(const char *target, const char *link) {
  char cur[192];
  ssize_t n = readlink(link, cur, sizeof cur - 1);
  if (n > 0) {
    cur[n] = 0;
    if (!strcmp(cur, target)) return;
  }
  unlink(link);
  symlink(target, link);
}

static void tmp_runtime_init(void) {
  mkdir(TMP_RUN, 0700);
  mkdir(RUN_DIR, 0755);
  tmp_link(HEARTBEAT_FILE, RUN_DIR "/heartbeat");
  tmp_link(STATUS_FILE, RUN_DIR "/status");
}

static int g_core_lock_fd = -1;

static void core_state_lock(void) {
  mkdir(TMP_RUN, 0700);
  mkdir(RUN_DIR, 0755);
  g_core_lock_fd = open(CORE_STATE_LOCK, O_RDWR | O_CREAT, 0644);
  if (g_core_lock_fd >= 0) flock(g_core_lock_fd, LOCK_EX);
}
static void core_state_unlock(void) {
  if (g_core_lock_fd >= 0) {
    flock(g_core_lock_fd, LOCK_UN);
    close(g_core_lock_fd);
    g_core_lock_fd = -1;
  }
}

static void core_state_load(void) {
  FILE *f = fopen(CORE_STATE_FILE, "r");
  if (!f) return;
  char line[4096];
  /* 页面关了很久再打开时，上一拍的 /proc/stat 基线已经过期 */
  long stamp = 0;
  if (!fgets(line, sizeof line, f) || sscanf(line, "v3 %ld", &stamp) != 1 ||
      stamp <= 0) {
    fclose(f);
    return;
  }
  long gap = mono_ms() - stamp;
  if (gap < 0 || gap > 10000) {   /* gap<0 = 重启过，monotonic 归零 */
    fclose(f);
    return;
  }
  while (fgets(line, sizeof line, f)) {
    int cid, hp, n;
    long pt, pi;
    if (sscanf(line, "C %d %d %ld %ld %d", &cid, &hp, &pt, &pi, &n) != 5) continue;
    if (cid < 0 || cid >= MAX_CORES) continue;
    struct core_hist *h = &g_ch[cid];
    memset(h, 0, sizeof *h);
    h->have_prev = hp ? 1 : 0;
    h->prev_total = pt;
    h->prev_idle = pi;
    h->n = n < 0 ? 0 : (n > CORE_HIST_N ? CORE_HIST_N : n);
    if (!fgets(line, sizeof line, f) || strncmp(line, "F ", 2)) continue;
    if (sscanf(line, "F %ld %ld %ld %ld %ld",
               &h->freq[0], &h->freq[1], &h->freq[2], &h->freq[3],
               &h->freq[4]) != 5) {
      h->n = 0;
      continue;
    }
    if (!fgets(line, sizeof line, f) || strncmp(line, "L ", 2)) { h->n = 0; continue; }
    if (sscanf(line, "L %ld %ld %ld %ld %ld",
               &h->load[0], &h->load[1], &h->load[2], &h->load[3],
               &h->load[4]) != 5) {
      h->n = 0;
      continue;
    }
  }
  fclose(f);
}

static void core_state_save(void) {
  char tmp[256];
  snprintf(tmp, sizeof tmp, "%s.tmp.%d", CORE_STATE_FILE, (int)getpid());
  FILE *f = fopen(tmp, "w");
  if (!f) return;
  fprintf(f, "v3 %ld\n", mono_ms());
  for (int c = 0; c < MAX_CORES; c++) {
    struct core_hist *h = &g_ch[c];
    if (h->n <= 0 && !h->have_prev) continue;
    fprintf(f, "C %d %d %ld %ld %d\n", c, h->have_prev ? 1 : 0,
            h->prev_total, h->prev_idle, h->n);
    fprintf(f, "F %ld %ld %ld %ld %ld\n",
            h->freq[0], h->freq[1], h->freq[2], h->freq[3], h->freq[4]);
    fprintf(f, "L %ld %ld %ld %ld %ld\n",
            h->load[0], h->load[1], h->load[2], h->load[3], h->load[4]);
  }
  fclose(f);
  rename(tmp, CORE_STATE_FILE);
}

static int write_num(const char *path, long val) {
  int fd = open(path, O_WRONLY);
  if (fd < 0) return -1;
  char b[32];
  int n = snprintf(b, sizeof b, "%ld\n", val);
  errno = 0;
  ssize_t w = write(fd, b, n);
  int e = errno;
  close(fd);
  if (w == n) return 0;
  errno = e ? e : EIO;
  return -1;
}

static int write_str(const char *path, const char *val) {
  int fd = open(path, O_WRONLY);
  if (fd < 0) return -1;
  size_t l = strlen(val);
  errno = 0;
  ssize_t w = write(fd, val, l);
  int e = errno;
  close(fd);
  if (w == (ssize_t)l) return 0;
  errno = e ? e : EIO;
  return -1;
}

static int read_mode(const char *path) {
  struct stat st;
  if (stat(path, &st)) return 0644;
  return st.st_mode & 07777;
}

/* 只有权限不足才临时 chmod 0644 重试；写完保留 0644，退出时按账本还原 mode。 */
static int g_sys_tuned, g_boot_trimmed;
static long g_bg_trim_last;

/* 系统优化：VM / 网络 / WiFi（低风险，默认开） */
static void sys_tune_tick(void) {
  if (g_sys_tuned || !cfg.sys_tune) return;
  g_sys_tuned = 1;
  write_str("/proc/sys/vm/swappiness", "100");
  write_str("/proc/sys/vm/dirty_ratio", "20");
  write_str("/proc/sys/vm/dirty_background_ratio", "5");
  write_str("/proc/sys/vm/vfs_cache_pressure", "50");
  write_str("/proc/sys/net/core/rmem_max", "2097152");
  write_str("/proc/sys/net/core/wmem_max", "2097152");
  write_str("/proc/sys/net/ipv4/tcp_rmem", "4096 87380 2097152");
  write_str("/proc/sys/net/ipv4/tcp_wmem", "4096 65536 2097152");
  write_str("/sys/module/wlan/parameters/wlan_pm", "1");
}

/* 开机精简：停调试/遥测服务 + 关 WiFi 后台扫描（默认关） */
static void boot_trim_tick(void) {
  if (g_boot_trimmed || !cfg.boot_trim) return;
  g_boot_trimmed = 1;
  system("pm disable-user --user 0 com.android.traceur >/dev/null 2>&1");
  system("pm disable-user --user 0 com.android.cts.verifier >/dev/null 2>&1");
  system("pm disable-user --user 0 com.oplus.logkit >/dev/null 2>&1");
  system("pm disable-user --user 0 com.coloros.logkit >/dev/null 2>&1");
  system("settings put global wifi_scan_always_enabled 0 >/dev/null 2>&1");
}

/* 后台内存回收：只丢页缓存，不杀进程 */
static void bg_trim_tick(long now) {
  if (!cfg.bg_trim) return;
  int iv = cfg.bg_trim_interval > 0 ? cfg.bg_trim_interval : 90;
  if (g_bg_trim_last > 0 && now - g_bg_trim_last < iv) return;
  g_bg_trim_last = now;
  write_str("/proc/sys/vm/drop_caches", "1");
}

/* KTU 对齐：不修改频率节点权限。root 写不进去就按失败上报，
   不再 chmod 0644 强写，也不把节点权限留在模块手里。 */
static int write_str_perm(const char *path, const char *val) {
  return write_str(path, val);
}

static int write_num_perm(const char *path, long val) {
  return write_num(path, val);
}

static void trim(char *s) {
  size_t l = strlen(s);
  while (l && strchr(" \t\r\n", s[l - 1])) s[--l] = 0;
  char *p = s;
  while (*p && isspace((unsigned char)*p)) memmove(p, p + 1, strlen(p));
}

/* journal：写之前先记账，恢复失败也不丢，下次启动再试                 */

/* 严格解析一行账本："路径 值 权限\n"。
   只 sscanf==3 不够：写到一半的行（无换行）、权限只写了半个八进制、
   行尾还有垃圾，都能骗过 sscanf，然后被当成"已记账"，真正原值就丢了。 */
static int journal_parse(const char *line, char *node, size_t nn, long *v, int *mode) {
  int off = 0;
  char p[512];
  long val;
  unsigned m;
  if (sscanf(line, "%511s %ld %o%n", p, &val, &m, &off) != 3) return 0;
  const char *t = line + off;
  if (*t == '\r') t++;
  if (*t != '\n') return 0;          /* 没有换行 = 残行；还有别的字符 = 垃圾 */
  snprintf(node, nn, "%s", p);
  *v = val;
  *mode = (int)m;
  return 1;
}

/* 三态查询：坏行不能当成"没记过账"，否则 write_journaled 会拿当前值
   （可能已经是模块压过的值）冒充原值重新记账。 */
#define J_BAD     (-1)
#define J_MISSING 0
#define J_FOUND   1

static int journal_lookup(const char *file, const char *node, long *val, int *mode) {
  FILE *f = fopen(file, "r");
  if (!f) {
    /* 只有"不存在"才算没记过账。EACCES/EIO 说明账本可能有、只是读不到，
       这时补记当前值会把模块压过的值当原值。 */
    return (errno == ENOENT) ? J_MISSING : J_BAD;
  }
  char line[512], p[512];
  long v;
  int m;
  int bad = 0, found = 0;
  long fv = 0;
  int fm = 0;
  /* 扫到 EOF：匹配行之后如果有坏行/读错误，这本账同样不可信 */
  while (fgets(line, sizeof line, f)) {
    if (!journal_parse(line, p, sizeof p, &v, &m)) { bad = 1; continue; }
    if (!found && !strcmp(p, node)) { fv = v; fm = m; found = 1; }
  }
  if (ferror(f)) bad = 1;
  if (fclose(f)) bad = 1;
  if (bad) return J_BAD;
  if (found) {
    if (val) *val = fv;
    if (mode) *mode = fm;
    return J_FOUND;
  }
  return J_MISSING;
}

static int journal_has(const char *file, const char *node) {
  FILE *f = fopen(file, "r");
  if (!f) return 0;
  char line[512], p[512];
  long v;
  int m;
  int found = 0;
  while (fgets(line, sizeof line, f)) {
    if (!journal_parse(line, p, sizeof p, &v, &m)) continue;
    if (!strcmp(p, node)) { found = 1; break; }
  }
  fclose(f);
  return found;
}

/* 取 journal 里这个节点记的原始权限；没有返回 -1。 */
static int journal_mode(const char *file, const char *node) {
  FILE *f = fopen(file, "r");
  if (!f) return -1;
  char line[512], p[512];
  long v;
  int m;
  int ret = -1;
  while (fgets(line, sizeof line, f)) {
    /* 和 journal_has 用同一套严格解析：残缺行里的"半个权限"不能被当成 0006 */
    if (!journal_parse(line, p, sizeof p, &v, &m)) continue;
    if (!strcmp(p, node)) { ret = m; break; }
  }
  fclose(f);
  return ret;
}

/* 取 journal 里记的原始值；没记过返回 0。 */
static int journal_value(const char *file, const char *node, long *out) {
  FILE *f = fopen(file, "r");
  if (!f) return 0;
  char line[512], p[512];
  long v;
  int m;
  int ret = 0;
  while (fgets(line, sizeof line, f)) {
    if (!journal_parse(line, p, sizeof p, &v, &m)) continue;
    if (!strcmp(p, node)) { *out = v; ret = 1; break; }
  }
  fclose(f);
  return ret;
}

/* 记账返回 0 成功 / -1 失败。打开、写入、刷盘、关闭任一步失败都算失败——
   之前这些返回值全被丢弃，账本没写进去也照改节点，暂停时就还原不回去了。 */
static int journal_add(const char *file, const char *node, long val, int mode) {
  int existed = (access(file, F_OK) == 0);
  FILE *f = fopen(file, "a");
  if (!f) return -1;
  int ok = 1;
  if (fprintf(f, "%s %ld %o\n", node, val, mode) < 0) ok = 0;
  if (ok && fflush(f)) ok = 0;
  if (ok && fsync(fileno(f))) ok = 0;
  if (fclose(f)) ok = 0;
  /* 第一次建账本时，文件内容 fsync 了但目录项还可能在页缓存里：
     断电后账本"不存在"，原值就丢了。补一次父目录同步。 */
  if (ok && !existed) {
    char dir[512];
    snprintf(dir, sizeof dir, "%s", file);
    char *slash = strrchr(dir, '/');
    if (slash) {
      *slash = 0;
      int dfd = open(dir, O_RDONLY | O_DIRECTORY);
      if (dfd >= 0) {
        if (fsync(dfd)) ok = 0;
        close(dfd);
      } else {
        ok = 0;
      }
    }
  }
  return ok ? 0 : -1;
}

/* 数值节点写入：先记账原值+权限，再写。val<0 表示只记不改 */
static int write_journaled(const char *file, const char *node, long val) {
  if (access(node, F_OK)) return -1;
  int st = journal_lookup(file, node, NULL, NULL);
  if (st == J_BAD) {
    /* 账本里已有无法解析的记录：此刻再记一条会把坏尾粘住，
       而且分不清这条是"没记过"还是"记坏了"。整本保留，本次不写。 */
    log("WARN 账本存在坏记录，跳过写 %s", node);
    return -1;
  }
  if (st == J_MISSING) {
    long orig = read_num(node);
    if (orig < 0) return -1;
    /* 账本没落盘就不要动节点：宁可这次不生效，也不能留下还原不了的改动 */
    if (journal_add(file, node, orig, read_mode(node))) {
      log("WARN 记账失败，跳过写 %s", node);
      return -1;
    }
  }
  if (val < 0) return 0;
  return write_num_perm(node, val);
}

/* 恢复 journal 中所有数值节点；任一失败保留文件，下次启动重试 */
static int journal_restore(const char *file) {
  if (access(file, F_OK)) return 0;
  FILE *f = fopen(file, "r");
  if (!f) return -1;
  char line[512], node[512];
  long val;
  int mode, failed = 0, count = 0, clamped = 0, skipped = 0, bad = 0;
  /* 先还 max/普通节点，最后再还 min：内核要求 min <= max */
  for (int pass = 0; pass < 2; pass++) {
    rewind(f);
    while (fgets(line, sizeof line, f)) {
      /* 坏行（残行/垃圾尾）不能当成"没有这一条"：账本里出现无法解析的记录，
         说明它本身不可信，保留整本账，等人工或下次完整恢复。 */
      if (!journal_parse(line, node, sizeof node, &val, &mode)) { bad = 1; continue; }
      int is_min = strstr(node, "/scaling_min_freq") ||
                   strstr(node, "/min_freq");
      if ((pass == 1) != !!is_min) continue;
      /* 值已经一致就不用写：很多只读节点（/proc/sys/walt/* 等）写会失败，
         但它本来就没被改过，记成"恢复失败"纯属误报。 */
      if (read_num(node) == val) { count++; continue; }
      if (write_num(node, val)) {
        /* 启动早期节点还是 0644（perms_restore 在后面才放开），连 root 也会被
           拒写。先 chmod 0666 再试一次，别把"顺序问题"记成"恢复失败"。 */
        chmod(node, 0666);
        if (write_num(node, val)) {
          /* 没确认恢复就不能删账本：拒写/瞬时 IO 失败/节点暂不存在，
             都可能是以后还能恢复的情况。 */
          failed = 1;
          skipped++;
          count++;
          continue;
        }
      }
      if (read_num(node) != val) {
        /* 平台帽/下限接管时再试一次；仍未达到原值就保留账本，
           等平台放开或节点恢复后下一次启动再试。 */
        write_num(node, val);
        if (read_num(node) != val) {
          failed = 1;
          clamped++;
        }
      }
      count++;
    }
  }
  fclose(f);
  if (bad) {
    log("WARN 账本里有无法解析的记录，整本保留不删");
    failed = 1;
  }
  if (failed) {
    log("WARN 恢复未完成（%d/%d 节点），保留快照下次重试", skipped + clamped, count);
    return -1;
  }
  unlink(file);
  log("已恢复 %d 个节点（跳过 %d / 平台接管 %d）", count, skipped, clamped);
  return 0;
}

/* 只还权限，不动数值。 */
static int perms_restore(void) {
  if (access(PERM_JOURNAL, F_OK)) return 0;
  FILE *f = fopen(PERM_JOURNAL, "r");
  if (!f) return -1;
  char line[512], node[512];
  long val;
  int mode, failed = 0, count = 0;
  while (fgets(line, sizeof line, f)) {
    if (sscanf(line, "%511s %ld %o", node, &val, &mode) != 3) continue;
    /* 节点已经没了也算处理完，不然快照永远删不掉 */
    if (access(node, F_OK)) continue;
    if (chmod(node, (mode_t)mode)) failed = 1;
    else count++;
  }
  fclose(f);
  if (failed) {
    log("WARN 权限收回未完成，保留 perms.saved 下次重试");
    return -1;
  }
  unlink(PERM_JOURNAL);
  if (count) log("已收回 %d 个节点权限", count);
  return 0;
}

/* SoC 芯片代号                                                        */

/* 顺序不能随便换：ro.soc.model 是最准的，但只在部分机型上存在 */

/* 按空格/逗号/制表符切词，取最后一个词并转小写。 */
static void last_word(const char *v, char *out, size_t n) {
  const char *t = v, *tok = NULL, *end = NULL;
  for (;;) {
    while (*t == ' ' || *t == ',' || *t == '\t') t++;
    if (!*t) break;
    tok = t; /* 记词的开头 */
    while (*t && *t != ' ' && *t != ',' && *t != '\t') t++;
    end = t; /* 词尾现在就得记：外层还会把 t 推过尾部分隔符 */
  }
  if (!tok) { snprintf(out, n, ""); return; }
  size_t i = 0;
  for (; tok + i < end && i + 1 < n; i++)
    out[i] = (char)tolower((unsigned char)tok[i]);
  out[i] = 0;
}

static void read_soc_name(char *out, size_t n) {
  static const char *props[] = {"ro.soc.model", "ro.board.platform",
                                "ro.chipname", "ro.product.model"};
  snprintf(out, n, "未知");
  for (size_t i = 0; i < sizeof props / sizeof *props; i++) {
    char v[128], w[128];
    if (__system_property_get(props[i], v) <= 0) continue;
    last_word(v, w, sizeof w);
    if (w[0]) { snprintf(out, n, "%s", w); return; }
  }
}

/* CPU policy 探测与分档                                              */

struct policy {
  char name[32];
  char dir[160];
  long hw_max;
  long hw_min;  /* cpuinfo_min_freq：熄屏态压下限用 */
  long max_owned;   /* 模块自己写下去且回读命中的封顶 */
  long last_seen_max; /* 上一次巡检看到的 max，用来判定外部改动 */
  /* 厂商出厂/原始 scaling_max_freq。普通态和智能模式的百分比都以它为顶 */
  long vendor_max;
  long cap;  /* 封顶值，已吸附到频点 */
  long cat_cap; /* 应用分类上限，0=未命中；只在写入时取更低值 */
  long pct;  /* 意图百分比（已含实时偏移前的策略目标） */
  int  tpct; /* 策略目标：cap 下 = CPU_PCT_*，smart 下 = 状态机给的值 */

  int tier;  /* 用的哪一档：0=BIG 1=MID2 2=MID 3=LITTLE，WebUI 靠它对滑杆 */
  int pol_no; /* policy 号（atoi(name+6)）。反查"某档管哪几颗核"要拿它和
               * core_policy_of(c) 比，后者来自 readlink、不是数组下标
               * 按 hw_max 去重后下标与 policy 号不再相等，须单独保存。 */
  /* 1 = 该簇节点暂不可读（核心离线/热插拔）：巡检跳过、不刷错误日志 */
  int offline;
  /* 最近一次模块写入的意图值和实际回读值。force 升帽前用它判断 */
  long last_cap;
  long last_got;
  /* 上一次"写下去没生效"的目标与回读值。内核实际下限可能比 */
  long unreach_cap;
  long unreach_got;
  long unreach_at;
  /* 平台帽（学到）：往高处写被夹回来时记下回读值。厂商 perf HAL /
     msm_performance / 温控会在策略层限制 max，模块写 sysfs 会被夹回来，
     反复硬写只会刷"写入未生效"。学到后按 vcap_at 阶梯重探。 */
  long vcap;
  long vcap_at;
  int  vcap_fails;
  /* 精简日志：上一次打过的「档位/意图/封顶」，一样就不重复打 */
  long log_cap;
  int  log_eff;
  /* 智能模型给该簇算出的下限（Hz，0 = 不用模型） */
  long fsm_min_hz;
  /* 第二道锁（PPM/MSM）：用哪条后端、PPM cluster 号、最后写入值和连续失败数。 */
  int be;          /* CAP_BE_SYSFS / CAP_BE_PPM / CAP_BE_MSM */
  int ppm_idx;     /* PPM cluster 号，-1 = 不使用 */
  long be_last;    /* 最后写入后端的值；0 = 还没有写过 */
  int be_fail;     /* 连续写失败次数，达到阈值就停用该簇后端 */
};

static long cap_with_cat(const struct policy *p, long want);
static int clampi(int v, int lo, int hi, int dflt);

static int policy_index(const char *dir) {
  const char *s = strrchr(dir, '/');
  s = s ? s + 1 : dir;
  if (strncmp(s, "policy", 6)) return 999;
  return atoi(s + 6);
}

/* 百分比按硬件最高频算，再把结果压回厂商原始上限以内。 */
static long cap_from_pct(const struct policy *p, int pct) {
  long want = p->hw_max * pct / 100;
  if (p->vendor_max > 0 && want > p->vendor_max) want = p->vendor_max;
  return want;
}

/* 交还系统时写回的厂商上限；没有记录才退回硬件最高频。 */
static long cap_base(const struct policy *p) {
  if (p->vendor_max > 0 && p->vendor_max < p->hw_max) return p->vendor_max;
  return p->hw_max;
}

/* 厂商上限的高水位：只升不降。
 *
 * 为什么不能直接采信 scaling_max_freq：ColorOS 会按瞬时场景（省电模式、
 * 温控预判、后台切换）把这个节点临时压低，采信一次就把"厂商上限"永久
 * 记成那个低值，之后所有百分比都按它算，封顶再也回不来。
 * 瞬时压低一定比真实上限低，所以取"历史最大观测值"就不会被污染；
 * 厂商真的放宽上限时，高水位也会跟着涨。
 * 落盘在 run/vendor_max，重启后接着用，避免每次开机重新赌一次采样时机。 */
#define VMAX_FILE RUN_DIR "/vendor_max"

static long vmax_load(const char *name) {
  FILE *f = fopen(VMAX_FILE, "r");
  if (!f) return 0;
  char n[64];
  long v;
  long got = 0;
  while (fscanf(f, "%63s %ld", n, &v) == 2)
    if (!strcmp(n, name) && v > 0) got = v;
  fclose(f);
  return got;
}

static void vmax_save(const char *name, long v) {
  char tmp[280];
  snprintf(tmp, sizeof tmp, "%s.tmp", VMAX_FILE);
  FILE *out = fopen(tmp, "w");
  if (!out) return;
  FILE *in = fopen(VMAX_FILE, "r");
  if (in) {
    char n[64];
    long x;
    while (fscanf(in, "%63s %ld", n, &x) == 2)
      if (strcmp(n, name)) fprintf(out, "%s %ld\n", n, x);
    fclose(in);
  }
  if (v > 0) fprintf(out, "%s %ld\n", name, v);
  fclose(out);
  rename(tmp, VMAX_FILE);
}

/* 观测到一次 scaling_max_freq：只往上抬，不往下改。 */
static void vendor_max_observe(struct policy *p, long cur) {
  if (cur <= 0) return;
  if (p->hw_max > 0 && cur > p->hw_max) cur = p->hw_max;
  if (cur <= p->vendor_max) return;
  /* 一次性跳变太多也无所谓：高水位只会往上，最坏是记成硬件上限 */
  p->vendor_max = cur;
  vmax_save(p->name, cur);
}

static void policy_vendor_max_init(struct policy *p) {
  char path[256];
  snprintf(path, sizeof path, "%s/scaling_max_freq", p->dir);
  long v = 0;
  long persisted = vmax_load(p->name);
  long cur = read_num(path);
  long jv = 0;
  if (journal_value(NODES_JOURNAL, path, &jv) && jv > 0 && jv > v) v = jv;
  if (cur > v) v = cur;
  if (persisted > v) v = persisted;

  p->vendor_max = v;
  if (p->vendor_max <= 0) p->vendor_max = p->hw_max;
  if (p->hw_max > 0 && p->vendor_max > p->hw_max) p->vendor_max = p->hw_max;

  /* 从来没有可信样本（全新安装、或账本丢了）：按硬件上限起步，
     之后由 vendor_max_observe 逐步收敛到真实上限。 */
  if (p->hw_max > 0 && p->vendor_max * 4 < p->hw_max * 3) {
    log("%s 厂商上限样本不可信（%ld，硬件 %ld），先按硬件上限，随后按高水位收敛",
        p->name, p->vendor_max, p->hw_max);
    p->vendor_max = p->hw_max;
  }
}

/* 从频点表文本里挑出 <= want 的最高频点。 */
/* 只返回真实频点；没有 <= want 的候选就返回 0。给 snap_freq 合并 */
static long snap_best_from_list(const char *list, long want) {
  char b[4096];
  snprintf(b, sizeof b, "%s", list);
  long best = 0;
  char *save = NULL;
  for (char *t = strtok_r(b, " \t\n", &save); t; t = strtok_r(NULL, " \t\n", &save)) {
    if (!isdigit((unsigned char)*t)) continue;
    long f = strtol(t, NULL, 10);
    if (f > 0 && f <= want && f > best) best = f;
  }
  return best;
}

/* 兼容旧自检：没有候选时保留原值。snap_freq 自己用 snap_best_from_list。 */
static long __attribute__((unused)) snap_from_list(const char *list, long want) {
  long v = snap_best_from_list(list, want);
  return v > 0 ? v : want;
}

/* snap_freq 最后一次是否"没命中频点表"。
   没命中时它返回的是按百分比算出来的值，不是真实 OPP——这种值不能往节点里写，
   否则等于在猜频点（空表、表里没有低于目标的档位时都会发生）。 */
static int g_snap_miss;

/* 把期望值吸附到 <= 它的最高可用频点：封顶语义要求实际永远不超过意图。 */
/* 取最接近 want 的真实 OPP（距离一样时取更低的一档）。
   封顶用这个而不是"向下吸附"：45% × 4.32GHz = 1944，向下会掉到 1689，
   而 1958 只差 14MHz——V2.0 就是按最近的给，用户看到的就是 1958。 */
static long snap_freq_near(const struct policy *p, long want) {
  if (want <= 0) return 0;
  if (p->hw_max > 0 && want >= p->hw_max) return p->hw_max;
  char b[4096], path[224];
  long best = 0, bestd = 0;
  for (int pass = 0; pass < 2; pass++) {
    snprintf(path, sizeof path, "%s/scaling_%sfrequencies", p->dir,
             pass == 0 ? "available_" : "boost_");
    if (read_file(path, b, sizeof b)) continue;
    char *save = NULL;
    for (char *t = strtok_r(b, " \t\n", &save); t; t = strtok_r(NULL, " \t\n", &save)) {
      if (!isdigit((unsigned char)*t)) continue;
      long f = strtol(t, NULL, 10);
      if (f <= 0) continue;
      long d = f > want ? f - want : want - f;
      if (best == 0 || d < bestd || (d == bestd && f < best)) { best = f; bestd = d; }
    }
  }
  return best > 0 ? best : want;
}

static long snap_freq(const struct policy *p, long want) {
  g_snap_miss = 0;
  if (p->hw_max > 0 && want >= p->hw_max) return p->hw_max;
  char b[4096], path[224];
  long best = 0;
  snprintf(path, sizeof path, "%s/scaling_available_frequencies", p->dir);
  if (!read_file(path, b, sizeof b)) best = snap_best_from_list(b, want);
  snprintf(path, sizeof path, "%s/scaling_boost_frequencies", p->dir);
  if (!read_file(path, b, sizeof b)) {
    long v = snap_best_from_list(b, want);
    if (v > best) best = v;
  }
  if (best <= 0) {
    /* 两张表都没读到、或没有 <= want 的档位：标记未命中，交给写入边界决定 */
    g_snap_miss = 1;
    return want;
  }
  return best;
}

/* 逐个目标取"是否命中真实 OPP"。g_snap_miss 是单值全局，
   一个表达式里连续两次 snap 会互相覆盖，所以边界处一律用这个包装。 */
static long snap_freq_chk(const struct policy *p, long want, int *ok) {
  int saved = g_snap_miss;
  long v = snap_freq(p, want);
  if (ok) *ok = !g_snap_miss;
  g_snap_miss = saved;      /* 不把本次结果留给后面的调用者 */
  return v;
}

/* M 簇封顶下限：只作用于最低频档（2 簇机的 LITTLE/M 簇）。 */
static long cap_floor_m_for(const struct policy *p) {
  if (cfg.cap_floor_m <= 0 || (p->tier & 3) != 3) return 0;
  long f = cfg.cap_floor_m;
  if (p->hw_max > 0 && f > p->hw_max) f = p->hw_max;
  return f;
}

/* 一个频率值是否落在本簇真实可用区间内。scaling_max_freq 读回被驱动/厂商
   塞进垃圾值（日志里出现过 5.4e18、5.49e11 这种量级）时，绝不能当成"平台帽"
   再拿去写或锁存，否则整簇会被钉死在某个值上。 */
static int freq_sane(const struct policy *p, long v) {
  if (v <= 0) return 0;
  if (p->hw_min > 0 && v < p->hw_min) return 0;
  if (p->hw_max > 0 && v > p->hw_max) return 0;
  return 1;
}

static long cap_floor_apply(const struct policy *p, long cap) {
  long f = cap_floor_m_for(p);
  return (f > 0 && cap < f) ? f : cap;
}

/* 窗口守护：下限不能贴着封顶。
 *
 * min == max 时 governor 没有任何下降空间，空载也只能跑在那个频点上，用户
 * 看到的就是"CPU 空转"；更糟的是这时温控/自适应想把封顶压下来也压不动：
 * 旧代码遇到"封顶目标 < 当前下限"直接把封顶抬回下限，封顶等于失效。
 *
 * 冲突时一律让下限让路：落到"封顶往下 N 个频点"（MIN_WINDOW_STEPS，默认 3）。
 * 封顶离硬件最低不足 N 档时落到硬件最低，那种情况下"落最低"和"落几档"
 * 是同一件事，没必要把频率锁在半空中。
 */

/* 频点表里严格小于 from 的第 gap 个频点（1 = 紧邻下一档）。
 * 返回 >0 = 该频点；0 = 表里没有那么多档；-1 = 频点表读不到（别乱压）。 */
static long freq_gap_down(const struct policy *p, long from, int gap) {
  char b[4096], path[224];
  long v[96];
  int n = 0;
  if (gap < 1 || from <= 0) return 0;
  snprintf(path, sizeof path, "%s/scaling_available_frequencies", p->dir);
  if (read_file(path, b, sizeof b)) return -1;
  char *save = NULL;
  for (char *t = strtok_r(b, " \t\n", &save); t; t = strtok_r(NULL, " \t\n", &save)) {
    if (!isdigit((unsigned char)*t)) continue;
    long f = strtol(t, NULL, 10);
    if (f <= 0 || f >= from) continue;
    int dup = 0;
    for (int i = 0; i < n; i++)
      if (v[i] == f) { dup = 1; break; }
    if (!dup && n < (int)(sizeof v / sizeof v[0])) v[n++] = f;
  }
  /* 频点表一般已经是降序，这里仍排一次，防止厂商表乱序 */
  for (int i = 1; i < n; i++) {
    long x = v[i];
    int j = i - 1;
    while (j >= 0 && v[j] < x) { v[j + 1] = v[j]; j--; }
    v[j + 1] = x;
  }
  if (gap > n) return 0;
  return v[gap - 1];
}

/* 封顶 cap 时下限允许的最高值（0 = 不限制）。 */
static long window_floor(const struct policy *p, long cap) {
  if (cfg.min_window <= 0 || cap <= 0 || p->hw_min <= 0) return 0;
  long f = freq_gap_down(p, cap, cfg.min_window);
  if (f < 0) return 0;           /* 频点表读不到：不干预，免得把下限压到最低 */
  if (f == 0) return p->hw_min;  /* 封顶已贴着底部：落最低，锁在半空中更糟 */
  if (f < p->hw_min) f = p->hw_min;
  if (f >= cap) f = p->hw_min;
  return f;
}

/* 收集全部 policy 目录，不去重，并记下 policy 号。 */
/* 芯片适配覆盖（override.conf） */
#define OVR_FILE SF_DATADIR "/override.conf"

static char ovr_dir[MAX_POLICY][224];
static long ovr_hw[MAX_POLICY];
static int ovr_n;
static char ovr_gpu_max[256], ovr_gpu_min[256], ovr_gpu_freqs[512];

static void ovr_load(void) {
  FILE *f = fopen(OVR_FILE, "r");
  if (!f) return;
  char line[800];
  while (fgets(line, sizeof line, f)) {
    if (!strncmp(line, "cpu-dir ", 8)) {
      if (ovr_n >= MAX_POLICY) continue;
      long hw = 0;
      if (sscanf(line + 8, "%223s %ld", ovr_dir[ovr_n], &hw) == 2 && hw > 0 &&
          !access(ovr_dir[ovr_n], F_OK)) {
        ovr_hw[ovr_n] = hw;
        ovr_n++;
      }
    } else if (!strncmp(line, "gpu-max ", 8)) {
      sscanf(line + 8, "%255[^\r\n]", ovr_gpu_max);
    } else if (!strncmp(line, "gpu-min ", 8)) {
      sscanf(line + 8, "%255[^\r\n]", ovr_gpu_min);
    } else if (!strncmp(line, "gpu-freqs ", 10)) {
      sscanf(line + 10, "%511[^\r\n]", ovr_gpu_freqs);
    }
  }
  fclose(f);
}

/* 自动探测一个 policy 都没拿到时的兜底。 */
static int ovr_policies(struct policy *out) {
  int n = 0;
  for (int i = 0; i < ovr_n && n < MAX_POLICY; i++) {
    char cut[240], path[256];
    const char *base = strrchr(ovr_dir[i], '/');
    base = base ? base + 1 : ovr_dir[i];
    /* 逐核目录（…/cpu0/cpufreq）的末段每条都一样，直接拿来当名字 */
    if (!strcmp(base, "cpufreq")) {
      size_t len = (size_t)(base - 1 - ovr_dir[i]);   /* 去掉末段，留 …/cpu0 */
      if (base == ovr_dir[i] || len >= sizeof cut) len = 0;
      snprintf(cut, sizeof cut, "%.*s", (int)len, ovr_dir[i]);
      const char *p2 = strrchr(cut, '/');
      base = p2 ? p2 + 1 : cut;
    }
    snprintf(out[n].dir, sizeof out[n].dir, "%s", ovr_dir[i]);
    snprintf(out[n].name, sizeof out[n].name, "%s", base);
    out[n].pol_no = policy_index(out[n].dir);
    snprintf(path, sizeof path, "%s/cpuinfo_max_freq", out[n].dir);
    out[n].hw_max = read_num(path);
    if (out[n].hw_max <= 0) out[n].hw_max = ovr_hw[i];
    snprintf(path, sizeof path, "%s/cpuinfo_min_freq", out[n].dir);
    out[n].hw_min = read_num(path);
    if (out[n].hw_max > 0) {
      policy_vendor_max_init(&out[n]);
      n++;
    }
  }
  return n;
}

static int detect_policies_raw(struct policy *out) {
  DIR *d = opendir(CPUFREQ);
  if (!d) return 0;
  char path[256];
  int n = 0;
  struct dirent *e;
  while ((e = readdir(d)) && n < MAX_POLICY) {
    if (strncmp(e->d_name, "policy", 6)) continue;
    snprintf(out[n].dir, sizeof out[n].dir, "%s/%s", CPUFREQ, e->d_name);
    snprintf(out[n].name, sizeof out[n].name, "%s", e->d_name);
    /* policy 号直接从目录名取，别用数组下标：下标会随目录顺序变 */
    out[n].pol_no = atoi(e->d_name + 6);
    snprintf(path, sizeof path, "%s/cpuinfo_max_freq", out[n].dir);
    out[n].hw_max = read_num(path);
    snprintf(path, sizeof path, "%s/cpuinfo_min_freq", out[n].dir);
    out[n].hw_min = read_num(path);
    if (out[n].hw_max > 0) {
      policy_vendor_max_init(&out[n]);
      n++;
    }
  }
  closedir(d);
  /* 按 policy 号升序，让同样的机器每次导出顺序一致 */
  for (int i = 1; i < n; i++) {
    struct policy key = out[i];
    int j = i - 1;
    while (j >= 0 && policy_index(out[j].dir) > policy_index(key.dir)) {
      out[j + 1] = out[j];
      j--;
    }
    out[j + 1] = key;
  }
  return n;
}

/* 不能用 hw_max 去重来省事：同频但独立的 policy（例如部分 4+4 机型的 */
static int detect_policies(struct policy *out) {
  struct policy tmp[MAX_POLICY];
  int n = detect_policies_raw(tmp);
  if (!n) n = ovr_policies(tmp);   /* 一个都没探测到时才用适配覆盖 */
  for (int i = 0; i < n; i++) out[i] = tmp[i];
  return n;
}

/* 簇阶梯：把全部 policy 的硬件上限去重后升序排好，m 是"不同上限的档数"。 */
static int build_ladder(const struct policy *p, int n, long *ladder) {
  int m = 0;
  for (int i = 0; i < n; i++) {
    int seen = 0;
    for (int j = 0; j < m; j++)
      if (ladder[j] == p[i].hw_max) seen = 1;
    if (!seen) ladder[m++] = p[i].hw_max;
  }
  for (int i = 1; i < m; i++) {
    long k = ladder[i];
    int j = i - 1;
    while (j >= 0 && ladder[j] > k) {
      ladder[j + 1] = ladder[j];
      j--;
    }
    ladder[j + 1] = k;
  }
  return m;
}

/* 某个硬件上限属于哪一档，返回 0=BIG 1=MID2 2=MID 3=LITTLE（= tierkey）。 */
static int tier_key_of(const long *ladder, int m, long hw_max) {
  int tier = 0;
  for (int j = 0; j < m; j++)
    if (ladder[j] == hw_max) tier = j;
  if (m <= 1) return 0;
  if (tier == m - 1) return 0;
  if (tier == 0) return 3;
  if (m >= 4 && tier == m - 2) return 1;
  return 2;
}

/* 离线大核的 policy 会从 sysfs 消失；拓扑缓存保住分档，不让小核顶成 BIG。 */
#define TOPO_FILE RUN_DIR "/topology.saved"
struct topo_entry {
  int cpu, pol, tier;
  long hw_max, hw_min;
};

static int topo_load(struct topo_entry *out, int max, int *ntier) {
  FILE *f = fopen(TOPO_FILE, "r");
  if (!f) return 0;
  int n = 0;
  char line[192];
  while (fgets(line, sizeof line, f)) {
    int cpu, pol, tier;
    long hwmax, hwmin;
    if (sscanf(line, "c %d %d %d %ld %ld", &cpu, &pol, &tier, &hwmax, &hwmin) != 5)
      continue;
    if (cpu < 0 || cpu >= MAX_CORES || n >= max) continue;
    out[n].cpu = cpu;
    out[n].pol = pol;
    out[n].tier = tier;
    out[n].hw_max = hwmax;
    out[n].hw_min = hwmin;
    n++;
  }
  fclose(f);
  if (ntier) {
    int used[4] = {0, 0, 0, 0};
    for (int i = 0; i < n; i++)
      if (out[i].tier >= 0 && out[i].tier < 4) used[out[i].tier] = 1;
    *ntier = used[0] + used[1] + used[2] + used[3];
  }
  return n;
}

static int topo_collect(struct topo_entry *out, int max, int *ntier) {
  struct policy all[MAX_POLICY];
  int na = detect_policies_raw(all);
  long ladder[MAX_POLICY];
  int m = na > 0 ? build_ladder(all, na, ladder) : 0;
  int n = 0;
  for (int c = 0; c < MAX_CORES && n < max; c++) {
    if (!core_exists(c)) continue;
    int pol = core_policy_of(c);
    if (pol < 0) continue;
    for (int i = 0; i < na; i++) {
      if (all[i].pol_no != pol) continue;
      out[n].cpu = c;
      out[n].pol = pol;
      out[n].tier = tier_key_of(ladder, m, all[i].hw_max);
      out[n].hw_max = all[i].hw_max;
      out[n].hw_min = all[i].hw_min;
      n++;
      break;
    }
  }
  if (ntier) {
    int used[4] = {0, 0, 0, 0};
    for (int i = 0; i < n; i++) used[out[i].tier & 3] = 1;
    *ntier = used[0] + used[1] + used[2] + used[3];
  }
  return n;
}

static void topology_save(void) {
  struct topo_entry old[MAX_CORES], live[MAX_CORES];
  int on = topo_load(old, MAX_CORES, NULL);
  int nn = topo_collect(live, MAX_CORES, NULL);
  if (nn <= 0) return;
  /* 上一次拓扑更完整（例如异常退出时大核还没拉回）就不要覆盖。 */
  if (on > 0 && nn < on) return;
  char tmp[256];
  snprintf(tmp, sizeof tmp, "%s.new", TOPO_FILE);
  FILE *f = fopen(tmp, "w");
  if (!f) return;
  for (int i = 0; i < nn; i++)
    fprintf(f, "c %d %d %d %ld %ld\n", live[i].cpu, live[i].pol,
            live[i].tier, live[i].hw_max, live[i].hw_min);
  fflush(f);
  fsync(fileno(f));
  fclose(f);
  if (rename(tmp, TOPO_FILE)) unlink(tmp);
}

/* 智能模式：负载状态机 */
/* 各档占"用户天花板"的比例：重载用满，其余依次收紧。 */
enum {
  SMART_DEEP_IDLE = 0, SMART_LIGHT_IDLE, SMART_MODERATE,
  SMART_HEAVY, SMART_SUSTAINED, SMART_GAMING, SMART_STATE_COUNT
};

static const int kSmartTickSec = 2;
static const int kSmartUpWindow = 2;
static const int kSmartDownWindow = 5;
static const int kSmartPairWindow = 3;
static const int kSmartWarmupTicks = 23;
static const int kSmartThermalHoldTicks = 90;
static const int kSmartDwellHeavy = 4;
static const int kSmartDwellGaming = 13;
static const int kSmartDwellSustained = 12;

static const int kSmartFrac[SMART_STATE_COUNT] = {
  45, 65, 85, 100, 80, 100,
};
static const int kSmartFracM2Low[SMART_STATE_COUNT] = { 55, 75, 90, 100, 85, 100 };
static const int kSmartFracM2Big[SMART_STATE_COUNT] = { 40, 60, 80, 100, 70, 100 };
/* 状态 GPU 天花板：只和现有全局/分类/应用 GPU 取更低，不抬帽。 */
static const int kSmartGpuPct[SMART_STATE_COUNT] = { 40, 45, 60, 85, 80, 100 };
static int g_fsm_psi = -1, g_fsm_skin = -1, g_fsm_adpf = -1;

/* ── 智能模式学习：ASB Smart 的完整移植（12 桶 × 6 时段 / 置信度 / 衰减 / 覆盖）
 *
 * 对照 kin-daemon AutoMode.hpp（alphaFor / beginSession / commitSession /
 * confOf / decayX100 / resolveBucket）与 ASB asb_smart.h：
 *   · bucket = daypart*2 + is_weekend（12 个），daypart 0..5 = 睡/醒/上午/白天/傍晚/深夜
 *   · 学习值 alphaRaw 不钳在 0..1000（证据可以继续累积），生效值 = 500 + (raw-500)*effScale/1000
 *   · 置信度 conf = obs/800 × 衰减，obs += 时长权×信任权/100（97% 滑窗，上限 4000）
 *   · 衰减：7 天内 100%，7→37 天线性到 30%，超过 37 天 0
 *   · 分级回退：EXACT → 反周末同时段 → 弱 EXACT → 同时段类 → 全局 → 中性 500
 *   · 覆盖层（只上抬）：夜间息屏 900 / 低电 800 / 热否决 700（warm..veto 线性 +150）
 *   · 方向信号（dt）：极热 +80 / 热 +40 / 掉电 +30 / 持续重载 +20 / 热否决 +100 / 干净凉快 -60
 */
#define LRN_BUCKETS      12
#define LRN_OBS_FULL     800     /* 置信度满值（=8 个等效会话） */
#define LRN_OBS_CAP      4000
#define LRN_CONF_LOW     350
#define LRN_CONF_HIGH    650
#define LRN_NIGHT_ALPHA  900
#define LRN_VETO_ALPHA   700
#define LRN_LOWBAT_ALPHA 800
#define LRN_DRAIN_MIN    600     /* 掉电判定要求亮屏 ≥600s */
#define LRN_DRAIN_MA     1200
static int g_lrn_warm = 45, g_lrn_cool = 55, g_lrn_hot = 70, g_lrn_vhot = 80, g_lrn_veto = 60;
#define LRN_COOL_TEMP    g_lrn_cool
#define LRN_HOT_TEMP     g_lrn_hot
#define LRN_VHOT_TEMP    g_lrn_vhot
#define LRN_WARM_TEMP    g_lrn_warm
#define LRN_VETO_TEMP    g_lrn_veto
#define LRN_WARM_RAMP    150
#define LRN_LOWBAT_PCT   20
#define LRN_EXPLORE_PCT  4
#define LRN_EXPLORE_OFF  60
#define LRN_REWARD_STEP  8
#define LRN_MAD_SCALE    60
#define LRN_OBS_RETAIN   97
#define LRN_NIGHT_START  23
#define LRN_NIGHT_END    6
#define LRN_FILE         RUN_DIR "/smart_learn.conf"

enum { LRN_TW_DIRTY = 0, LRN_TW_NOISY = 15, LRN_TW_PARTIAL = 40, LRN_TW_CLEAN = 100 };

static struct {
  int   loaded;
  int   alpha[LRN_BUCKETS];    /* alphaRaw：可越界累积 */
  int   obs[LRN_BUCKETS];      /* eff_obs ×100 */
  long  last[LRN_BUCKETS];     /* 最后学习时间（epoch 秒） */
  int   dmean[LRN_BUCKETS];    /* dt 均值 ×100 */
  int   dmad[LRN_BUCKETS];     /* dt 平均绝对偏差 ×100 */
  int   dn[LRN_BUCKETS];       /* 样本数 */
  int   base_ma[LRN_BUCKETS];  /* 该桶会话均流基线（mA，-1 = 未建立） */
} g_lrn;

/* 一个亮屏会话 */
static struct {
  int  active;
  int  bucket;
  int  batt_start;
  int  td_max;          /* 决策温（皮肤优先）峰值 */
  int  skin_max;        /* 皮肤温峰值（-1 = 无传感器） */
  int  ticks;
  int  heavy_ticks;
  int  thermal_hit;
  int  charged;
  long cur_sum;
  int  cur_n;
  int  expl_dir;
  int  expl_off;
  long start_sec;
} g_ls;

static int lrn_daypart(int hour) {
  if (hour < 6) return 0;
  if (hour < 9) return 1;
  if (hour < 12) return 2;
  if (hour < 17) return 3;
  if (hour < 21) return 4;
  return 5;
}

static int lrn_bucket(int dp, int weekend) { return dp * 2 + (weekend ? 1 : 0); }
static int lrn_dp_of(int bucket) { return bucket / 2; }

static int lrn_class(int dp) {
  if (dp == 0 || dp == 5) return 0;          /* 夜 */
  if (dp >= 1 && dp <= 3) return 1;          /* 日 */
  return 2;                                  /* 傍晚 */
}

/* 7 天内 100%，7→37 天线性到 30%，超过 37 天 0（与 ASB 端点一致） */
static int lrn_decay_x100(long last) {
  if (last <= 0) return 100;
  long now = (long)time(NULL);
  if (now <= last) return 100;
  long days = (now - last) / 86400;
  if (days < 7) return 100;
  if (days > 37) return 0;
  return 100 - (int)((70 * (days - 7)) / 30);
}

static int lrn_consistency(int i) {
  int mad = (g_lrn.dmad[i] > 0) ? g_lrn.dmad[i] / 100 : 0;
  return (int)(1000L * LRN_MAD_SCALE / (LRN_MAD_SCALE + mad));
}

static int lrn_conf(int i) {
  if (i < 0 || i >= LRN_BUCKETS || g_lrn.obs[i] <= 0) return 0;
  long ratio = (long)g_lrn.obs[i] * 1000 / LRN_OBS_FULL;
  if (ratio > 1000) ratio = 1000;
  long conf = ratio * lrn_decay_x100(g_lrn.last[i]) / 100;
  if (g_lrn.dn[i] >= 3) conf = conf * lrn_consistency(i) / 1000;
  return conf > 1000 ? 1000 : (int)conf;
}

/* EXACT → 反周末同时段 → 弱 EXACT → 同时段类 → 全局 → -1（中性 500） */
static int lrn_resolve(int bucket) {
  int cx = lrn_conf(bucket);
  if (cx >= LRN_CONF_LOW) return bucket;
  int alt = bucket ^ 1;
  int ca = lrn_conf(alt);
  if (ca >= LRN_CONF_LOW && ca > cx) return alt;
  if (cx > 0 && cx >= ca) return bucket;
  int cls = lrn_class(lrn_dp_of(bucket));
  int best = -1, bestc = -1;
  for (int i = 0; i < LRN_BUCKETS; i++) {
    if (lrn_class(lrn_dp_of(i)) != cls) continue;
    int c = lrn_conf(i);
    if (c > bestc) { bestc = c; best = i; }
  }
  if (best >= 0 && bestc >= LRN_CONF_LOW) return best;
  best = -1;
  bestc = -1;
  for (int i = 0; i < LRN_BUCKETS; i++) {
    int c = lrn_conf(i);
    if (c > bestc) { bestc = c; best = i; }
  }
  if (best >= 0 && bestc >= LRN_CONF_LOW) return best;
  return -1;
}

static void lrn_load(void) {
  if (g_lrn.loaded) return;
  g_lrn.loaded = 1;
  for (int i = 0; i < LRN_BUCKETS; i++) {
    g_lrn.alpha[i] = 500;
    g_lrn.base_ma[i] = -1;
  }
  FILE *f = fopen(LRN_FILE, "r");
  if (!f) return;
  int b, a, o, n, m, md, base;
  long last;
  while (fscanf(f, "%d %d %d %ld %d %d %d %d", &b, &a, &o, &last, &m, &md, &n, &base) == 8) {
    if (b < 0 || b >= LRN_BUCKETS) continue;
    g_lrn.alpha[b] = a;
    g_lrn.obs[b] = o;
    g_lrn.last[b] = last;
    g_lrn.dmean[b] = m;
    g_lrn.dmad[b] = md;
    g_lrn.dn[b] = n;
    g_lrn.base_ma[b] = base;
  }
  fclose(f);
}

static void lrn_save(void) {
  FILE *f = fopen(LRN_FILE, "w");
  if (!f) return;
  for (int i = 0; i < LRN_BUCKETS; i++)
    fprintf(f, "%d %d %d %ld %d %d %d %d\n", i, g_lrn.alpha[i], g_lrn.obs[i],
            g_lrn.last[i], g_lrn.dmean[i], g_lrn.dmad[i], g_lrn.dn[i], g_lrn.base_ma[i]);
  fclose(f);
}

/* ── 低电策略（ASB BatteryPolicy）：≤batt_low 闩住，≥40% 或充电才解除 ── */
static int g_lowbat_on;
static void batt_policy_update(int pct, int charging) {
  if (charging) { g_lowbat_on = 0; return; }
  if (pct < 0 || pct > 100) return;
  if (!g_lowbat_on) {
    if (pct <= cfg.ad.batt_low) g_lowbat_on = 1;
  } else if (pct >= 40) {
    g_lowbat_on = 0;
  }
}
static int batt_alpha_floor(int pct, int charging) {
  if (!g_lowbat_on || charging) return 0;
  if (pct >= 0 && cfg.ad.batt_crit > 0 && pct <= cfg.ad.batt_crit) return 900;
  return 800;
}

/* ── 充电感知（ASB charge aware）：护温 / 满速充 / 去省电延迟 ── */
static int batt_temp_dc(void) {
  char b[32];
  if (read_file("/sys/class/power_supply/battery/temp", b, sizeof b)) return -1;
  return atoi(b);
}
static int batt_power_w(int ma) {
  char b[32];
  if (ma <= 0 || read_file("/sys/class/power_supply/battery/voltage_now", b, sizeof b)) return 0;
  long uv = atol(b);
  if (uv <= 0) return 0;
  return (int)(((long long)ma * uv) / 1000000000LL);
}
static int charge_aware_alpha(int a, int charging, int screen_on, int dc, int w,
                              int night_ov, int lowbat_ov, int veto) {
  if (!charging || dc <= 0) return a;
  int warn = 390;
  if (w >= 33) warn -= 10;                 /* 超快充：偏热阈值下调 1℃ */
  if (dc >= 415) return a > 800 ? a : 800; /* 电池烫：护温 */
  if (!screen_on) return a > 850 ? a : 850;/* 息屏：满速充 */
  if (dc < warn && !night_ov && !lowbat_ov && !veto)
    return a < 450 ? a : 450;              /* 亮屏+凉：朝均衡，去掉省电延迟 */
  return a;
}

/* ── 夜间时段自学（ASB asb_governor.c night_window）──
   学你实际的入睡/起床分钟数（EWMA 1/4，跨零点环绕），满 3 晚后替换固定 23–6 窗口。
   入睡：傍晚(19:00–05:00)息屏持续 ≥1h；起床：累计黑屏 ≥3h 后亮屏，且亮屏撑过 10 分钟
   （防半夜瞄一眼），落在 04:00–14:00 才认。窗口 = [入睡-15min, 起床-20min)。 */
#define NIGHT_ONSET_HOLD_S  3600
#define NIGHT_MIN_SLEEP_S   10800
#define NIGHT_MIN_SAMPLES   3
#define NIGHT_MARGIN_PRE    15
#define NIGHT_MARGIN_POST   20
#define NIGHT_WAKE_CONFIRM_S 600
#define NIGHT_FILE          RUN_DIR "/night_window.conf"

static int  g_nt_prev = -1;
static int  g_nt_sleep = -1, g_nt_wake = -1, g_nt_samples;
static int  g_nt_onset_done;
static int  g_nt_off_min = -1, g_nt_pend_wake = -1;
static long g_nt_off_since, g_nt_dark_acc, g_nt_pend_ts;
static int  g_nt_loaded;

static int minute_of_day(long now) {
  time_t t = (time_t)now;
  struct tm lt;
  if (!localtime_r(&t, &lt)) return -1;
  return lt.tm_hour * 60 + lt.tm_min;
}

static int min_in_window(int m, int from, int to) {
  if (m < 0) return 0;
  return (from > to) ? (m >= from || m < to) : (m >= from && m < to);
}

/* 跨零点环绕的 EWMA：1/4 步长 */
static void night_ewma(int *cur, int sample) {
  if (*cur < 0) { *cur = sample; return; }
  int d = ((sample - *cur) % 1440 + 1440) % 1440;
  if (d > 720) d -= 1440;
  *cur = ((*cur + (d * 1) / 4) + 1440) % 1440;
}

static void night_load(void) {
  if (g_nt_loaded) return;
  g_nt_loaded = 1;
  FILE *f = fopen(NIGHT_FILE, "r");
  if (!f) return;
  char line[64];
  int v;
  while (fgets(line, sizeof line, f)) {
    if (sscanf(line, "sleep_min=%d", &v) == 1 && v >= -1 && v < 1440) g_nt_sleep = v;
    else if (sscanf(line, "wake_min=%d", &v) == 1 && v >= -1 && v < 1440) g_nt_wake = v;
    else if (sscanf(line, "samples=%d", &v) == 1 && v >= 0 && v <= 100000) g_nt_samples = v;
  }
  fclose(f);
}

static void night_save(void) {
  FILE *f = fopen(NIGHT_FILE, "w");
  if (!f) return;
  fprintf(f, "sleep_min=%d\nwake_min=%d\nsamples=%d\n", g_nt_sleep, g_nt_wake, g_nt_samples);
  fclose(f);
}

static int night_ready(void) {
  return g_nt_samples >= NIGHT_MIN_SAMPLES && g_nt_sleep >= 0 && g_nt_wake >= 0;
}

static int night_active(long now) {
  int m = minute_of_day(now);
  if (m < 0) return 0;
  /* 用户配置的夜间窗口优先（QUIET_NIGHT_START/END），起止相同视为关闭 */
  if (cfg.night_start != cfg.night_end) {
    int from = (cfg.night_start * 60) % 1440;
    int to = (cfg.night_end * 60) % 1440;
    return min_in_window(m, from, to);
  }
  if (!night_ready()) return 0;
  int from = (g_nt_sleep - NIGHT_MARGIN_PRE + 1440) % 1440;
  int to = (g_nt_wake - NIGHT_MARGIN_POST + 1440) % 1440;
  return min_in_window(m, from, to);
}

/* 每拍观测屏幕状态；screen_on = 1/0，now = wall clock 秒 */
static void night_tick(int screen_on, long now) {
  night_load();
  int on = screen_on ? 1 : 0;
  if (g_nt_prev < 0) {
    g_nt_prev = on;
    if (!on) { g_nt_off_since = now; g_nt_off_min = minute_of_day(now); }
    return;
  }
  if (on != g_nt_prev) {
    if (!on) {                                  /* 亮→灭 */
      long pend = g_nt_pend_ts > 0 ? now - g_nt_pend_ts : -1;
      if (pend >= 0 && pend < NIGHT_WAKE_CONFIRM_S) {  /* 半夜瞄一眼：取消起床候选 */
        g_nt_pend_wake = -1;
        g_nt_pend_ts = 0;
      }
      g_nt_off_since = now;
      g_nt_off_min = minute_of_day(now);
      g_nt_onset_done = 0;
    } else {                                    /* 灭→亮 */
      long off = g_nt_off_since > 0 ? now - g_nt_off_since : 0;
      if (off > 0) g_nt_dark_acc += off;
      if (g_nt_dark_acc >= NIGHT_MIN_SLEEP_S) {
        int m = minute_of_day(now);
        if (min_in_window(m, 4 * 60, 14 * 60)) {
          g_nt_pend_wake = m;
          g_nt_pend_ts = now;
        } else {
          g_nt_dark_acc = 0;                    /* 不合理时段起床（小睡/出行）丢弃 */
        }
      }
      g_nt_off_since = 0;
    }
    g_nt_prev = on;
    return;
  }
  if (on) {
    if (g_nt_pend_wake >= 0 && now - g_nt_pend_ts >= NIGHT_WAKE_CONFIRM_S) {
      night_ewma(&g_nt_wake, g_nt_pend_wake);
      if (g_nt_samples < 100000) g_nt_samples++;
      log("夜间自学：起床 → %02d:%02d（样本=%d）",
          g_nt_wake / 60, g_nt_wake % 60, g_nt_samples);
      g_nt_pend_wake = -1;
      g_nt_pend_ts = 0;
      g_nt_dark_acc = 0;
      night_save();
    }
    return;
  }
  if (!g_nt_onset_done && g_nt_off_since > 0 &&
      g_nt_dark_acc < NIGHT_MIN_SLEEP_S &&
      now - g_nt_off_since >= NIGHT_ONSET_HOLD_S &&
      min_in_window(g_nt_off_min, 19 * 60, 5 * 60)) {
    night_ewma(&g_nt_sleep, g_nt_off_min);
    g_nt_onset_done = 1;
    log("夜间自学：入睡 → %02d:%02d", g_nt_sleep / 60, g_nt_sleep % 60);
    night_save();
  }
}

/* ── 热趋势 + App 发热（ASB thermal trend / appheat）── */
static int g_tr_c, g_tr_ts, g_tr_slope;
static struct { unsigned hash; int score; long day; } g_hot[16];

#define HOT_FILE RUN_DIR "/appheat.conf"
static int g_hot_loaded;
static void hot_save(void);

static void hot_load(void) {
  if (g_hot_loaded) return;
  g_hot_loaded = 1;
  FILE *f = fopen(HOT_FILE, "r");
  if (!f) return;
  unsigned h;
  int sc;
  long d;
  int i = 0;
  while (i < 16 && fscanf(f, "%u %d %ld", &h, &sc, &d) == 3) {
    g_hot[i].hash = h;
    g_hot[i].score = sc;
    g_hot[i].day = d;
    i++;
  }
  fclose(f);
}

static void hot_save(void) {
  FILE *f = fopen(HOT_FILE, "w");
  if (!f) return;
  for (int i = 0; i < 16; i++)
    if (g_hot[i].hash)
      fprintf(f, "%u %d %ld\n", g_hot[i].hash, g_hot[i].score, g_hot[i].day);
  fclose(f);
}

static unsigned fg_hash(const char *s) {
  unsigned h = 2166136261u;
  for (; s && *s; s++) h = (h ^ (unsigned char)*s) * 16777619u;
  return h;
}
static int hot_score(unsigned h, long day) {
  if (!h) return 0;
  hot_load();
  for (int i = 0; i < 16; i++) {
    if (g_hot[i].hash != h) continue;
    long d = day - g_hot[i].day;
    if (d > 0) {
      g_hot[i].score -= (int)(d > 100 ? 100 : d);
      if (g_hot[i].score < 0) g_hot[i].score = 0;
      g_hot[i].day = day;
      hot_save();                 /* 衰减也落盘，重启不回到旧分 */
    }
    return g_hot[i].score;
  }
  return 0;
}
static void hot_bump(unsigned h, long day) {
  if (!h) return;
  hot_load();
  int slot = -1;
  for (int i = 0; i < 16; i++)
    if (g_hot[i].hash == h) { slot = i; break; }
  if (slot < 0) {
    slot = 0;
    for (int i = 0; i < 16; i++)
      if (g_hot[i].hash == 0) { slot = i; break; }
    if (g_hot[slot].hash != 0) {
      int best = 0;
      for (int i = 1; i < 16; i++)
        if (g_hot[i].score < g_hot[best].score) best = i;
      slot = best;
    }
    g_hot[slot].hash = h;
    g_hot[slot].score = 0;
    g_hot[slot].day = day;
  }
  g_hot[slot].score += 2;                  /* 一次明显升温学习 +2 */
  if (g_hot[slot].score > 100) g_hot[slot].score = 100;
  hot_save();
}

/* 斜率 bump：越陡越提前，满斜率 +120 */
static int trend_bump_calc(int c, int slope, int hot_app) {
  int minT, minS;
  if (hot_app >= 2)      { minT = 38; minS = 1500; }   /* 边充边玩 */
  else if (hot_app == 1) { minT = 40; minS = 2000; }   /* 热 App */
  else                   { minT = 45; minS = 3000; }
  if (c < minT || slope <= minS) return 0;
  int span = 12000 - minS;
  if (span <= 0) return 0;
  int over = slope - minS;
  if (over > span) over = span;
  return (120 * over) / span;
}

static int thermal_trend_shift(int a, int c, int charging, int veto) {
  long now = (long)time(NULL);
  if (c <= 0) { g_tr_ts = 0; g_tr_slope = 0; return a; }
  if (g_tr_ts == 0 || now - g_tr_ts > 180 || now < g_tr_ts) {
    g_tr_c = c;
    g_tr_ts = (int)now;
    g_tr_slope = 0;
    return a;
  }
  long dt = now - g_tr_ts;
  if (dt >= 30) {
    long raw = ((long)(c - g_tr_c) * 60000L) / dt;     /* m℃/min */
    if (raw > 60000) raw = 60000;
    else if (raw < -60000) raw = -60000;
    g_tr_slope = (g_tr_slope + (int)raw) / 2;
    g_tr_c = c;
    g_tr_ts = (int)now;
    if (g_tr_slope >= 6000 && c >= 40 && g_fg[0])
      hot_bump(fg_hash(g_fg), now / 86400);
  }
  if (veto) return a;
  int hot = hot_score(fg_hash(g_fg), now / 86400) >= 10 ? 1 : 0;
  if (charging) hot = 2;
  return a + trend_bump_calc(c, g_tr_slope, hot);
}

/* ── 内存压力（ASB memory_pressure）：avg10 ≥20 → +100，≥5 → +50 ── */
static int mem_pressure_shift(void) {
  char b[256];
  if (read_file("/proc/pressure/memory", b, sizeof b)) return 0;
  char *p = strstr(b, "some ");
  if (!p || !(p = strstr(p, "avg10="))) return 0;
  int v = atoi(p + 6);
  if (v >= 20) return 100;
  if (v >= 5) return 50;
  return 0;
}

/* ── 皮肤锚定决策温 + 双热源争议（Kin ThermalDecision）──
   皮肤 5<skin<70 时按 skin+(veto-skinLimit) 对齐到结温刻度；结温≥硬顶则强制到 veto。
   争议 = 皮肤侧认为没到 veto，但结温已到硬顶把它硬抬上来，此时负载迁移多要一拍确认。 */
#define TD_VETO        60
#define TD_SKIN_LIMIT  47
#define TD_JUNCTION_HW 100

static int thermal_decision(int junction, int skin) {
  if (skin <= 5 || skin >= 70) return junction;
  int d = skin + (TD_VETO - TD_SKIN_LIMIT);
  if (TD_JUNCTION_HW > 0 && junction >= 0 && junction >= TD_JUNCTION_HW)
    d = d > TD_VETO ? d : TD_VETO;
  return d;
}

static int thermal_disputed(int junction, int skin) {
  if (skin <= 5 || skin >= 70) return 0;          /* 单一热源：缺失不是矛盾 */
  if (junction < 0 || junction < TD_JUNCTION_HW) return 0;
  return (skin + (TD_VETO - TD_SKIN_LIMIT)) < TD_VETO;
}

static int g_fsm_disputed;

/* 当前时段的桶 -> 生效 alpha（含覆盖层）。raw/conf 供状态与日志用。 */
static int lrn_alpha_now(int *out_raw, int *out_conf, int *out_bucket) {
  lrn_load();
  time_t now = time(NULL);
  struct tm tmv;
  localtime_r(&now, &tmv);
  int dp = lrn_daypart(tmv.tm_hour);
  int bk = lrn_bucket(dp, tmv.tm_wday == 0 || tmv.tm_wday == 6);
  int src = lrn_resolve(bk);
  int raw = src >= 0 ? g_lrn.alpha[src] : 500;
  int conf = src >= 0 ? lrn_conf(src) : 0;

  int scale;
  if (conf < LRN_CONF_LOW) scale = 250;
  else if (conf < LRN_CONF_HIGH) scale = 250 + 350 * (conf - LRN_CONF_LOW) / (LRN_CONF_HIGH - LRN_CONF_LOW);
  else scale = 600 + 400 * (conf - LRN_CONF_HIGH) / (1000 - LRN_CONF_HIGH);
  if (scale < 0) scale = 0;
  if (scale > 1000) scale = 1000;

  int a = 500 + ((raw - 500) * scale) / 1000;

  /* 会话内探索扰动（只影响本会话） */
  if (g_ls.active && g_ls.expl_off != 0 && bk == g_ls.bucket) a += g_ls.expl_off;

  struct adapt ad;
  adapt_snapshot(&ad);
  int charging = ad.charging ? 1 : 0;
  int cap = ad.capacity;
  int hour = tmv.tm_hour;

  int night_ov = 0, lowbat_ov = 0, veto = 0;
  /* 夜间安静：息屏且未充电才强制（对齐 Kin：屏幕亮着不降体验） */
  night_load();
  int night = night_ready() ? night_active(now)
                            : (hour >= LRN_NIGHT_START || hour < LRN_NIGHT_END);
  if (night && g_screen_off && !charging && a < LRN_NIGHT_ALPHA) {
    a = LRN_NIGHT_ALPHA;
    night_ov = 1;
  }
  /* 低电：带迟滞闩（≤batt_low 触发，≥40% 或充电解除），危急档 900 */
  batt_policy_update(cap, charging);
  int lowf = batt_alpha_floor(cap, charging);
  if (lowf > 0) {
    if (a < lowf) a = lowf;
    lowbat_ov = 1;
  }
  /* 热：皮肤优先的决策温；warm..veto 线性加，≥veto 直接 700 */
  int junction = ad.temp_m > 0 ? ad.temp_m / 1000 : -1;
  int skin = g_fsm_skin;
  int td = thermal_decision(junction, skin);
  g_fsm_disputed = thermal_disputed(junction, skin);
  if (td >= 0) {
    if (td > LRN_WARM_TEMP && td < LRN_VETO_TEMP) {
      int span = LRN_VETO_TEMP - LRN_WARM_TEMP;
      if (span > 0) a += (LRN_WARM_RAMP * (td - LRN_WARM_TEMP)) / span;
    }
    if (td >= LRN_VETO_TEMP) {
      if (a < LRN_VETO_ALPHA) a = LRN_VETO_ALPHA;
      veto = 1;
    }
  }
  /* 充电感知（护温 / 满速充 / 去省电延迟） */
  {
    int cur = (int)batt_current_ma_now();
    a = charge_aware_alpha(a, charging, !g_screen_off,
                           batt_temp_dc(), batt_power_w(cur > 0 ? cur : 0),
                           night_ov, lowbat_ov, veto);
  }
  /* 热趋势（升温斜率 + App 发热） */
  a = thermal_trend_shift(a, td, charging, veto);
  /* 内存压力（只亮屏；息屏已深睡） */
  if (!g_screen_off) a += mem_pressure_shift();
  /* 厂商软钳：headroom 可信且软钳时上抬 alpha（不硬拼厂商热钳） */
  {
    int hrv = 0, hrs = 0, hrh = 0;
    vendor_headroom(&hrv, &hrs, &hrh);
    (void)hrh;
    if (hrv && hrs) a += 40;
  }
  /* 不再钳 0..1000：学习/覆盖可越过两端，频率侧由 fsm_scale_khz 钳到物理边界 */
  if (a < -2000) a = -2000;
  if (a > 2000) a = 2000;
  if (out_raw) *out_raw = raw;
  if (out_conf) *out_conf = conf;
  if (out_bucket) *out_bucket = bk;
  return a;
}

/* 最近一拍的充电/温度/电量，给 alpha 偏移用（fsm_caps_of 没有 adapt 参数） */
static int g_chg_cache, g_temp_c_cache, g_batt_cache, g_fsm_cache;
static long g_last_smart_tick;

static int fsm_alpha_eff(void) {
  int a = cfg.fsm_learn ? lrn_alpha_now(NULL, NULL, NULL) : cfg.fsm_alpha;
  if (cfg.charge_saver && g_chg_cache) a += 100;          /* 充电也往省电推 */
  if (cfg.cool_perf && g_temp_c_cache > 0 && g_temp_c_cache <= 42 && g_fsm_cache <= 1) a -= 50;  /* 凉快 + 轻载才放开 */
  if (a < 0) a = 0;
  if (a > 1000) a = 1000;
  return a;
}

/* 方向信号（可单测）：极热/热/掉电/持续重载/热否决推省电，干净凉快拉回放开 */
static int fsm_learn_dt_w(int max_temp, int drainy, int heavy_pct, int thermal_hit,
                          int thermal_w, int clean) {
  int dt = 0;
  if (max_temp >= LRN_VHOT_TEMP)      dt += 80;
  else if (max_temp >= LRN_HOT_TEMP)  dt += 40;
  if (drainy) dt += 30;
  if (heavy_pct >= 50) dt += 20;
  if (thermal_hit) dt += thermal_w;
  if (clean) dt -= 60;
  return dt;
}
static int fsm_learn_dt(int max_temp, int drainy, int heavy_pct, int thermal_hit, int clean) {
  return fsm_learn_dt_w(max_temp, drainy, heavy_pct, thermal_hit, 100, clean);
}

static int lrn_dur_weight(long dur) {
  if (dur < 600) return 25;
  if (dur < 1800) return 50;
  if (dur < 5400) return 100;
  return 125;
}

/* 会话开始：记录起始桶/电量/温，按 ε-greedy 决定是否给本会话一个探索偏移 */
static void lrn_sess_begin(void) {
  lrn_load();
  memset(&g_ls, 0, sizeof g_ls);
  g_ls.active = 1;
  g_ls.start_sec = (long)time(NULL);
  struct adapt ad;
  adapt_snapshot(&ad);
  g_ls.batt_start = ad.capacity;
  g_ls.td_max = (g_fsm_skin > 0) ? g_fsm_skin : (ad.temp_m > 0 ? ad.temp_m / 1000 : -1);
  g_ls.skin_max = g_fsm_skin > 0 ? g_fsm_skin : -1;
  time_t now = time(NULL);
  struct tm tmv;
  localtime_r(&now, &tmv);
  g_ls.bucket = lrn_bucket(lrn_daypart(tmv.tm_hour),
                           tmv.tm_wday == 0 || tmv.tm_wday == 6);
  g_ls.expl_dir = 0;
  g_ls.expl_off = 0;
  if (cfg.fsm_learn && lrn_conf(g_ls.bucket) >= LRN_CONF_LOW &&
      (rand() % 100) < LRN_EXPLORE_PCT) {
    int perf_safe = !ad.charging &&
                    (ad.capacity < 0 || ad.capacity > LRN_LOWBAT_PCT) &&
                    (g_ls.td_max < 0 || g_ls.td_max < LRN_WARM_TEMP);
    int dir = (perf_safe && (rand() % 3 != 0)) ? -1 : 1;   /* 偏性能侧探索，安全时三分之二 */
    g_ls.expl_dir = dir;
    g_ls.expl_off = dir * LRN_EXPLORE_OFF;
  }
}

/* 每拍累计 */
static void lrn_sess_tick(int td, int skin, int cur_ma, int heavy) {
  if (!g_ls.active) return;
  if (td > g_ls.td_max) g_ls.td_max = td;
  if (skin > g_ls.skin_max) g_ls.skin_max = skin;
  g_ls.ticks++;
  if (heavy) g_ls.heavy_ticks++;
  if (td >= 0 && td >= LRN_VETO_TEMP) g_ls.thermal_hit = 1;
  if (cur_ma > 0) {
    g_ls.cur_sum += cur_ma;
    g_ls.cur_n++;
  }
}

/* 会话结算：信任分级 → obs/衰减 → 方向信号 → alphaRaw += dt*rate/1000（+探索奖励） */
static void lrn_sess_commit(void) {
  if (!g_ls.active) return;
  g_ls.active = 0;
  if (!cfg.fsm_learn) return;

  long now = (long)time(NULL);
  long dur = now - g_ls.start_sec;
  struct adapt ad;
  adapt_snapshot(&ad);
  int charging = ad.charging ? 1 : 0;
  int dp = lrn_dp_of(g_ls.bucket);
  g_ls.charged = charging;

  int trust;
  if (dur < 60 || g_ls.ticks < 3 || charging)            trust = LRN_TW_DIRTY;
  else if (dp == 0 || dp == 5)                            trust = LRN_TW_NOISY;
  else if (g_ls.td_max >= 0 && g_ls.td_max < LRN_COOL_TEMP && g_ls.ticks >= 5)
                                                          trust = LRN_TW_CLEAN;
  else                                                    trust = LRN_TW_PARTIAL;
  if (trust == LRN_TW_DIRTY) {
    log("智能学习：会话脏（%lds / %d 拍 / 充电%d），不学", dur, g_ls.ticks, charging);
    return;
  }

  int bk = g_ls.bucket;
  int eff_add = lrn_dur_weight(dur) * trust / 100;
  if (eff_add <= 0) return;
  long decayed = (long)g_lrn.obs[bk] * LRN_OBS_RETAIN / 100;
  g_lrn.obs[bk] = (int)(decayed + eff_add);
  if (g_lrn.obs[bk] > LRN_OBS_CAP) g_lrn.obs[bk] = LRN_OBS_CAP;
  g_lrn.last[bk] = now;

  int drain_rate = -1;
  if (g_ls.batt_start >= 0 && ad.capacity >= 0 && g_ls.batt_start >= ad.capacity && dur > 0)
    drain_rate = (int)((long)(g_ls.batt_start - ad.capacity) * 3600 / dur);
  int avg_ma = g_ls.cur_n > 0 ? (int)(g_ls.cur_sum / g_ls.cur_n) : -1;
  int drainy = (dur >= LRN_DRAIN_MIN) &&
               ((drain_rate >= cfg.drain_high) || (avg_ma >= LRN_DRAIN_MA));
  int heavy_pct = g_ls.ticks > 0 ? g_ls.heavy_ticks * 100 / g_ls.ticks : 0;
  int sustained = heavy_pct >= 50;
  int clean = (g_ls.td_max >= 0 && g_ls.td_max < LRN_COOL_TEMP && trust == LRN_TW_CLEAN);

  /* 热否决推力：皮肤凉(<40℃)说明散热吃住了，只加一半（ASB V64） */
  int therm_w = (g_ls.skin_max > 0 && g_ls.skin_max < 40) ? 50 : 100;
  int dt = fsm_learn_dt_w(g_ls.td_max, drainy, sustained ? 50 : 0,
                          g_ls.thermal_hit, therm_w, clean);

  /* 桶内一致性：dt 的 EWMA 均值与 MAD（×100，α=1/8） */
  {
    int dt100 = dt * 100;
    if (g_lrn.dn[bk] == 0) {
      g_lrn.dmean[bk] = dt100;
      g_lrn.dmad[bk] = 0;
    } else {
      int diff = dt100 - g_lrn.dmean[bk];
      g_lrn.dmean[bk] += diff / 8;
      int ad2 = diff < 0 ? -diff : diff;
      g_lrn.dmad[bk] += (ad2 - g_lrn.dmad[bk]) / 8;
    }
    if (g_lrn.dn[bk] < 1000000) g_lrn.dn[bk]++;
  }

  int lr = cfg.fsm_learn_rate;
  if (lr < 1) lr = 1;
  if (lr > 1000) lr = 1000;
  int move = dt * lr / 1000;

  /* 探索奖励：拿本会话均流与该桶基线比，省电侧真省到才奖，否则罚 */
  int rew = 0;
  if (!charging && trust >= LRN_TW_PARTIAL && avg_ma > 0) {
    int base = g_lrn.base_ma[bk];
    if (g_ls.expl_dir != 0 && base > 0) {
      int thr = base / 20 > 30 ? base / 20 : 30;
      int delta = avg_ma - base;
      int thermal_bad = g_ls.thermal_hit || (g_ls.td_max >= LRN_HOT_TEMP);
      if (g_ls.expl_dir > 0)
        rew = (delta <= -thr && !thermal_bad) ? LRN_REWARD_STEP : -LRN_REWARD_STEP;
      else
        rew = (delta <= thr && !thermal_bad) ? -LRN_REWARD_STEP : LRN_REWARD_STEP;
    }
    g_lrn.base_ma[bk] = base > 0 ? (base * 3 + avg_ma) / 4 : avg_ma;
  }

  int before = g_lrn.alpha[bk];
  g_lrn.alpha[bk] = before + move + rew;
  lrn_save();

  log("智能学习：桶%d alpha %d→%d（dt=%d lr=%d 探索=%d 奖励=%d 均流=%dmA "
      "峰温=%d 热否决=%d 掉电=%d%%/h obs=%d conf=%d）",
      bk, before, g_lrn.alpha[bk], dt, lr, g_ls.expl_dir, rew, avg_ma,
      g_ls.td_max, g_ls.thermal_hit ? 1 : 0, drain_rate, g_lrn.obs[bk], lrn_conf(bk));
  g_ls.expl_dir = 0;
  g_ls.expl_off = 0;
}

/* ── ASB / Kin 频阶模型（逐行对齐 kin-daemon AutoFsm::computeCaps）────────
   状态级别 t 在 [balanced, battery] 两条包络间按 alpha 混合，再按本机
   cpuinfo_max_freq / SM8650 参考峰值缩放：空闲保持参考值，重载才吃满本机峰值。
   参考值来自 asb_fsm_bounds.generated.h（BAT/BAL × FLOOR/CEIL × L/B，单位 kHz）。 */
static const float kFsmLevel[SMART_STATE_COUNT] = {0.0f, 0.15f, 0.45f, 0.72f, 0.62f, 1.0f};
#define FSM_REF_MAX_L 2035200   /* SM8650 小核簇参考峰值 kHz */
#define FSM_REF_MAX_B 3302400   /* SM8650 大核簇参考峰值 kHz */

/* BAT = battery 包络，BAL = balanced 包络；F=floor，C=ceil */
static const int kBatMaxL_F = 921600,  kBatMaxL_C = 1670400;
static const int kBatMinL_F = 307200,  kBatMinL_C = 921600;
static const int kBatMaxB_F = 921600,  kBatMaxB_C = 1632000;
static const int kBatMinB_F = 614400,  kBatMinB_C = 921600;
static const int kBalMaxL_F = 1190400, kBalMaxL_C = 2611200;
static const int kBalMinL_F = 787200,  kBalMinL_C = 1190400;
static const int kBalMaxB_F = 1881600, kBalMaxB_C = 3974400;
static const int kBalMinB_F = 883200,  kBalMinB_C = 1881600;

/* alpha 0..1000：0 = 均衡包络，1000 = 省电包络 */
static int fsm_blend(int bal, int bat, int alpha) {
  long v = (long)bal + (long)(bat - bal) * (long)alpha / 1000;
  return (int)v;
}

static int fsm_lerp(int a, int b, float t) {
  return (int)(a + (b - a) * t + 0.5f);
}

/* kHz → 本机 Hz：先按 hw/ref 缩放并钳到 [floor, hw]，再按权重 w 从原值过渡。
   w 用状态级别 t（SUSTAINED 被钳到 0.45，热降档不许因级别高反而抬频）。 */
/* 注意单位：policy 的 hw_max/hw_min 与包络表都是 kHz（内核 cpufreq 口径）。 */
static long fsm_scale_khz(long khz, long hw, long floor, int ref, float w) {
  if (khz <= 0) return floor > 0 ? floor : 300000L;
  long scaled = (long)((long long)khz * hw / (ref > 0 ? ref : 1));
  if (scaled > hw) scaled = hw;
  if (scaled < floor) scaled = floor;
  long v = khz + (long)((double)(scaled - khz) * w);
  if (v > hw) v = hw;
  if (v < floor) v = floor;
  return v;
}

static long fsm_clamp_floor_hz(long khz_hz, long hw, long floor) {
  if (floor > 0 && khz_hz < floor) khz_hz = floor;
  if (hw > 0 && khz_hz > hw) khz_hz = hw;
  return khz_hz;
}

/* slot 1 = 最高频簇（大核包络），0 = 其余（小核包络）。
   返回该状态的目标上限/下限（Hz）。 */
static void fsm_caps_of(int slot, int state, long hw_max, long hw_min,
                        long *out_max, long *out_min) {
  int a = fsm_alpha_eff();   /* 不在这里钳 0..1000：频率侧由 fsm_scale_khz 钳 */
  if (state < 0 || state >= SMART_STATE_COUNT) state = SMART_DEEP_IDLE;
  const float t = kFsmLevel[state];
  int ref = slot ? FSM_REF_MAX_B : FSM_REF_MAX_L;
  int maxK = fsm_lerp(fsm_blend(slot ? kBalMaxB_F : kBalMaxL_F,
                                slot ? kBatMaxB_F : kBatMaxL_F, a),
                      fsm_blend(slot ? kBalMaxB_C : kBalMaxL_C,
                                slot ? kBatMaxB_C : kBatMaxL_C, a), t);
  int minK = fsm_lerp(fsm_blend(slot ? kBalMinB_F : kBalMinL_F,
                                slot ? kBatMinB_F : kBatMinL_F, a),
                      fsm_blend(slot ? kBalMinB_C : kBalMinL_C,
                                slot ? kBatMinB_C : kBatMinL_C, a), t);
  float w = t;
  if (state == SMART_SUSTAINED && w > 0.45f) w = 0.45f;
  long floor = hw_min > 0 ? hw_min : 300000L;
  long hw = hw_max > 0 ? hw_max : 0;
  long mx = (hw > 0) ? fsm_scale_khz((long)maxK, hw, floor, ref, w) : (long)maxK;
  long mn = fsm_clamp_floor_hz((long)minK, hw, floor);
  if (mn > mx) mn = mx;
  if (out_max) *out_max = mx;
  if (out_min) *out_min = mn;
}

static int fsm_ticks_from_s(int sec) {
  return sec > 0 ? (sec + kSmartTickSec - 1) / kSmartTickSec : 0;
}
/* assign_pct 每拍都会用同一份阶梯算 m；存下来给 smart_pct 用。 */
static int g_ladder_m;

struct smart_state {
  int  state;          /* 四档输出：0 空闲 / 1 轻载 / 2 中载 / 3 重载 */
  int  pending;
  int  pend_n;
  long switches;
  int  fsm;            /* 六态核心，决定百分比 */
  int  fsm_pending;
  int  fsm_pend_n;
  long fsm_enter_tick;
  long session_tick;
  long tick;
  int  wait;
  char reason[24];
  int  gaming_streak;
  int  cpu_est;
};
static struct smart_state g_sm;
static int g_sm_fast_n;

/* 每簇平均占用里最忙的一簇。全系统 /proc/stat 是 8 核求和 */
static int cluster_max_load(const int *sum, const int *cnt, int n) {
  int best = -1;
  for (int i = 0; i < n; i++) {
    if (cnt[i] <= 0) continue;
    int avg = sum[i] / cnt[i];
    if (avg > best) best = avg;
  }
  return best;
}

static long g_cpu_prev_total[MAX_CORES], g_cpu_prev_idle[MAX_CORES];
static int g_cpu_prev_ok;
static long g_cpu_prev_ms;
static int g_cpu_overall = -1;
/* 超大核（最高阶梯、tierkey==0）那一簇的平均占用；-1 = 无效，不向下钳。 */
static int g_prime_busy = -1;
static int g_core_peak;   /* 本拍单核占用峰值（%），用于快速退出静置 */
/* 超大核自己的有效档：跟 smart_target 用同一套迟滞，避免占用在 8/30/60 */
static int g_prime_state = -1;
/* 1 = 本圈 smart_tick 走切前台预热（亮屏 / cap→smart，不靠 fg_changed）。 */
static int g_smart_warmup;
/* 1 = 本拍前台命中游戏名单（smart_tick 每拍刷新，FSM 用它直判 GAMING）。 */
static int g_smart_game_hint;
/* 本拍放电电流（mA）与充电态：ASB 的电流闸门用（充电/读不到 → 旁路）。 */
static int g_fsm_cur_ma;
static int g_fsm_gpu = -1;
static int g_fsm_temp = -1;
static int g_cam_hold;
static int g_fsm_chg;
/* 上一次「前台:」日志的时间（毫秒），做 60s 心跳。 */
static long g_smart_fg_log_ms;
#ifdef SF_TEST
static int g_test_busy = -2;  /* -2 = 走真实 cpu_busy_pct */
static int g_test_half = -1;  /* -1 = 走真实 clusters_below_half */
static int g_test_gpu = -1;
static int g_test_temp = -1;
static int g_test_screen = 1;
static int g_test_fg_not_game = 0;
static long g_test_now_ms = -1;
#endif
/* 分类状态在文件后段才定义；智能 FSM 只读它判断"前台不是游戏"。 */
static int g_cat_idx;

static int prime_cluster_busy(const int *sum, const int *cnt);

static long cpu_busy_now_ms(void) {
#ifdef SF_TEST
  if (g_test_now_ms >= 0) return g_test_now_ms;
#endif
  return mono_ms();
}

/* T = max(2×INTERVAL, 10) 秒，返回毫秒。 */
static long cpu_busy_stale_ms(int interval_s) {
  int t = interval_s * 2;
  if (t < 10) t = 10;
  return (long)t * 1000;
}

static int cpu_busy_gap_stale(long dt_ms, int interval_s) {
  return dt_ms < 0 || dt_ms > cpu_busy_stale_ms(interval_s);
}

/* 首次或长间隙：调用方重立计数器并返回 -1。 */
static int cpu_busy_must_rearm(long now_ms) {
  if (!g_cpu_prev_ok) {
    g_cpu_prev_ms = now_ms;
    return 1;
  }
  if (cpu_busy_gap_stale(now_ms - g_cpu_prev_ms, cfg.interval)) {
    g_cpu_prev_ms = now_ms;
    return 1;
  }
  return 0;
}

static void cpu_busy_invalidate(void) {
  g_cpu_prev_ok = 0;
  g_prime_busy = -1;
  g_prime_state = -1;
}

/* 有效档：仅 m!=1 且 tierkey==0（超大核）时按本簇占用向下钳。 */
static int smart_effective_state(int tierkey, int global_state,
                                int prime_state, int m) {
  int state = global_state;
  if (state < 0 || state >= SMART_STATE_COUNT) state = SMART_DEEP_IDLE;
  if (state >= SMART_SUSTAINED) return state;
  if (m == 1 || (tierkey & 3) != 0) return state;
  if (prime_state < 0 || prime_state > 3) return state;
  return prime_state < state ? prime_state : state;
}

static void smart_reset_idle(void) {
  g_sm.state = 0;
  g_sm.pending = 0;
  g_sm.pend_n = 0;
  g_sm_fast_n = 0;
  g_sm.fsm = SMART_DEEP_IDLE;
  g_sm.fsm_pending = SMART_DEEP_IDLE;
  g_sm.fsm_pend_n = 0;
  g_sm.fsm_enter_tick = 0;
  g_sm.session_tick = 0;
  g_sm.wait = 0;
  g_sm.reason[0] = 0;
  g_sm.gaming_streak = 0;
  g_sm.cpu_est = -1;
  cpu_busy_invalidate();
}

/* 仅 smart + 保持封顶路径把档收到空闲。返回 1 表示已清状态。 */
static int smart_on_enter_screen_off(int keep) {
  if (cfg.strategy != 1 || !keep) return 0;
  smart_reset_idle();
  return 1;
}

static void smart_fsm_enter(int s, const char *why);

static void smart_request_warmup(void) {
  /* Kin：亮屏沿直接进 MODERATE（不是"预热"，就是状态机的亮屏入口）。
     我们原来那套"切前台预热到某档"是自加的，ASB/Kin 没有，已默认关闭。 */
  g_smart_warmup = 0;
  if (cfg.strategy != 1) return;
  smart_fsm_enter(SMART_MODERATE, "亮屏");
  g_sm.session_tick = g_sm.tick;
}

static void smart_on_leave_screen_off(void) {
  cpu_busy_invalidate();
  smart_request_warmup();
}

/* STRATEGY 边沿：重置状态机与占用基线；切入 smart 时再按规则请求预热。 */
static void smart_on_strategy_edge(int prev, int now) {
  (void)prev;
  smart_reset_idle();
  if (now == 1) {
    /* Kin AutoFsm::reset()：状态回到 LIGHT_IDLE，不做任何"预热"跳档 */
    g_sm.fsm = SMART_LIGHT_IDLE;
    g_sm.state = SMART_LIGHT_IDLE;
    g_sm.fsm_pending = SMART_LIGHT_IDLE;
    g_sm.reason[0] = 0;
  }
}


/* 采样一次；返回最忙簇的平均占用百分比。 */
static int cpu_busy_pct_ex(int skip_cpu0) {
  long total[MAX_CORES], idle[MAX_CORES];
  memset(total, 0, sizeof total);
  memset(idle, 0, sizeof idle);
  if (!core_stat_read(total, idle)) return -1;
  long now = cpu_busy_now_ms();
  if (cpu_busy_must_rearm(now)) {
    memcpy(g_cpu_prev_total, total, sizeof total);
    memcpy(g_cpu_prev_idle, idle, sizeof idle);
    g_cpu_prev_ok = 1;
    g_prime_busy = -1;
    return -1;
  }
  int sum[MAX_CORES] = {0}, cnt[MAX_CORES] = {0};
  int all_sum = 0, all_cnt = 0, peak = 0;
  /* CPU0 常年被系统/输入/WALT 占用，拿它判"簇忙不忙"会让静置永远进不了 */
  int skip0 = 0;
  if (skip_cpu0) {
    for (int c = 1; c < MAX_CORES; c++)
      if (total[c] > 0) { skip0 = 1; break; }
  }
  for (int c = 0; c < MAX_CORES; c++) {
    if (total[c] <= 0) continue;
    if (c == 0 && skip0) {
      g_cpu_prev_total[c] = total[c];
      g_cpu_prev_idle[c] = idle[c];
      continue;
    }
    int pol = core_policy_of(c);
    if (pol < 0 || pol >= MAX_CORES) continue;
    /* 计数器没动 = 这颗核 offline/没 tick，不能当成"0% 占用"拉低簇均值 */
    if (total[c] <= g_cpu_prev_total[c]) {
      g_cpu_prev_total[c] = total[c];
      g_cpu_prev_idle[c] = idle[c];
      continue;
    }
    int load = core_load_pct(total[c], idle[c],
                             g_cpu_prev_total[c], g_cpu_prev_idle[c]);
    if (load > peak) peak = load;
    sum[pol] += load;
    all_sum += load;
    all_cnt++;
    cnt[pol]++;
    g_cpu_prev_total[c] = total[c];
    g_cpu_prev_idle[c] = idle[c];
  }
  g_cpu_prev_ms = now;
  g_core_peak = peak;
  g_cpu_overall = all_cnt ? all_sum / all_cnt : -1;
  g_prime_busy = prime_cluster_busy(sum, cnt);
  return cluster_max_load(sum, cnt, MAX_CORES);
}

static int cpu_busy_pct(void) { return cpu_busy_pct_ex(0); }

/* /proc/loadavg 第一列 ×100（读不到返回 -1）。只在 CPU% 读不到时兜底。 */
static int loadavg1_x100(void) {
  char b[64];
  if (read_file("/proc/loadavg", b, sizeof b)) return -1;
  char *end = NULL;
  double v = strtod(b, &end);
  if (end == b || v < 0) return -1;
  return (int)(v * 100.0 + 0.5);
}

static long g_gpu_busy_prev, g_gpu_busy_total_prev;
static int g_gpu_busy_prev_ok;

/* GPU 占用：优先百分比节点，其次 KGSL 计数差分，最后 MTK 的 util。 */
static int gpu_busy_pct(void) {
  char b[64];
  if (!read_file("/sys/class/kgsl/kgsl-3d0/gpu_busy_percentage", b, sizeof b)) {
    int v = atoi(b);
    if (v >= 0 && v <= 100) return v;
  }
  if (!read_file("/sys/class/kgsl/kgsl-3d0/gpubusy", b, sizeof b)) {
    long busy = 0, total = 0;
    if (sscanf(b, "%ld %ld", &busy, &total) == 2) {
      if (!g_gpu_busy_prev_ok || busy < g_gpu_busy_prev ||
          total <= g_gpu_busy_total_prev) {
        g_gpu_busy_prev = busy;
        g_gpu_busy_total_prev = total;
        g_gpu_busy_prev_ok = 1;
        return -1;
      }
      long db = busy - g_gpu_busy_prev;
      long dt = total - g_gpu_busy_total_prev;
      g_gpu_busy_prev = busy;
      g_gpu_busy_total_prev = total;
      if (dt > 0) return (int)(db * 100 / dt);
    }
  }
  if (!read_file("/sys/kernel/ged/hal/gpu_utilization", b, sizeof b)) {
    int v = atoi(b);
    if (v >= 0 && v <= 100) return v;
  }
  return -1;
}

/* 皮肤/外壳温：只有物理 shell/skin/back 传感器才算；找不到就返回 -1。 */
static char g_skin_path[192];
static int g_skin_probed;
static int norm_temp_c(long v) {
  if (v <= 0) return -1;
  if (v > 100000) v /= 1000;
  else if (v > 1000) v /= 100;
  else if (v > 200) v /= 10;
  return v >= 5 && v <= 120 ? (int)v : -1;
}
static int skin_temp_c(void) {
  if (!g_skin_probed) {
    g_skin_probed = 1;
    int best = 99;
    for (int z = 0; z < 64; z++) {
      char tp[192], type[64] = {0};
      snprintf(tp, sizeof tp, "/sys/class/thermal/thermal_zone%d/type", z);
      if (read_file(tp, type, sizeof type)) continue;
      for (char *q = type; *q; q++) *q = (char)tolower((unsigned char)*q);
      if (strstr(type, "cpu") || strstr(type, "gpu") || strstr(type, "soc") ||
          strstr(type, "batt") || strstr(type, "trip")) continue;
      int prio = strstr(type, "shell") ? 1
               : (strstr(type, "skin") || strstr(type, "cover")) ? 2
               : (strstr(type, "back") || strstr(type, "frame")) ? 3 : 0;
      if (!prio || prio >= best) continue;
      snprintf(tp, sizeof tp, "/sys/class/thermal/thermal_zone%d/temp", z);
      if (norm_temp_c(read_num(tp)) < 0) continue;
      snprintf(g_skin_path, sizeof g_skin_path, "%s", tp);
      best = prio;
      if (prio == 1) break;
    }
  }
  return g_skin_path[0] ? norm_temp_c(read_num(g_skin_path)) : -1;
}

/* PSI CPU some avg10，直接读，不依赖实时偏移是否启用。 */
static int psi_cpu_pct(void) {
  char b[192];
  if (read_file("/proc/pressure/cpu", b, sizeof b)) return -1;
  const char *p = strstr(b, "some");
  if (!p || !(p = strstr(p, "avg10="))) return -1;
  double v = atof(p + 6);
  if (v < 0) v = 0;
  if (v > 100) v = 100;
  return (int)(v + 0.5);
}

/* ADPF 热余量：无 companion 写入时忽略；新鲜度 30s。 */
static int adpf_headroom(void) {
  const char *p = SF_DATADIR "/adpf";
  struct stat st;
  if (stat(p, &st) || (long)time(NULL) - (long)st.st_mtime > 30) return -1;
  long v = read_num(p);
  return v >= 0 && v <= 100 ? (int)v : -1;
}


/* 纯函数：busy% + 当前档 → 目标档。单测直接喂数。 */
static int smart_target(int cur, int busy) {
  if (busy < 0) return cur;
  int want;
  if (busy >= 60) want = 3;
  else if (busy >= 30) want = 2;
  else if (busy >= 8) want = 1;
  else want = 0;
  if (want < cur) {
    int lo = (cur == 3) ? 55 : (cur == 2) ? 25 : 4;
    if (busy > lo) want = cur;          /* 没跌破退档阈值：不动 */
  }
  return want;
}

/* 超大核自己的档位：与全局同一套阈值和迟滞，避免占用在 8/30/60 */
static int smart_prime_state_step(int prev, int busy) {
  if (busy < 0) return prev;
  if (prev < 0) prev = 3;
  return smart_target(prev, busy);
}

/* 这一档、这个 tier 的目标百分比（已按用户设的天花板夹过）。 */
static int smart_pct_of(int state, int ceil) {
  if (state < 0 || state >= SMART_STATE_COUNT) state = SMART_DEEP_IDLE;
  if (ceil < 1) ceil = 1;
  if (ceil > 100) ceil = 100;
  int v = ceil * kSmartFrac[state] / 100;
  return v < 1 ? 1 : v;
}

/* 带拓扑的版本：m==2 时超大核与主簇分开缩放。 */
static int smart_pct_tier(int tierkey, int m) {
  int state = smart_effective_state(tierkey, g_sm.fsm, g_prime_state, m);
  int ceil = cfg.pct[tierkey & 3];
  if (ceil < 1) ceil = 1;
  if (ceil > 100) ceil = 100;
  int ov = cfg.fsm_cpu[state][((tierkey & 3) == 0) ? 0 : 1];
  if (ov > 0) {
    int v = ceil * ov / 100;
    return v < 1 ? 1 : v;
  }
  if (m != 2) return smart_pct_of(state, ceil);   /* m=1/3/4 走通用比例 */
  const int *tab = ((tierkey & 3) == 0) ? kSmartFracM2Big : kSmartFracM2Low;
  int v = ceil * tab[state] / 100;
  return v < 1 ? 1 : v;
}

static int smart_pct(int tierkey) {
  return smart_pct_tier(tierkey, g_ladder_m);
}

/* 每拍推进一次。app_switch=1 表示这一拍检测到前台包名换了。 */
static int freq_below_half(long cur, long cap) {
  return cur > 0 && cap > 0 && cur * 2 <= cap;
}

static int clusters_below_half(void);

/* Kin 的 FSM 名（日志契约用英文，和 kin-daemon 的 stateName() 一致）。 */
static const char *smart_fsm_name(int s) {
  static const char *const n[SMART_STATE_COUNT] = {
    "DEEP_IDLE", "LIGHT_IDLE", "MODERATE", "HEAVY", "SUSTAINED", "GAMING"
  };
  return n[s < 0 || s >= SMART_STATE_COUNT ? SMART_DEEP_IDLE : s];
}

static const char *smart_state_cn(int s) {
  static const char *const n[SMART_STATE_COUNT] = {
    "深度空闲", "浅空闲", "中载", "重载", "持续高载", "游戏"
  };
  return n[s < 0 || s >= SMART_STATE_COUNT ? SMART_DEEP_IDLE : s];
}

static void smart_fsm_enter(int s, const char *why) {
  g_sm.fsm = s;
  g_fsm_cache = s;
  snprintf(g_sm.reason, sizeof g_sm.reason, "%s", why ? why : "");
  g_sm.fsm_pending = s;
  g_sm.fsm_pend_n = 0;
  g_sm.fsm_enter_tick = g_sm.tick;
  g_sm.wait = 0;
}

/* 六态核心的期望状态。temp/gpu/cpu 任一读不到就按 -1 跳过该指标。 */
static int smart_fsm_desired(int cpu, int gpu, int temp, int fg_not_game,
                             int screen_on) {
  if (!screen_on) return SMART_DEEP_IDLE;
  int cur = g_sm.fsm;
  int cpu_hi_in = cfg.fsm_cpu_hi_in > 0 ? cfg.fsm_cpu_hi_in : 80;
  int cpu_hi_out = cfg.fsm_cpu_hi_out > 0 ? cfg.fsm_cpu_hi_out : 70;
  int cpu_mod_in = cfg.fsm_cpu_mod_in > 0 ? cfg.fsm_cpu_mod_in : 60;
  int cpu_mod_out = cfg.fsm_cpu_mod_out > 0 ? cfg.fsm_cpu_mod_out : 45;
  int cpu_heavy_th = cur >= SMART_HEAVY ? cpu_hi_out : cpu_hi_in;
  int cpu_mod_th = cur >= SMART_MODERATE ? cpu_mod_out : cpu_mod_in;
  int cpu_heavy, cpu_mod;
  if (cpu >= 0) {
    cpu_heavy = cpu >= cpu_heavy_th;
    cpu_mod = cpu >= cpu_mod_th;
  } else {
    /* Kin：读不到 CPU% 时退回 loadavg（8 核均摊的口径不同，阈值也按 ASB 的 22/16） */
    int l1 = loadavg1_x100();
    cpu_heavy = l1 >= 2200;
    cpu_mod = l1 >= 1600;
  }
  if (g_fsm_psi >= 0 && cfg.fsm_psi_hi > 0 && g_fsm_psi >= cfg.fsm_psi_hi)
    cpu_heavy = 1;
  else if (g_fsm_psi >= 0 && cfg.fsm_psi_mod > 0 && g_fsm_psi >= cfg.fsm_psi_mod)
    cpu_mod = 1;
  int cpu_some = cpu >= 0 ? cpu >= 50 : loadavg1_x100() >= 1600;
  /* ASB 电流佐证：只有"放电且读得到"时才作为闸门，充电/读不到一律旁路 */
  int ma_valid = g_fsm_cur_ma > 0 && !g_fsm_chg;
  int gpu_game_in = cfg.fsm_gpu_game_in > 0 ? cfg.fsm_gpu_game_in : 90;
  int gpu_game_out = cfg.fsm_gpu_game_out > 0 ? cfg.fsm_gpu_game_out : 78;
  int gpu_hi_in = cfg.fsm_gpu_hi_in > 0 ? cfg.fsm_gpu_hi_in : 80;
  int gpu_hi_out = cfg.fsm_gpu_hi_out > 0 ? cfg.fsm_gpu_hi_out : 65;
  int gpu_heavy_th = cur >= SMART_HEAVY ? gpu_hi_out : gpu_hi_in;
  int gpu_heavy = gpu >= 0 && gpu >= gpu_heavy_th;
  int gaming_by_gpu = gpu >= gpu_game_in && !fg_not_game;
  /* Kin/ASB 的 pkg_agrees：前台就是游戏包 → 直接 GAMING，不靠 GPU 确认。
     分类命中的非游戏（视频/社交/阅读）优先，避免把视频 App 判成游戏。 */
  int game_hint = g_smart_game_hint && !fg_not_game;

  if (game_hint) {
    g_sm.gaming_streak = 6;
  } else if (gaming_by_gpu) {
    if (g_sm.gaming_streak < 6) g_sm.gaming_streak++;
  } else if (gpu >= 0 && gpu < gpu_game_out) {
    g_sm.gaming_streak = 0;
  }

  int d;
  if (game_hint)
    d = SMART_GAMING;
  else if (gaming_by_gpu)
    d = g_sm.gaming_streak >= 6 ? SMART_GAMING : SMART_HEAVY;
  else if (cpu_heavy || (gpu_heavy && cpu_some))
    /* 高负载还得电流跟上才算真重载（ASB fsm_desired） */
    d = (!ma_valid || g_fsm_cur_ma >= cfg.fsm_cur_heavy) ? SMART_HEAVY : SMART_MODERATE;
  else if (cpu_mod || gpu_heavy ||
           (cpu < 0 && ma_valid && g_fsm_cur_ma >= cfg.fsm_cur_mod))
    d = SMART_MODERATE;
  else
    d = SMART_LIGHT_IDLE;

  /* 预热期不吃热降档；GAMING 不因温度降级。 */
  int warm_ticks = fsm_ticks_from_s(cfg.fsm_warmup_s > 0 ? cfg.fsm_warmup_s : kSmartWarmupTicks * kSmartTickSec);
  int warming = g_sm.session_tick > 0 &&
                g_sm.tick - g_sm.session_tick < warm_ticks;
  /* Kin：真烫（≥bypass）就旁路宽限，照常进 SUSTAINED，不牺牲热安全 */
  if (warming && temp >= 0 && temp >= 60) warming = 0;
  int enter_temp = cfg.fsm_temp_in > 0 ? cfg.fsm_temp_in : 54;
  int exit_temp = cfg.fsm_temp_out > 0 ? cfg.fsm_temp_out : 48;
  int skin_hot = cfg.fsm_skin_hi > 0 && g_fsm_skin >= cfg.fsm_skin_hi;
  int skin_hold = cfg.fsm_skin_lo > 0 && g_fsm_skin >= cfg.fsm_skin_lo;
  int adpf_hot = cfg.fsm_adpf_hi > 0 && g_fsm_adpf >= cfg.fsm_adpf_hi;
  if (!warming && d == SMART_HEAVY &&
      ((temp >= 0 && temp >= enter_temp) || skin_hot || adpf_hot))
    d = SMART_SUSTAINED;
  else if (!warming && cur == SMART_SUSTAINED &&
           ((temp >= 0 && temp >= exit_temp) || skin_hold || adpf_hot))
    d = SMART_SUSTAINED;
  return d;
}

static int smart_tick_ex(int busy, int gpu, int temp, int screen_on,
                         int app_switch, int below_half, int fg_not_game) {
  g_sm.tick++;
  g_sm.wait = 0;
  if (screen_on && g_sm.session_tick == 0) g_sm.session_tick = g_sm.tick;
  if (!screen_on) g_sm.session_tick = 0;

  int cpu = busy;
  if (busy >= 0) {
    g_sm.cpu_est = (g_sm.cpu_est < 0 || busy >= g_sm.cpu_est)
                     ? busy : (g_sm.cpu_est + busy) / 2;
    cpu = g_sm.cpu_est;
  }

  int want = smart_fsm_desired(cpu, gpu, temp, fg_not_game, screen_on);
  int changed = 0, forced = 0, logged = 0;

  if (app_switch && cfg.app_switch_tier > 0) {   /* 遗留开关：默认 0，保持 ASB/Kin 行为 */
    int target = cfg.app_switch_tier == 1 ? SMART_LIGHT_IDLE
               : cfg.app_switch_tier == 2 ? SMART_MODERATE : SMART_HEAVY;
    if (want > target) target = want;
    if (target > g_sm.fsm) {
      smart_fsm_enter(target, "预热");
      g_sm_fast_n = 0;
      changed = forced = 1;
      log("智能模式：切前台，预热到%s（大核 %d%% / 其余 %d%%）",
          smart_state_cn(g_sm.fsm), smart_pct(0), smart_pct(3));
      logged = 1;
    }
  }

  /* Kin/ASB：前台就是游戏包时即时进 GAMING，不等升档窗口确认 */
  if (!forced && g_smart_game_hint && want == SMART_GAMING &&
      g_sm.fsm != SMART_GAMING) {
    smart_fsm_enter(SMART_GAMING, "游戏包");
    g_sm.switches++;
    changed = forced = 1;
  }

  if (!forced && want <= SMART_LIGHT_IDLE && g_sm.fsm >= SMART_MODERATE &&
      below_half) {
    if (++g_sm_fast_n >= 2) {
      smart_fsm_enter(want, "静置");
      g_sm_fast_n = 0;
      changed = forced = 1;
      log("智能模式：静置且各簇低于半帽 → %s（大核 %d%% / 其余 %d%%）",
          smart_state_cn(g_sm.fsm), smart_pct(0), smart_pct(3));
      logged = 1;
    }
  } else if (!forced) {
    g_sm_fast_n = 0;
  }

  if (!forced) {
    if (want != g_sm.fsm_pending) {
      g_sm.fsm_pending = want;
      g_sm.fsm_pend_n = 0;
    } else {
      g_sm.fsm_pend_n++;
    }
    int up_window = fsm_ticks_from_s(cfg.fsm_up_s > 0 ? cfg.fsm_up_s : kSmartUpWindow * kSmartTickSec);
    int down_window = fsm_ticks_from_s(cfg.fsm_down_s > 0 ? cfg.fsm_down_s : kSmartDownWindow * kSmartTickSec);
    int pair_window = fsm_ticks_from_s(cfg.fsm_pair_s > 0 ? cfg.fsm_pair_s : kSmartPairWindow * kSmartTickSec);
    if (up_window < 1) up_window = 1;
    if (down_window < 1) down_window = 1;
    if (pair_window < 1) pair_window = 1;
    int window = want > g_sm.fsm ? up_window : down_window;
    /* Kin/ASB：双热源争议时，负载驱动的迁移多要一拍；热降 SUSTAINED 不受影响 */
    if (g_fsm_disputed && want != SMART_SUSTAINED) window += 1;
    if ((g_sm.fsm == SMART_MODERATE &&
         (want == SMART_HEAVY || want == SMART_SUSTAINED)) ||
        ((g_sm.fsm == SMART_HEAVY || g_sm.fsm == SMART_SUSTAINED) &&
         want == SMART_MODERATE))
      window = pair_window;

    int can_leave = 1;
    int heat_exit = cfg.fsm_temp_out > 0 ? cfg.fsm_temp_out : 48;
    int thermal_hold = (temp >= 0 && temp >= heat_exit) ||
                       (cfg.fsm_skin_lo > 0 && g_fsm_skin >= cfg.fsm_skin_lo) ||
                       (cfg.fsm_adpf_hi > 0 && g_fsm_adpf >= cfg.fsm_adpf_hi);
    if (g_sm.fsm == SMART_SUSTAINED && want < SMART_SUSTAINED &&
        thermal_hold &&
        g_sm.tick - g_sm.fsm_enter_tick <
          (fsm_ticks_from_s(cfg.fsm_thermal_hold_s > 0 ? cfg.fsm_thermal_hold_s : kSmartThermalHoldTicks * kSmartTickSec)))
      can_leave = 0;
    if (can_leave && want < g_sm.fsm) {
      int dwell = g_sm.fsm == SMART_HEAVY
                    ? fsm_ticks_from_s(cfg.fsm_dwell_heavy_s > 0 ? cfg.fsm_dwell_heavy_s : kSmartDwellHeavy * kSmartTickSec)
                  : g_sm.fsm == SMART_GAMING
                    ? fsm_ticks_from_s(cfg.fsm_dwell_game_s > 0 ? cfg.fsm_dwell_game_s : kSmartDwellGaming * kSmartTickSec)
                  : g_sm.fsm == SMART_SUSTAINED
                    ? fsm_ticks_from_s(cfg.fsm_dwell_sustain_s > 0 ? cfg.fsm_dwell_sustain_s : kSmartDwellSustained * kSmartTickSec)
                    : 0;
      if (dwell && g_sm.tick - g_sm.fsm_enter_tick < dwell) can_leave = 0;
    }
    if (want != g_sm.fsm)
      g_sm.wait = window > g_sm.fsm_pend_n ? window - g_sm.fsm_pend_n : 1;
    if (can_leave && g_sm.fsm_pend_n >= window && want != g_sm.fsm) {
      const char *why = want == SMART_SUSTAINED ? "热降" :
                        (want > g_sm.fsm ? "升载" : "回载");
      smart_fsm_enter(want, why);
      g_sm.switches++;
      changed = 1;
    }
  }

  g_sm.state = g_sm.fsm;
  g_sm.pending = g_sm.fsm;
  g_sm.pend_n = 0;
  if (changed && !logged)
    log("智能模式：负载 %d%% / GPU %d%% → %s（大核 %d%% / 其余 %d%%）",
        busy, gpu, smart_state_cn(g_sm.fsm), smart_pct(0), smart_pct(3));
  return changed;
}

static int smart_tick(int app_switch, int game_hint) {
  g_smart_game_hint = game_hint ? 1 : 0;
  g_fsm_cur_ma = (int)batt_current_ma_now();
  {
    struct adapt a;
    adapt_snapshot(&a);
    int chg = a.charging ? 1 : 0;
    if (cfg.strategy == 1 && chg != g_fsm_chg && g_ls.active) {
      lrn_sess_commit();      /* 插拔电是一个会话边界（Kin 同） */
      lrn_sess_begin();
    }
    g_fsm_chg = chg;
  }
  if (g_smart_warmup) {
    app_switch = 1;
    g_smart_warmup = 0;
  }
  int preheat = app_switch && cfg.app_switch_tier > 0;
  if (preheat) g_prime_state = -1;
#ifdef SF_TEST
  if (g_test_busy != -2)
    return smart_tick_ex(g_test_busy, g_test_gpu, g_test_temp, g_test_screen,
                         app_switch, g_test_half >= 0 ? g_test_half : 0,
                         g_test_fg_not_game);
#endif
  int busy = cpu_busy_pct();
  int cpu = g_cpu_overall >= 0 ? g_cpu_overall : busy;
  if (busy >= 0 && !preheat)
    g_prime_state = smart_prime_state_step(g_prime_state, g_prime_busy);
  int below = g_sm.fsm >= SMART_MODERATE ? clusters_below_half() : 0;
  struct adapt a;
  adapt_snapshot(&a);
  int temp = (cfg.ad.th && a.temp_m > 0) ? a.temp_m / 1000 : -1;
  g_fsm_temp = temp;
  g_fsm_gpu = gpu_busy_pct();
  g_fsm_psi = psi_cpu_pct();
  g_fsm_skin = skin_temp_c();
  g_fsm_adpf = adpf_headroom();
  night_tick(!g_screen_off, (long)time(NULL));
  if (!g_screen_off) {
    if (!g_ls.active) lrn_sess_begin();
    int td = g_fsm_skin > 0 ? g_fsm_skin : temp;
    lrn_sess_tick(td, g_fsm_skin, (int)batt_current_ma_now(), g_sm.fsm >= SMART_HEAVY);
  }
  return smart_tick_ex(cpu, g_fsm_gpu, temp, !g_screen_off,
                       app_switch, below, g_cat_idx >= 0);
}

/* 按簇阶梯分档：最高档 big，次高 mid2，中间 mid，最低 little */
/* 生效封顶 = 用户设的值 + 实时偏移（adapt.c 每轮算好放在快照里）。 */
/* 生效偏移。智能模式自己按负载调目标，不再叠 PSI 的向上借额度 */
static int effective_delta(const struct adapt *a) {
  if (cfg.strategy != 1) return a->delta;
  /* 智能模式：温控交给 FSM，实时偏移只保留电量收紧。 */
  int d = cfg.auto_batt ? -a->batt_cut : 0;
  if (d > cfg.ad.up_max) d = cfg.ad.up_max;
  if (d < -cfg.ad.down_max) d = -cfg.ad.down_max;
  return d;
}

static int eff_pct(int base, int per_app) {
  struct adapt a;
  adapt_snapshot(&a);
  /* 电量阶梯也属于"全局让路"，不盖用户给某个应用明确设的档位。 */
  int d = effective_delta(&a);
  if (per_app) d += a.batt_cut;
  /* 充电地板只抬"放宽侧"：本拍有收紧（温控/电量）时不抬。 */
  /* 熄屏不吃充电地板：夜里插电是"发热 + 待机"的主场景，白天插电才要性能。 */
  if (!per_app && !g_screen_off && a.chg_on && a.chg_pct > base && d >= 0)
    base = a.chg_pct;
  base += d;
  if (base < 1) base = 1;
  if (base > 100) base = 100;
  return base;
}

static void assign_pct(struct policy *p, int n) {
  long ladder[MAX_POLICY];
  int m = build_ladder(p, n, ladder);
  g_ladder_m = m;
  for (int i = 0; i < n; i++) {
    int tier = 0;
    for (int j = 0; j < m; j++)
      if (ladder[j] == p[i].hw_max) tier = j;
    int pct, tierkey;
    tierkey = tier_key_of(ladder, m, p[i].hw_max);
    /* 键到值的下标和 tierkey 一样（cfg.pct 的下标就是 BIG/MID2/MID/LITTLE） */
    pct = (cfg.strategy == 1) ? smart_pct(tierkey) : cfg.pct[tierkey];
    /* 超大核压到最低频：不关闭核心，只把 BIG 簇的目标放到 1%。 */
    int big_min_hit = (cfg.big_min && tierkey == 0);
    if (big_min_hit) pct = 1;
    if (pct < 1 || pct > 100) pct = 1;
    p[i].tpct = pct;
    /* big_min 的目标就是最低频：充电地板、PSI 借档都不许把它抬起来 */
    int eff = big_min_hit ? 1 : eff_pct(pct, 0);
    p[i].pct = eff;
    p[i].tier = tierkey;
    long vendor = p[i].vendor_max;
    p[i].fsm_min_hz = 0;
    if (cfg.strategy == 1 && cfg.fsm_bounds && !big_min_hit) {
      /* ASB/Kin 频阶模型：按状态级别在两条包络间取值，再按本机峰值缩放。
         用户天花板仍然生效：模型上限只做「不许超过 CPU_PCT_*」的收紧。 */
      int st = smart_effective_state(tierkey, g_sm.fsm, g_prime_state, m);
      long mx, mn;
      fsm_caps_of((tierkey & 3) == 0 ? 1 : 0, st, p[i].hw_max, p[i].hw_min, &mx, &mn);
      /* 用户天花板 = CPU_PCT_*（实时偏移后），不是状态目标：
         模型只在"不越过用户设定"的前提下决定状态给多少。 */
      long user_ceil = cap_from_pct(&p[i], eff_pct(cfg.pct[tierkey], 0));
      if (mx > user_ceil) mx = user_ceil;
      int ok_snap = 0;
      long snapped = snap_freq_near(&p[i], mx);
      ok_snap = (snapped > 0);
      if (ok_snap) p[i].cap = cap_floor_apply(&p[i], snapped);
      else if (p[i].cap <= 0) p[i].cap = cap_floor_apply(&p[i], p[i].hw_min);
      p[i].fsm_min_hz = mn;
      pct = p[i].hw_max > 0 ? (int)(p[i].cap * 100 / p[i].hw_max) : 1;
      if (pct < 1) pct = 1;
      if (pct > 100) pct = 100;
      eff = pct;
      p[i].tpct = pct;
      p[i].pct = eff;
    } else {
      int ok_snap2 = 0;
      long snapped2 = snap_freq_near(&p[i], cap_from_pct(&p[i], eff));
      ok_snap2 = (snapped2 > 0);
      if (ok_snap2) p[i].cap = cap_floor_apply(&p[i], snapped2);
      else if (p[i].cap <= 0) p[i].cap = cap_floor_apply(&p[i], p[i].hw_min);
    }
    /* BIG_MIN = 压到最低频，不是 1%：1% 会算出 46MHz，低于硬件最低，
       写下去必被内核/平台拒（日志里"目标 46080 低于内核下限 768000"就是它） */
    if (big_min_hit && p[i].hw_min > 0) {
      p[i].cap = p[i].hw_min;
      pct = p[i].hw_max > 0 ? (int)(p[i].hw_min * 100 / p[i].hw_max) : 1;
      if (pct < 1) pct = 1;
      p[i].tpct = pct;
      p[i].pct = pct;
      eff = pct;          /* 日志里的"生效"也按硬件最低显示，别留 1% */
    }
    /* 任何情况下封顶不低于硬件最低 */
    if (p[i].hw_min > 0 && p[i].cap < p[i].hw_min) p[i].cap = p[i].hw_min;
    /* 厂商原始上限更低时跟随厂商，绝不超过它；超出硬件高的值视为脏数据 */
    {
      long top = p[i].hw_max > 0 ? p[i].hw_max : 0;
      if (p[i].vendor_max > 0 && (top <= 0 || p[i].vendor_max < top)) top = p[i].vendor_max;
      if (top > 0 && p[i].cap > top) p[i].cap = top;
      if (p[i].cap <= 0 && p[i].hw_min > 0) p[i].cap = p[i].hw_min;
    }
    /* 相机保持：不冲满，够 4K60 即可 */
    if (g_cam_hold && cfg.camera_hold_pct >= 40 && cfg.camera_hold_pct < 100 &&
        p[i].hw_max > 0) {
      long lim = snap_freq(&p[i], p[i].hw_max * cfg.camera_hold_pct / 100);
      if (lim > 0 && p[i].cap > lim) p[i].cap = lim;
    }
    /* zTT：热受限 GAMING 且 GPU 明确是瓶颈 → 削大核（只削非瓶颈方向） */
    if (cfg.strategy == 1 && cfg.fsm_joint && (tierkey & 3) == 0 &&
        g_sm.fsm == SMART_GAMING && g_fsm_gpu >= 90) {
      int tight = (g_fsm_temp >= 0 && cfg.fsm_temp_in > 0 && g_fsm_temp >= cfg.fsm_temp_in) ||
                  (g_fsm_adpf >= 85);
      if (tight) {
        long trimmed = snap_freq(&p[i], p[i].cap * 92 / 100);
        if (trimmed > 0 && trimmed >= p[i].hw_min && trimmed < p[i].cap)
          p[i].cap = trimmed;
      }
    }
    /* 精简：同一组（生效% + 封顶）只打一次；LOG_VERBOSE=1 恢复每拍打 */
    if (cfg.log_verbose || p[i].log_cap != p[i].cap || p[i].log_eff != eff) {
      p[i].log_cap = p[i].cap;
      p[i].log_eff = eff;
      log("  %-8s 档位%d/%d 厂商%ld 硬件%ld 意图%d%% 生效%d%% 封顶%ld (%.1f%%)",
          p[i].name, tier, m - 1, vendor, p[i].hw_max, pct, eff,
          p[i].cap, p[i].hw_max > 0 ? 100.0 * p[i].cap / p[i].hw_max : 0.0);
    }
  }
}

/* GPU 探测（高通 KGSL + MTK Mali）                                   */

struct gpu {
  char max_node[256];
  int max_is_mhz;
  char min_node[256];
  int min_is_mhz;
  char pwr_node[256];
  long normal, max_hz, min_hz;
  long active;            /* 本轮真正要压到的频点；实时偏移会改它 */
  long tbl[MAX_NODE];     /* 降序频点表，吸附和 pwrlevel 都用同一份 */
  int ntbl;
  int pwr_normal;
  int ok;
  /* MTK gpufreqv2 limit_table 后端（没有 devfreq 节点的天玑机） */
  int mtk;
  int mtk_layer;
  int mtk_orig_ceiling, mtk_orig_floor;
  int mtk_dirty;
  /* 老 MTK：GED custom_upbound_gpu_freq 写 OPP index，不是频率 */
  int ged;
  int opidx[MAX_NODE];
};

static struct gpu g_gpu;

static const char *gpu_max_candidates[] = {
    "/sys/class/devfreq/3d00000.qcom,kgsl-3d0/max_freq",
    "/sys/class/devfreq/5000000.qcom,kgsl-3d0/max_freq",
    "/sys/class/devfreq/2c00000.qcom,kgsl-3d0/max_freq",
    "/sys/class/kgsl/kgsl-3d0/devfreq/max_freq",
    "/sys/class/kgsl/kgsl-3d0/max_gpuclk",
    "/sys/class/kgsl/kgsl-3d0/max_clock_mhz",
    "/sys/class/devfreq/13000000.mali/max_freq",
    "/sys/class/devfreq/48000000.mali/max_freq",
    "/sys/class/devfreq/mtk-mali/max_freq",
    "/sys/class/devfreq/mali0/max_freq",
    "/sys/class/devfreq/gpufreq/max_freq",
    "/sys/class/misc/mali0/device/devfreq/max_freq",
    "/sys/devices/platform/soc/13000000.mali/devfreq/max_freq",
    "/sys/devices/platform/13000000.mali/devfreq/max_freq",
    "/sys/kernel/gpu/gpu_max_clock",
};

static const char *gpu_freq_candidates[] = {
    "/sys/class/kgsl/kgsl-3d0/gpu_available_frequencies",
    "/sys/class/kgsl/kgsl-3d0/devfreq/available_frequencies",
    "/sys/class/devfreq/3d00000.qcom,kgsl-3d0/available_frequencies",
    "/sys/class/devfreq/5000000.qcom,kgsl-3d0/available_frequencies",
    "/sys/class/kgsl/kgsl-3d0/freq_table_mhz",
    "/sys/class/devfreq/3d00000.qcom,kgsl-3d0/freq_table_mhz",
    "/sys/class/devfreq/5000000.qcom,kgsl-3d0/freq_table_mhz",
    "/sys/class/devfreq/13000000.mali/available_frequencies",
    "/sys/class/devfreq/48000000.mali/available_frequencies",
    "/sys/class/devfreq/mtk-mali/available_frequencies",
    "/sys/class/devfreq/mali0/available_frequencies",
    "/sys/class/devfreq/gpufreq/available_frequencies",
    "/sys/class/misc/mali0/device/devfreq/available_frequencies",
    "/sys/devices/platform/soc/13000000.mali/devfreq/available_frequencies",
    "/sys/devices/platform/13000000.mali/devfreq/available_frequencies",
};

/* 读频率表并统一归一到 Hz；数字小于一万判为 MHz */
static int parse_freq_table(const char *path, long *out, int max) {
  char b[8192];
  if (read_file(path, b, sizeof b)) return 0;
  int n = 0, mhz_tbl = strstr(path, "freq_table_mhz") != NULL;
  long peak = 0;
  char *save = NULL;
  for (char *t = strtok_r(b, " \t\n,", &save); t; t = strtok_r(NULL, " \t\n,", &save)) {
    if (!isdigit((unsigned char)*t)) continue;
    long v = strtol(t, NULL, 10);
    if (v <= 0) continue;
    if (v > peak) peak = v;
    if (n < max) out[n++] = v;
  }
  if (!n) return 0;
  if (mhz_tbl || peak < 10000)
    for (int i = 0; i < n; i++) out[i] *= 1000000;
  return n;
}

/* MTK gpufreqv2 */
/* stack_working_opp_table 一行形如 "[00] freq: 1716000, volt: ..." */
static int mtk_parse_opp_text(const char *text, long *out, int max) {
  if (!text) return 0;
  char *copy = strdup(text);
  if (!copy) return 0;
  int n = 0;
  char *save = NULL;
  for (char *line = strtok_r(copy, "\n", &save); line;
       line = strtok_r(NULL, "\n", &save)) {
    char *p = strstr(line, "freq:");
    if (!p) continue;
    p += 5;
    while (*p == ' ' || *p == '\t') p++;
    if (!isdigit((unsigned char)*p)) continue;
    long v = strtol(p, NULL, 10);
    if (v <= 0) continue;
    if (v < 10000000L) v *= 1000;   /* MTK OPP 表用 kHz */
    if (n < max) out[n++] = v;
  }
  free(copy);
  return n;
}

static int mtk_parse_opp(const char *path, long *out, int max) {
  char b[16384];
  if (read_file(path, b, sizeof b)) return 0;
  return mtk_parse_opp_text(b, out, max);
}

/* 老 MTK 的 OPP dump：一行形如 "[07] freq = 900000, volt = 75000"。 */
static int mtk_old_parse_opp_text(const char *text, long *freq, int *opidx, int max) {
  if (!text) return 0;
  char *copy = strdup(text);
  if (!copy) return 0;
  char *save = NULL;
  int n = 0;
  for (char *ln = strtok_r(copy, "\n", &save); ln && n < max;
       ln = strtok_r(NULL, "\n", &save)) {
    char *p = strchr(ln, '[');
    if (!p) continue;
    int idx = atoi(p + 1);
    char *f = strstr(ln, "freq");
    if (!f) continue;
    f = strchr(f, '=');
    if (!f) continue;
    f++;
    while (*f == ' ' || *f == '\t') f++;
    if (!isdigit((unsigned char)*f)) continue;
    long v = strtol(f, NULL, 10);
    if (v <= 0) continue;
    if (v < 10000000L) v *= 1000;   /* kHz -> Hz */
    freq[n] = v;
    opidx[n] = idx;
    n++;
  }
  free(copy);
  return n;
}

static int mtk_old_parse_opp(const char *path, long *freq, int *opidx, int max) {
  char b[16384];
  if (read_file(path, b, sizeof b)) return 0;
  return mtk_old_parse_opp_text(b, freq, opidx, max);
}

/* 从 limit_table 读某一层的 ceiling/floor；找不到返回 0。 */
static int mtk_read_row(int id, int *ceil, int *floor) {
  char b[4096];
  if (read_file(MTK_LIMIT, b, sizeof b)) return 0;
  char *save = NULL;
  for (char *ln = strtok_r(b, "\n", &save); ln; ln = strtok_r(NULL, "\n", &save)) {
    int fid = -1, prio = 0, ce = -1, fl = -1, ce_en = 0, fe_en = 0;
    char name[64] = {0};
    if (sscanf(ln, "%d %63s %d %d %d %d %d",
               &fid, name, &prio, &ce, &fl, &ce_en, &fe_en) != 7)
      continue;
    if (fid != id) continue;
    *ceil = ce;
    *floor = fl;
    return 1;
  }
  return 0;
}

static int mtk_write_row(int id, int ceil, int floor) {
  char cmd[96];
  snprintf(cmd, sizeof cmd, "set %d %d %d\n", id, ceil, floor);
  return write_text(MTK_LIMIT, cmd);
}

static void mtk_save_snapshot(void) {
  char b[128];
  snprintf(b, sizeof b, "id=%d\nceil=%d\nfloor=%d\n",
           g_gpu.mtk_layer, g_gpu.mtk_orig_ceiling, g_gpu.mtk_orig_floor);
  if (write_text_file(MTK_GPU_SNAP, b))
    log("WARN MTK GPU 快照写入失败");
}

/* 正常退出/交权：把这一层写回原来的 ceiling/floor，删快照。 */
static void mtk_restore_row(void) {
  if (!g_gpu.mtk) return;
  mtk_write_row(g_gpu.mtk_layer, g_gpu.mtk_orig_ceiling, g_gpu.mtk_orig_floor);
  unlink(MTK_GPU_SNAP);
  g_gpu.mtk_dirty = 0;
}

/* 启动时发现上次没走正常退出：先把 limit_table 还原，再重新探测。 */
static void mtk_restore_snapshot(void) {
  char b[256];
  if (read_file(MTK_GPU_SNAP, b, sizeof b)) return;
  int id = -1, c = -1, f = -1;
  char *p;
  if ((p = strstr(b, "id="))) id = atoi(p + 3);
  if ((p = strstr(b, "ceil="))) c = atoi(p + 5);
  if ((p = strstr(b, "floor="))) f = atoi(p + 6);
  if (id >= 0 && mtk_write_row(id, c, f) == 0)
    log("MTK GPU: 按存档恢复 layer=%d %d/%d", id, c, f);
  unlink(MTK_GPU_SNAP);
}

/* readonly=1：只探测，不碰任何节点。 */
static int detect_gpu(int readonly) {
  /* 上次被 kill -9 留下的 cap 先还原，别把"37/56"当成原始行再存一遍。 */
  if (!readonly) mtk_restore_snapshot();
  memset(&g_gpu, 0, sizeof g_gpu);
  long tbl[MAX_NODE];
  int opidx[MAX_NODE] = {0};
  int n = 0;
  if (!access(MTK_LIMIT, F_OK) && !access(MTK_OPP, F_OK)) {
    n = mtk_parse_opp(MTK_OPP, tbl, MAX_NODE);
    if (n) {
      g_gpu.mtk = 1;
      g_gpu.mtk_layer = 1;   /* DEBUG 层：实测能压 PPM Ceiling，且不抢系统层 */
      log("GPU 频率表: MTK %s", MTK_OPP);
    }
  }
  for (size_t i = 0; !n && i < sizeof gpu_freq_candidates / sizeof *gpu_freq_candidates;
       i++) {
    n = parse_freq_table(gpu_freq_candidates[i], tbl, MAX_NODE);
    if (n) {
      log("GPU 频率表: %s", gpu_freq_candidates[i]);
      break;
    }
  }
  if (!n && ovr_gpu_freqs[0]) {
    char fb[512], *fsv = NULL;
    snprintf(fb, sizeof fb, "%s", ovr_gpu_freqs);
    for (char *t = strtok_r(fb, " \t", &fsv); t && n < MAX_NODE;
         t = strtok_r(NULL, " \t", &fsv)) {
      long v = strtol(t, NULL, 10);
      if (v > 0) tbl[n++] = v;
    }
    if (n) log("GPU 频率表来自适配覆盖");
  }
  /* 老 MTK：没有 devfreq 频率表时，用 gpufreq_opp_dump + GED 上限。 */
  if (!n && !access(MTK_OLD_OPP, F_OK) && !access(MTK_GED_UPBOUND, F_OK)) {
    n = mtk_old_parse_opp(MTK_OLD_OPP, tbl, opidx, MAX_NODE);
    if (n) {
      g_gpu.ged = 1;
      log("GPU 频率表: MTK 老 OPP %s（GED 上限）", MTK_OLD_OPP);
    }
  }
  if (!n) {
    log("WARN 未找到 GPU 频率表，跳过 GPU 限频");
    return -1;
  }

  g_gpu.max_hz = g_gpu.min_hz = tbl[0];
  for (int i = 1; i < n; i++) {
    if (tbl[i] > g_gpu.max_hz) g_gpu.max_hz = tbl[i];
    if (tbl[i] < g_gpu.min_hz) g_gpu.min_hz = tbl[i];
  }

  long want = g_gpu.max_hz * cfg.gpu_pct / 100;
  g_gpu.normal = 0;
  for (int i = 0; i < n; i++)
    if (tbl[i] <= want && tbl[i] > g_gpu.normal) g_gpu.normal = tbl[i];
  if (!g_gpu.normal) g_gpu.normal = g_gpu.min_hz;

  /* 降序排一遍：KGSL 的 max_pwrlevel 是索引，0 对应最高频 */
  for (int i = 0; i < n; i++)
    for (int j = i + 1; j < n; j++)
      if (tbl[j] > tbl[i]) {
        long t = tbl[i];
        tbl[i] = tbl[j];
        tbl[j] = t;
        int ti = opidx[i];
        opidx[i] = opidx[j];
        opidx[j] = ti;
      }
  memcpy(g_gpu.tbl, tbl, sizeof(long) * n);
  memcpy(g_gpu.opidx, opidx, sizeof(int) * n);
  g_gpu.ntbl = n;
  if (g_gpu.ged) {
    snprintf(g_gpu.max_node, sizeof g_gpu.max_node, "%s", MTK_GED_UPBOUND);
    g_gpu.ok = 1;
    log("GPU: MTK 老 GED 上限=%s 硬件%ld~%ldHz 封顶%ldHz",
        g_gpu.max_node, g_gpu.min_hz, g_gpu.max_hz, g_gpu.normal);
    return 0;
  }
  if (g_gpu.mtk) {
    int c = -1, f = -1;
    if (!mtk_read_row(g_gpu.mtk_layer, &c, &f)) { c = -1; f = -1; }
    g_gpu.mtk_orig_ceiling = c;
    g_gpu.mtk_orig_floor = f;
    g_gpu.ok = 1;
    log("GPU: MTK gpufreqv2 layer=%d 原始 %d/%d 硬件%ld~%ldHz 封顶%ldHz",
        g_gpu.mtk_layer, c, f, g_gpu.min_hz, g_gpu.max_hz, g_gpu.normal);
    return 0;
  }
  if (!access("/sys/class/kgsl/kgsl-3d0/max_pwrlevel", F_OK)) {
    snprintf(g_gpu.pwr_node, sizeof g_gpu.pwr_node,
             "/sys/class/kgsl/kgsl-3d0/max_pwrlevel");
    for (int i = 0; i < n; i++)
      if (tbl[i] <= g_gpu.normal) {
        g_gpu.pwr_normal = i;
        break;
      }
  }

  for (size_t i = 0; i < sizeof gpu_max_candidates / sizeof *gpu_max_candidates;
       i++) {
    if (access(gpu_max_candidates[i], F_OK)) continue;
    snprintf(g_gpu.max_node, sizeof g_gpu.max_node, "%s", gpu_max_candidates[i]);
    g_gpu.max_is_mhz = strstr(g_gpu.max_node, "gpu_max_clock") ||
                       strstr(g_gpu.max_node, "max_clock_mhz");
    break;
  }

  if (!g_gpu.max_node[0] && ovr_gpu_max[0] && !access(ovr_gpu_max, F_OK)) {
    snprintf(g_gpu.max_node, sizeof g_gpu.max_node, "%s", ovr_gpu_max);
    g_gpu.max_is_mhz = strstr(g_gpu.max_node, "mhz") ||
                       strstr(g_gpu.max_node, "MHZ") ? 1 : 0;
    log("GPU 上限节点来自适配覆盖");
  }
  if (!g_gpu.min_node[0] && ovr_gpu_min[0] && !access(ovr_gpu_min, F_OK)) {
    snprintf(g_gpu.min_node, sizeof g_gpu.min_node, "%s", ovr_gpu_min);
    g_gpu.min_is_mhz = strstr(g_gpu.min_node, "mhz") ||
                       strstr(g_gpu.min_node, "MHZ") ? 1 : 0;
  }

  /* 配对下限节点：优先统一命名，否则按后缀替换 max→min */
  if (!access("/sys/kernel/gpu/gpu_min_clock", F_OK)) {
    snprintf(g_gpu.min_node, sizeof g_gpu.min_node,
             "/sys/kernel/gpu/gpu_min_clock");
    g_gpu.min_is_mhz = 1;
  } else if (g_gpu.max_node[0]) {
    static const struct {
      const char *suffix, *repl;
      int mhz;
    } pairs[] = {
        {"max_gpuclk", "min_gpuclk", 0},
        {"max_freq", "min_freq", 0},
        {"gpu_max_clock", "gpu_min_clock", 1},
        {"max_clock_mhz", "min_clock_mhz", 1},
    };
    for (size_t i = 0; i < sizeof pairs / sizeof *pairs; i++) {
      char *hit = strstr(g_gpu.max_node, pairs[i].suffix);
      if (!hit) continue;
      char cand[256];
      snprintf(cand, sizeof cand, "%.*s%s%s", (int)(hit - g_gpu.max_node),
               g_gpu.max_node, pairs[i].repl, hit + strlen(pairs[i].suffix));
      if (!access(cand, F_OK)) {
        snprintf(g_gpu.min_node, sizeof g_gpu.min_node, "%s", cand);
        g_gpu.min_is_mhz = pairs[i].mhz;
      }
      break;
    }
  }

  if (!g_gpu.max_node[0] && !g_gpu.pwr_node[0]) {
    log("WARN 未找到可写 GPU 节点，跳过 GPU 限频");
    return -1;
  }
  g_gpu.ok = 1;
  log("GPU: 上限节点=%s(%s) 下限节点=%s 硬件%ld~%ldHz 封顶%ldHz%s", g_gpu.max_node,
      g_gpu.max_is_mhz ? "MHz" : "Hz", g_gpu.min_node[0] ? g_gpu.min_node : "无",
      g_gpu.min_hz, g_gpu.max_hz, g_gpu.normal, g_gpu.pwr_node[0] ? " +pwrlevel" : "");
  return 0;
}

/* 百分比吸附到不高于目标值的最高频点。和 detect_gpu 挑 normal 是同一套规则 */
static long gpu_snap(int pct) {
  if (pct < 1) pct = 1;
  if (pct > 100) pct = 100;
  long want = g_gpu.max_hz * pct / 100;
  long best = 0;
  for (int i = 0; i < g_gpu.ntbl; i++)
    if (g_gpu.tbl[i] <= want && g_gpu.tbl[i] > best) best = g_gpu.tbl[i];
  return best ? best : g_gpu.min_hz;
}

/* 降序表里第一个不高于目标的档就是 max_pwrlevel 的索引。 */
static int gpu_pwr_for(long hz) {
  for (int i = 0; i < g_gpu.ntbl; i++)
    if (g_gpu.tbl[i] <= hz) return i;
  return g_gpu.ntbl > 0 ? g_gpu.ntbl - 1 : 0;
}

/* GED custom_upbound_gpu_freq 收的是 OPP 序号，不是频率。 */
static int gpu_ged_idx_for(long hz) {
  for (int i = 0; i < g_gpu.ntbl; i++)
    if (g_gpu.tbl[i] <= hz) return g_gpu.opidx[i];
  return -1;
}

static long gpu_ged_freq_of(int idx) {
  for (int i = 0; i < g_gpu.ntbl; i++)
    if (g_gpu.opidx[i] == idx) return g_gpu.tbl[i];
  return -1;
}

/* 按节点单位换算后写入；解锁时只认写成功，被厂商钳制就如实报告不绕路 */
static const char *write_gpu(long want_hz, int unlock) {
  long got;
  if (g_gpu.ged) {
    long val;
    if (unlock) {
      if (!journal_value(NODES_JOURNAL, g_gpu.max_node, &val)) val = 0;
    } else {
      int idx = gpu_ged_idx_for(want_hz);
      if (idx < 0) return "failed";
      val = idx;
    }
    if (!write_journaled(NODES_JOURNAL, g_gpu.max_node, val)) {
      long got_idx = read_num(g_gpu.max_node);
      if (unlock) {
        if (got_idx == val) return "unlocked";
        log("WARN GPU 解锁受限 期望 OPP %ld 实际 %ld", val, got_idx);
        return "restricted";
      }
      long got_hz = gpu_ged_freq_of((int)got_idx);
      if (got_hz > 0 && got_hz <= want_hz) return "capped";
    }
    return "failed";
  }
  if (g_gpu.mtk) {
    int idx, fl;
    if (unlock) {
      idx = g_gpu.mtk_orig_ceiling;
      fl = g_gpu.mtk_orig_floor;
    } else {
      idx = gpu_pwr_for(want_hz);
      fl = cfg.gpu_min_lock ? g_gpu.ntbl - 1 : g_gpu.mtk_orig_floor;
    }
    if (mtk_write_row(g_gpu.mtk_layer, idx, fl) == 0) {
      int rc = -1, rf = -1;
      if (mtk_read_row(g_gpu.mtk_layer, &rc, &rf) && rc == idx && rf == fl) {
        if (unlock) {
          unlink(MTK_GPU_SNAP);
          g_gpu.mtk_dirty = 0;
          return "unlocked";
        }
        if (!g_gpu.mtk_dirty) {
          mtk_save_snapshot();
          g_gpu.mtk_dirty = 1;
        }
        return "capped";
      }
    }
    return "failed";
  }
  if (g_gpu.max_node[0]) {
    long val = g_gpu.max_is_mhz ? want_hz / 1000000 : want_hz;
    if (!write_journaled(NODES_JOURNAL, g_gpu.max_node, val)) {
      got = read_num(g_gpu.max_node);
      if (got > 0 && g_gpu.max_is_mhz) got *= 1000000;
      if (unlock) {
        if (got >= want_hz) return "unlocked";
        log("WARN GPU 解锁受限 期望%ldHz 实际%ldHz（厂商限制）", want_hz, got);
        return "restricted";
      }
      if (got > 0 && got <= want_hz) return "capped";
    }
  }
  /* pwrlevel 是索引不是频率，单独校验 */
  if (g_gpu.pwr_node[0]) {
    long val = unlock ? 0 : gpu_pwr_for(want_hz);
    if (!write_journaled(NODES_JOURNAL, g_gpu.pwr_node, val) &&
        read_num(g_gpu.pwr_node) == val)
      return "pwrlevel";
  }
  return "failed";
}

/* 把 GPU 下限钉回最低档，压回被 boost/触摸抬高的地板。 */
static long g_gmin_writes;   /* 真正写节点的次数，status 里报出来用于验收 */
/* 初值 -600：mono_sec() 从开机起算，初值 0 会让开机头 10 分钟一条 RESTORE 都不出。 */
static long g_gmin_log_at = -600;   /* 上一行 RESTORE 日志的时刻：写进去又被盖回时不刷屏 */

static void gpu_min_to_floor(void) {
  /* MTK 的下限在同一条 set 命令里写；没有独立 min 节点。 */
  if (g_gpu.mtk) return;
  if (!cfg.gpu_min_lock || !g_gpu.min_node[0] || g_gpu.min_hz <= 0) return;
  long cur = read_num(g_gpu.min_node);
  if (cur > 0 && g_gpu.min_is_mhz) cur *= 1000000;
  if (cur <= 0) return;                 /* 读不到就别写，免得把下限写成 0 */
  if (cur <= g_gpu.min_hz) return;      /* 已经在下限：这一拍什么都不做 */
  long val = g_gpu.min_is_mhz ? g_gpu.min_hz / 1000000 : g_gpu.min_hz;
  if (write_journaled(NODES_JOURNAL, g_gpu.min_node, val)) return;
  g_gmin_writes++;
  long got = read_num(g_gpu.min_node);
  if (got > 0 && g_gpu.min_is_mhz) got *= 1000000;
  /* 写完还高于下限才算异常（被厂商钳制）。"highest floor wins" 的内核上 */
  if (got > g_gpu.min_hz) {
    long now = mono_sec();
    if (now - g_gmin_log_at >= 600) {
      g_gmin_log_at = now;
      log("RESTORE GPU 下限 %ldHz -> %ldHz", got, g_gpu.min_hz);
    }
  }
}

/* GPU Boost 源                                                       */

/* 「禁止 GPU Boost」不是改频率帽，而是把厂商抬频的源头关掉 */
#define MTK_BOOST_NODE "/sys/kernel/ged/hal/custom_boost_gpu_freq"
#define MTK_OPP_V1     "/proc/gpufreq/gpufreq_opp_dump"

static const char *g_boost_nodes[] = {
    "/sys/class/kgsl/kgsl-3d0/dcvs_boost",
    "/sys/class/kgsl/kgsl-3d0/touch_wake",
    "/sys/class/kgsl/kgsl-3d0/force_no_nap",
    "/sys/module/devfreq_boost/parameters/devfreq_input_boost_duration_ms",
    "/sys/module/devfreq_boost/parameters/devfreq_wake_boost_duration_ms",
};

/* 高通 KGSL 空闲计时器：默认 80ms，即停止渲染后 GPU 还要空转 80ms */
#define KGSL_IDLE_TIMER "/sys/class/kgsl/kgsl-3d0/idle_timer"
#define KGSL_IDLE_MS   48

/* Scene 的 GPU 省电基线（vtools powercfg-utils.sh）还做两件事：
 *   set_input_boost_freq 0 0 0 0   —— 关 GPU 的输入抬频
 *   def_pwrlevel = 最低档          —— 别让 GPU 空闲时回弹到高档位
 * 节点不存在就跳过，所以换任何 SoC 都不会写错。 */
static void kgsl_pwr_extras(void) {
  /* 调速器固定成 msm-adreno-tz（Scene 基线做法） */
  static const char *gov_n = "/sys/class/kgsl/kgsl-3d0/devfreq/governor";
  static const char *gov_bak = SF_DATADIR "/gpu_gov.orig";
  if (!access(gov_n, F_OK)) {
    char g[64] = {0};
    if (!read_file(gov_n, g, sizeof g) && !strstr(g, "msm-adreno-tz")) {
      /* 第一次改之前把原调速器存下来，交还/暂停时写回去。
         只写不还会让用户"关了功能也回不到原厂调速器"。 */
      if (access(gov_bak, F_OK) != 0)     /* 还没存过才存 */
        write_str(gov_bak, g);
      write_str(gov_n, "msm-adreno-tz");
    }
  }
  static const char *boost_n = "/sys/class/kgsl/kgsl-3d0/input_boost_freq";
  if (!access(boost_n, F_OK)) {
    long cur = read_num(boost_n);
    if (cur != 0) write_journaled(NODES_JOURNAL, boost_n, 0);   /* 0 0 0 0 的等价写法 */
  }
  static const char *num_n = "/sys/class/kgsl/kgsl-3d0/num_pwrlevels";
  static const char *def_n = "/sys/class/kgsl/kgsl-3d0/def_pwrlevel";
  long num = read_num(num_n);
  if (num > 0 && !access(def_n, F_OK)) {
    long low = num - 1;                     /* kgsl：数字越大频率越低 */
    if (read_num(def_n) != low) write_journaled(NODES_JOURNAL, def_n, low);
  }
}

static void kgsl_idle_trim(void) {
  if (!cfg.gpu_boost_off) return;
  if (access(KGSL_IDLE_TIMER, F_OK)) return;
  long orig;
  if (journal_value(NODES_JOURNAL, KGSL_IDLE_TIMER, &orig)) {
    if (orig <= KGSL_IDLE_MS) return;   /* 出厂就比目标短：不升回去 */
  } else {
    long cur = read_num(KGSL_IDLE_TIMER);
    if (cur <= 0 || cur <= KGSL_IDLE_MS) return;
  }
  if (read_num(KGSL_IDLE_TIMER) == KGSL_IDLE_MS) return;
  write_journaled(NODES_JOURNAL, KGSL_IDLE_TIMER, KGSL_IDLE_MS);
}

/* 天玑的 boost 节点要的是 OPP 索引，而索引排序各内核不一定一致 */
static int mtk_opp_lowest_index_text(const char *text) {
  if (!text) return -1;
  char *copy = strdup(text);
  if (!copy) return -1;
  int best_idx = -1;
  long best_hz = 0;
  char *save = NULL;
  for (char *line = strtok_r(copy, "\n", &save); line;
       line = strtok_r(NULL, "\n", &save)) {
    char *lb = strchr(line, '[');
    if (!lb) continue;
    char *end = NULL;
    long idx = strtol(lb + 1, &end, 10);
    if (end == lb + 1 || *end != ']' || idx < 0 || idx > 255) continue;
    char *f = strstr(line, "freq");        /* v2 是 freq:，v1 是 freq = */
    if (!f) continue;
    f += 4;
    while (*f == ':' || *f == '=' || *f == ' ' || *f == '\t') f++;
    if (!isdigit((unsigned char)*f)) continue;
    long v = strtol(f, NULL, 10);
    if (v <= 0) continue;
    if (v < 10000000L) v *= 1000;          /* kHz -> Hz */
    if (best_idx < 0 || v < best_hz) { best_hz = v; best_idx = (int)idx; }
  }
  free(copy);
  return best_idx;
}

static int mtk_boost_lowest_index(void) {
  char b[16384];
  if (!read_file(MTK_OPP, b, sizeof b)) return mtk_opp_lowest_index_text(b);
  if (!read_file(MTK_OPP_V1, b, sizeof b)) return mtk_opp_lowest_index_text(b);
  return -1;
}

static void boost_restore_path(const char *p) {
  if (access(p, F_OK)) return;
  long orig;
  if (!journal_value(NODES_JOURNAL, p, &orig)) return;
  if (read_num(p) == orig) return;
  write_num(p, orig);
}

static void boost_off_apply(void) {
  if (!cfg.gpu_boost_off) return;
  int n = 0;
  /* Scene 语义：只压上限，不动 boost 源。
     上限由 GPU 百分比那条链路写 devfreq/max_freq；这里补档位与调速器参数。 */
  {
    struct { const char *path; long v; } kn[] = {
      {"/sys/class/kgsl/kgsl-3d0/devfreq/mod_percent", cfg.gpu_mod_pct},
      {"/sys/class/kgsl/kgsl-3d0/gmu/min_pwrlevel",   cfg.gmu_min_lvl},
      {"/sys/class/kgsl/kgsl-3d0/gmu/max_pwrlevel",   cfg.gmu_max_lvl},
    };
    for (size_t k = 0; k < sizeof kn / sizeof *kn; k++) {
      if (kn[k].v < 0) continue;
      if (access(kn[k].path, F_OK)) continue;
      if (read_num(kn[k].path) == kn[k].v) continue;
      if (!write_journaled(NODES_JOURNAL, kn[k].path, kn[k].v)) n++;
    }
  }
  /* max_pwrlevel：按 GPU 上限换算出档位（0 = 最高，数字越大越低） */
  {
    static const char *num_n = "/sys/class/kgsl/kgsl-3d0/num_pwrlevels";
    static const char *mx_n = "/sys/class/kgsl/kgsl-3d0/max_pwrlevel";
    long num = read_num(num_n);
    long pct = cfg.gpu_pct > 0 ? cfg.gpu_pct : 100;
    if (num > 1 && !access(mx_n, F_OK)) {
      long lv = (100 - pct) * (num - 1) / 100;
      if (lv < 0) lv = 0;
      if (lv > num - 1) lv = num - 1;
      if (read_num(mx_n) != lv && !write_journaled(NODES_JOURNAL, mx_n, lv)) n++;
    }
  }
  /* 天玑：把 boost 目标改成最低频档。表读不到就不写，不猜索引。 */
  if (!access(MTK_BOOST_NODE, F_OK)) {
    static int idx = -2;                     /* -2 = 还没算过 */
    if (idx == -2) idx = mtk_boost_lowest_index();
    long cur = read_num(MTK_BOOST_NODE);
    if (idx >= 0 && cur >= 0 && cur != idx) {
      if (!write_journaled(NODES_JOURNAL, MTK_BOOST_NODE, idx)) n++;
    }
  }
  /* Scene 语义：不关 boost 源、不改调速器，只压上限 */
  if (n) log("GPU Boost 已关闭（%d 个节点）", n);
}

/* 只还原模块真正改过的节点（账本里有才动），常态/交权都会调。 */
/* 崩溃残留的 boost 节点可能仍是 0，账本没了就没人还原。 */
static void boost_off_restore(void) {
  for (size_t i = 0; i < sizeof g_boost_nodes / sizeof *g_boost_nodes; i++)
    boost_restore_path(g_boost_nodes[i]);
  boost_restore_path("/sys/class/kgsl/kgsl-3d0/devfreq/mod_percent");
  boost_restore_path("/sys/class/kgsl/kgsl-3d0/gmu/min_pwrlevel");
  boost_restore_path("/sys/class/kgsl/kgsl-3d0/gmu/max_pwrlevel");
  boost_restore_path("/sys/class/kgsl/kgsl-3d0/max_pwrlevel");
  boost_restore_path(MTK_BOOST_NODE);
  boost_restore_path(KGSL_IDLE_TIMER);
  /* 调速器还原成原厂的（见 kgsl_pwr_extras 里的存盘） */
  static const char *gov_n = "/sys/class/kgsl/kgsl-3d0/devfreq/governor";
  static const char *gov_bak = SF_DATADIR "/gpu_gov.orig";
  char o[64] = {0};
  if (!access(gov_bak, F_OK) && !read_file(gov_bak, o, sizeof o) && o[0]) {
    write_str(gov_n, o);
    unlink(gov_bak);
  }
}

/* CPU Boost 中和（walt 输入/调度拉频源） */
static const char *g_cpu_boost_nodes[] = {
    /* 内核把 input_boost 收进子目录（一加 13 / ColorOS 16 实测） */
    "/proc/sys/walt/input_boost/input_boost_ms",
    /* 其他内核的平铺布局 */
    "/proc/sys/walt/input_boost_ms",
    "/proc/sys/walt/sched_per_task_boost",
    "/proc/sys/walt/sched_boost",
    /* 这三个"豁免天花板"开关是滑动掉帧式的耗电大户：开着时输入 boost
       不仅能拉高频率，还能突破我们写的上限，滑一下就是一次 3W 尖峰。 */
    "/proc/sys/walt/input_boost/ceiling_free_enable",
    "/proc/sys/walt/input_boost/cb_ceiling_free_enable",
    "/proc/sys/walt/input_boost/omrg_ceiling_free_enable",
};

static long g_boost_log_at = -600;

static void suppress_boost_apply(void) {
  int n = 0;
  for (size_t i = 0; i < sizeof g_cpu_boost_nodes / sizeof *g_cpu_boost_nodes; i++) {
    const char *p = g_cpu_boost_nodes[i];
    if (access(p, F_OK)) continue;
    if (read_num(p) == 0) continue;
    if (!write_journaled(NODES_JOURNAL, p, 0)) n++;
  }
  if (n) {
    long now = mono_sec();
    if (now - g_boost_log_at >= 600) {
      g_boost_log_at = now;
      log("CPU Boost 已中和（%d 个 walt 节点）", n);
    }
  }
}

static void suppress_boost_restore(void) {
  for (size_t i = 0; i < sizeof g_cpu_boost_nodes / sizeof *g_cpu_boost_nodes; i++)
    boost_restore_path(g_cpu_boost_nodes[i]);
}

/* 动态封顶的两档：0=最优解，1=风格中间档。 */
#define SUP_OPT     0
#define SUP_MID_LV  1
#define SUP_FLOOR_LV 2   /* 静置档：低载再降一档（V2.2 有，V2.5 删了） */
static int g_sup_level;     /* 0=最优解，1=风格中间档 */
static int sup_profile_level(void);

/* 任务组的 uclamp.min：把前台/系统的"最低性能请求"压到 0。 */
static const char *g_sup_uclamp_nodes[] = {
    "/dev/cpuctl/top-app/cpu.uclamp.min",
    "/dev/cpuctl/system/cpu.uclamp.min",
    "/dev/cpuctl/cpu/cpu.uclamp.min",
    "/dev/cpuctl/foreground/cpu.uclamp.min",
    "/dev/cpuctl/background/cpu.uclamp.min",
};

static void suppress_uclamp_apply(void) {
  int n = 0;
  for (size_t i = 0; i < sizeof g_sup_uclamp_nodes / sizeof *g_sup_uclamp_nodes; i++) {
    const char *p = g_sup_uclamp_nodes[i];
    if (access(p, F_OK)) continue;
    if (read_num(p) == 0) continue;
    if (!write_journaled(NODES_JOURNAL, p, 0)) n++;
  }
  if (n) log("调度下限已压低（%d 个 uclamp 节点）", n);
}

static void suppress_uclamp_restore(void) {
  for (size_t i = 0; i < sizeof g_sup_uclamp_nodes / sizeof *g_sup_uclamp_nodes; i++)
    boost_restore_path(g_sup_uclamp_nodes[i]);
}

/* 字符串账本：uclamp.max 回读是 "max"/"50.00"，cpuset 是 "0-5" */
static int str_journal_has(const char *file, const char *path) {
  FILE *f = fopen(file, "r");
  if (!f) return 0;
  char ln[640], p[512], v[64];
  int mode, hit = 0;
  while (fgets(ln, sizeof ln, f)) {
    if (sscanf(ln, "%511s %63s %o", p, v, &mode) != 3) continue;
    if (!strcmp(p, path)) { hit = 1; break; }
  }
  fclose(f);
  return hit;
}

static int str_journal_add(const char *file, const char *path, const char *val,
                           int mode) {
  FILE *f = fopen(file, "a");
  if (!f) return -1;
  fprintf(f, "%s %s %o\n", path, val, mode);
  fflush(f);
  fsync(fileno(f));
  fclose(f);
  return 0;
}

static int str_write_journaled(const char *file, const char *path,
                               const char *val) {
  if (access(path, F_OK)) return -1;
  if (!str_journal_has(file, path)) {
    char cur[64] = {0};
    if (read_file(path, cur, sizeof cur) || !cur[0]) return -1;
    if (str_journal_add(file, path, cur, read_mode(path))) return -1;
  }
  char now[64] = {0};
  if (!read_file(path, now, sizeof now) && !strcmp(now, val)) return 0;
  return write_str_perm(path, val);
}

static void str_restore_all(const char *file, const char *tag) {
  if (access(file, F_OK)) return;
  FILE *f = fopen(file, "r");
  if (!f) return;
  char ln[640], path[512], val[64];
  int mode, failed = 0, count = 0, wrote = 0;
  while (fgets(ln, sizeof ln, f)) {
    if (sscanf(ln, "%511s %63s %o", path, val, &mode) != 3) continue;
    if (access(path, F_OK)) { failed = 1; continue; }
    char now[64] = {0};
    /* 已经是目标值就别再写（原来每拍都写一遍，还打一行"已还原"） */
    if (!read_file(path, now, sizeof now) && !strcmp(now, val)) {
      count++;
      continue;
    }
    if (write_str(path, val)) {
      failed = 1;
    } else if (read_file(path, now, sizeof now) || strcmp(now, val)) {
      write_str(path, val);          /* 平台接管：重试一次，不计失败 */
    } else {
      wrote++;
    }
    count++;
  }
  fclose(f);
  if (failed) {
    log("WARN %s 未完全还原，保留账本下次重试", tag);
    return;
  }
  unlink(file);
  if (wrote) log("%s 已还原 %d 个节点", tag, wrote);
}

/* 任务组 uclamp.max：动态封顶的第二层，只压上限、不抬下限。 */
#define UCLAMP_JOURNAL RUN_DIR "/uclamp.saved"
static const struct {
  const char *path;
  int sav;    /* 省电风格 = Lucky powersave */
  int bal;    /* 均衡风格 = Lucky balance */
} g_sup_umax_nodes[] = {
    /* 数值照搬 Lucky V5.1 的 SM8750.json：
          powersave 60/40/20、balance 70/50/30。
       它不分档位，开了压制就一直有效——比我们原来"跟着三档换列"更稳定，
       也躲开了"归零档到底该用哪列"的争论。 */
    { "/dev/cpuctl/top-app/cpu.uclamp.max", 60, 70 },
    { "/dev/cpuctl/foreground/cpu.uclamp.max", 40, 50 },
    { "/dev/cpuctl/dex2oat/cpu.uclamp.max", 20, 30 },
    /* background / system-background 已拆成常驻项（BG_LIGHT） */
};

static int uclamp_scale_of_text(const char *b) {
  if (!b || !b[0]) return 0;
  if (!strcmp(b, "max")) return 100;
  char *end;
  double v = strtod(b, &end);
  if (end == b) return 0;
  return v > 100.0 ? 1024 : 100;
}

static int uclamp_max_scale(const char *path) {
  char b[64] = {0};
  if (read_file(path, b, sizeof b)) return 0;
  trim(b);
  return uclamp_scale_of_text(b);
}

static int uclamp_val_eq(const char *a, const char *b) {
  if (!strcmp(a, b)) return 1;
  char *ea, *eb;
  double da = strtod(a, &ea), db = strtod(b, &eb);
  if (ea == a || eb == b) return 0;
  double d = da > db ? da - db : db - da;
  return d < 0.01;
}

static int uclamp_max_write(const char *path, const char *val) {
  if (access(path, F_OK)) return -1;
  if (!str_journal_has(UCLAMP_JOURNAL, path)) {
    char cur[64] = {0};
    if (read_file(path, cur, sizeof cur) || !cur[0]) return -1;
    if (str_journal_add(UCLAMP_JOURNAL, path, cur, read_mode(path))) return -1;
  }
  char now[64] = {0};
  if (!read_file(path, now, sizeof now) && uclamp_val_eq(now, val)) return 0;
  return write_str(path, val);
}

/* uclamp 的挂载点各 ROM 不一样：cgroup v1 在 /dev/cpuctl/<组>/cpu.uclamp.max，
 * 少数内核是 <组>/uclamp.max；Android 12+ 有些机型已经挪到 /sys/fs/cgroup。
 * 按顺序挑第一条存在的，缓存下来，避免每拍四次 access。 */
static const char *uclamp_pick(const char *primary) {
  static char cache[8][96];
  static const char *memo[8];
  static int n;
  for (int i = 0; i < n; i++) if (memo[i] == primary) return cache[i];
  if (n >= 8) return primary;
  /* primary 形如 /dev/cpuctl/top-app/cpu.uclamp.max */
  const char *grp = strstr(primary, "/cpuctl/");
  if (!grp) return primary;
  grp += 8;
  const char *slash = strchr(grp, '/');
  if (!slash) return primary;
  char g[32];
  size_t len = (size_t)(slash - grp);
  if (len >= sizeof g) return primary;
  memcpy(g, grp, len);
  g[len] = 0;
  static const char *tmpl[] = {
      "/dev/cpuctl/%s/cpu.uclamp.max", "/dev/cpuctl/%s/uclamp.max",
      "/sys/fs/cgroup/%s/cpu.uclamp.max", "/sys/fs/cgroup/%s/uclamp.max",
  };
  for (size_t k = 0; k < sizeof tmpl / sizeof *tmpl; k++) {
    char buf[96];
    snprintf(buf, sizeof buf, tmpl[k], g);
    if (!access(buf, F_OK)) {
      snprintf(cache[n], sizeof cache[n], "%s", buf);
      memo[n] = primary;
      n++;
      return cache[n - 1];
    }
  }
  return primary;
}

static void suppress_uclamp_max_apply(void) {
  static int scale_mem[sizeof g_sup_umax_nodes / sizeof *g_sup_umax_nodes];
  static long log_at = -600;
  int n = 0;
  for (size_t i = 0; i < sizeof g_sup_umax_nodes / sizeof *g_sup_umax_nodes; i++) {
    const char *p = uclamp_pick(g_sup_umax_nodes[i].path);
    if (!p || access(p, F_OK)) continue;
    if (!scale_mem[i]) scale_mem[i] = uclamp_max_scale(p);
    int scale = scale_mem[i];
    if (!scale) continue;
    /* 按压制风格取，不看档位（Lucky 的做法）：压制开着就一直有软上限。 */
    int pct = (cfg.sup_style == 1) ? g_sup_umax_nodes[i].sav
                                   : g_sup_umax_nodes[i].bal;
    int ovr = i == 0 ? cfg.uclamp_top : i == 1 ? cfg.uclamp_fg
              : i == 2 ? cfg.uclamp_dex : 0;
    if (ovr > 0) pct = ovr;
    char want[24];
    if (scale == 100) snprintf(want, sizeof want, "%d", pct);
    else snprintf(want, sizeof want, "%ld", (pct * 1024L + 50) / 100);
    if (!uclamp_max_write(p, want)) n++;
  }
  if (n) {
    long now = mono_sec();
    if (now - log_at >= 600) {
      log_at = now;
      log("动态封顶：uclamp 上限已压（%d 个节点）", n);
    }
  }
}

static void suppress_uclamp_max_restore(void) {
  str_restore_all(UCLAMP_JOURNAL, "uclamp.max");
}

/* 后台分组常驻轻压制（与动态封顶解耦） */
#define BGCG_JOURNAL RUN_DIR "/bgcgroup.saved"

static const struct { const char *path; int pct; } g_bg_umax[] = {
    { "/dev/cpuctl/background/cpu.uclamp.max", 50 },
    { "/dev/cpuctl/system-background/cpu.uclamp.max", 60 },
};

/* 读 "0-3,5" 成位图；格式不认识返回 0（调用处不动节点）。 */
static int cpulist_parse(const char *s, unsigned char *set, int n) {
  memset(set, 0, (size_t)n);
  int any = 0;
  const char *p = s;
  while (*p) {
    while (*p == ',' || *p == ' ' || *p == '\n' || *p == '\t') p++;
    if (!*p) break;
    if (!isdigit((unsigned char)*p)) return 0;
    char *end;
    long a = strtol(p, &end, 10);
    if (end == p) return 0;
    long b = a;
    p = end;
    if (*p == '-') {
      p++;
      if (!isdigit((unsigned char)*p)) return 0;
      b = strtol(p, &end, 10);
      if (end == p) return 0;
      p = end;
    }
    if (a < 0 || b < a || b >= n) return 0;
    for (long i = a; i <= b; i++) set[i] = 1;
    any = 1;
    if (*p && *p != ',' && *p != ' ' && *p != '\n' && *p != '\t') return 0;
  }
  return any;
}

static void cpulist_format(const unsigned char *set, int n, char *out, size_t cap) {
  size_t o = 0;
  out[0] = 0;
  for (int i = 0; i < n;) {
    if (!set[i]) { i++; continue; }
    int j = i;
    while (j + 1 < n && set[j + 1]) j++;
    int w = (i == j) ? snprintf(out + o, cap - o, "%s%d", o ? "," : "", i)
                     : snprintf(out + o, cap - o, "%s%d-%d", o ? "," : "", i, j);
    if (w < 0 || (size_t)w >= cap - o) { out[0] = 0; return; }
    o += (size_t)w;
    i = j + 1;
  }
}

/* 后台掩码 = 现有掩码 ∩ 最低频簇。某台厂商已经把 background 压到 */
static int bg_cpus_mask(char *out, size_t n) {
  if (g_ladder_m < 2) return 0;
  struct policy raw[MAX_POLICY];
  int nr = detect_policies_raw(raw);
  if (nr < 2) return 0;
  long low = raw[0].hw_max;
  int low_no = raw[0].pol_no;
  for (int i = 1; i < nr; i++)
    if (raw[i].hw_max > 0 && raw[i].hw_max < low) {
      low = raw[i].hw_max;
      low_no = raw[i].pol_no;
    }
  unsigned char lowset[MAX_CORES], cur[MAX_CORES], res[MAX_CORES];
  memset(lowset, 0, sizeof lowset);
  for (int c = 0; c < MAX_CORES; c++) {
    if (!core_exists(c)) continue;
    if (core_policy_of(c) == low_no) lowset[c] = 1;
  }
  char b[128] = {0};
  if (read_file("/dev/cpuset/background/cpus", b, sizeof b)) return 0;
  trim(b);
  if (!cpulist_parse(b, cur, MAX_CORES)) return 0;
  int any = 0;
  for (int c = 0; c < MAX_CORES; c++) {
    res[c] = lowset[c] && cur[c];
    any |= res[c];
  }
  if (!any) return 0;
  cpulist_format(res, MAX_CORES, out, n);
  return out[0] != 0;
}

static void bg_light_restore(void) {
  str_restore_all(BGCG_JOURNAL, "后台分组");
}

/* uclamp 回读是 "50.00"/"max"，字符串账本按原样比会永远“不相等”。 */
static int bg_uclamp_write(const char *path, const char *val) {
  if (access(path, F_OK)) return -1;
  if (!str_journal_has(BGCG_JOURNAL, path)) {
    char cur[64] = {0};
    if (read_file(path, cur, sizeof cur) || !cur[0]) return -1;
    if (str_journal_add(BGCG_JOURNAL, path, cur, read_mode(path))) return -1;
  }
  char now[64] = {0};
  if (!read_file(path, now, sizeof now)) {
    trim(now);
    if (uclamp_val_eq(now, val)) return 0;
  }
  return write_str_perm(path, val) == 0 ? 1 : -1;
}

static int g_cpuset_static, g_cpuset_bg_cfg;

/* ── WiFi 省电（node 优先；auto = 不动/还原）── */
#define WIFI_PS_NODE "/sys/module/wlan/parameters/wlan_pm"
#define WIFI_PS_JOURNAL RUN_DIR "/wifi_ps.saved"
static void wifi_ps_apply(void) {
  if (access(WIFI_PS_NODE, F_OK)) return;
  if (cfg.wifi_ps == 0) { str_restore_all(WIFI_PS_JOURNAL, "WiFi 省电"); return; }
  const char *v = cfg.wifi_ps == 1 ? "on" : "off";
  str_write_journaled(WIFI_PS_JOURNAL, WIFI_PS_NODE, v);
}

/* ── 游戏态自动免打扰（settings zen_mode；默认关）── */
static int g_dnd_engaged, g_dnd_saved_valid, g_dnd_saved;

static int dnd_read_zen(void) {
  FILE *f = popen("/system/bin/settings get global zen_mode 2>/dev/null", "r");
  if (!f) return -1;
  char b[32] = {0};
  size_t n = fread(b, 1, sizeof b - 1, f);
  pclose(f);
  if (!n) return -1;
  for (size_t i = 0; i < n; i++)
    if (b[i] == '\n' || b[i] == '\r') { b[i] = 0; break; }
  if (!strcmp(b, "null")) return 0;
  return atoi(b);
}

static int dnd_write_zen(int mode) {
  char cmd[96];
  snprintf(cmd, sizeof cmd, "/system/bin/settings put global zen_mode %d", mode);
  FILE *f = popen(cmd, "r");
  if (!f) return 0;
  return pclose(f) == 0;
}

static void dnd_engage(void) {
  if (!cfg.game_dnd || g_dnd_engaged) return;
  int cur = dnd_read_zen();
  if (cur < 0) return;                 /* 读不到就别乱改 */
  if (cur == 1) { g_dnd_engaged = 1; g_dnd_saved_valid = 0; return; }
  if (!dnd_write_zen(1)) return;
  g_dnd_saved = cur;
  g_dnd_saved_valid = 1;
  g_dnd_engaged = 1;
  log("游戏免打扰：zen_mode %d → 1", cur);
}

static void dnd_release(void) {
  if (!g_dnd_engaged) return;
  if (g_dnd_saved_valid) {
    dnd_write_zen(g_dnd_saved);
    log("游戏免打扰：还原 zen_mode %d", g_dnd_saved);
  }
  g_dnd_engaged = 0;
  g_dnd_saved_valid = 0;
}

#define IDLE_UCL_JOURNAL RUN_DIR "/idle_uclamp.saved"

/* 息屏(DEEP_IDLE)把 background 组 uclamp.max 压到 18%（ASB V64）：
   只是给调度器一个"别为看不见的同步任务要三成峰值算力"的上限，不抬任何组。 */
static void idle_uclamp_apply(void) {
  if (cfg.idle_uclamp <= 0 || cfg.idle_uclamp >= 100) return;
  for (size_t i = 0; i < sizeof g_bg_umax / sizeof *g_bg_umax; i++) {
    const char *p = g_bg_umax[i].path;
    if (access(p, F_OK)) continue;
    int scale = uclamp_max_scale(p);
    if (!scale) continue;
    char want[24];
    if (scale == 100) snprintf(want, sizeof want, "%d", cfg.idle_uclamp);
    else snprintf(want, sizeof want, "%ld", (cfg.idle_uclamp * 1024L + 50) / 100);
    char cur[64] = {0};
    if (!read_file(p, cur, sizeof cur)) {
      trim(cur);
      if (strcmp(cur, "max")) {
        char *ce, *we;
        double d = strtod(cur, &ce);
        double target = strtod(want, &we);
        if (ce != cur && we != want && d <= target) continue;   /* 只压不抬 */
      }
    }
    str_write_journaled(IDLE_UCL_JOURNAL, p, want);
  }
}

static void idle_uclamp_restore(void) {
  str_restore_all(IDLE_UCL_JOURNAL, "熄屏 uclamp");
}

static void bg_light_apply(void) {
  if (!cfg.bg_light) { bg_light_restore(); return; }
  int n = 0;
  for (size_t i = 0; i < sizeof g_bg_umax / sizeof *g_bg_umax; i++) {
    const char *p = g_bg_umax[i].path;
    if (access(p, F_OK)) continue;
    int scale = uclamp_max_scale(p);
    if (!scale) continue;
    char want[24];
    if (scale == 100) snprintf(want, sizeof want, "%d", g_bg_umax[i].pct);
    else snprintf(want, sizeof want, "%ld", (g_bg_umax[i].pct * 1024L + 50) / 100);
    /* 只降不升：厂商已经把上限压得比目标更低就保持原样。 */
    char cur[64] = {0};
    if (!read_file(p, cur, sizeof cur)) {
      trim(cur);
      if (strcmp(cur, "max")) {
        char *ce, *we;
        double d = strtod(cur, &ce);
        double target = strtod(want, &we);
        if (ce != cur && we != want && d < target) continue;
      }
    }
    if (bg_uclamp_write(p, want) > 0) n++;
  }
  char mask[64];
  if (!g_cpuset_bg_cfg && bg_cpus_mask(mask, sizeof mask)) {
    const char *p = "/dev/cpuset/background/cpus";
    char cur[64] = {0};
    int same = !read_file(p, cur, sizeof cur);
    if (same) {
      trim(cur);
      same = !strcmp(cur, mask);
    }
    if (!same && !str_write_journaled(BGCG_JOURNAL, p, mask)) n++;
  }
  /* 同一批节点连续收口不重复打（原来每次 apply 都打一行） */
  if (n) {
    static int told_n = -1;
    if (told_n != n) {
      told_n = n;
      log("后台分组已收口（%d 个节点）", n);
    }
  }
}

/* cpuset 前后台分区（随动态封顶的中间/地板档） */
#define CPUSET_JOURNAL RUN_DIR "/cpuset.saved"
#define CPUSET_GROUPS  5
static const char *g_cpuset_dirs[CPUSET_GROUPS] = {
    "top-app", "foreground", "background", "system-background", "restricted",
};
static char g_cpuset_mask[3][CPUSET_GROUPS][64];
static unsigned g_cpuset_seen[3];

static int cpuset_group_idx(const char *s) {
  if (!strcmp(s, "top")) return 0;
  if (!strcmp(s, "fg")) return 1;
  if (!strcmp(s, "bg")) return 2;
  if (!strcmp(s, "sysbg")) return 3;
  if (!strcmp(s, "restricted")) return 4;
  return -1;
}

/* 只接受 0-7 / 0-1,5-6 这类 CPU 列表；数据文件写错就整行忽略。 */
static int cpuset_mask_valid(const char *s) {
  if (!s || !*s) return 0;
  const char *p = s;
  while (*p) {
    char *end;
    long a = strtol(p, &end, 10);
    if (end == p || a < 0 || a > 1023) return 0;
    p = end;
    if (*p == '-') {
      p++;
      long b = strtol(p, &end, 10);
      if (end == p || b < a || b > 1023) return 0;
      p = end;
    }
    if (*p == ',') {
      p++;
      if (!*p) return 0;
      continue;
    }
    if (*p) return 0;
  }
  return 1;
}

/* cpuset_<top|fg|bg|sysbg>_lv1/lv2=<mask> */
static int cpuset_parse_line(const char *line, int *level, int *group,
                             char *mask, size_t n) {
  if (!line || strncmp(line, "cpuset_", 7)) return 0;
  const char *p = line + 7;
  const char *sep = strstr(p, "_lv");
  if (!sep || sep == p || (sep[3] != '0' && sep[3] != '1' && sep[3] != '2') ||
      sep[4] != '=')
    return 0;
  char g[16];
  size_t gl = (size_t)(sep - p);
  if (gl >= sizeof g) return 0;
  memcpy(g, p, gl);
  g[gl] = 0;
  int gi = cpuset_group_idx(g);
  if (gi < 0) return 0;
  const char *v = sep + 5;
  if (!cpuset_mask_valid(v)) return 0;
  snprintf(mask, n, "%s", v);
  *level = sep[3] - '0';
  *group = gi;
  return 1;
}

static int cpuset_write_journaled(const char *path, const char *mask) {
  if (!cpuset_mask_valid(mask)) return -1;
  return str_write_journaled(CPUSET_JOURNAL, path, mask);
}

/* 统一掩码可能引用本机不存在的 CPU；写到 cpuset 前按 present 裁掉。 */
static int cpuset_clip_present(const char *mask, char *out, size_t n) {
  char pres[128] = {0};
  unsigned char want[MAX_CORES], have[MAX_CORES], res[MAX_CORES];
  if (read_file("/sys/devices/system/cpu/present", pres, sizeof pres) ||
      !cpulist_parse(mask, want, MAX_CORES) ||
      !cpulist_parse(pres, have, MAX_CORES)) {
    snprintf(out, n, "%s", mask);
    return out[0] != 0;
  }
  int any = 0;
  for (int c = 0; c < MAX_CORES; c++) {
    res[c] = want[c] && have[c];
    any |= res[c];
  }
  if (!any) return 0;
  cpulist_format(res, MAX_CORES, out, n);
  return out[0] != 0;
}

static int cpuset_apply_level(int level) {
  static long log_at = -600;
  if (level < 0 || level > 2) return 0;
  int n = 0;
  for (int g = 0; g < CPUSET_GROUPS; g++) {
    /* 动态配置仍让 BG_LIGHT 管 background；同值静态配置则一起写。 */
    if (g == 2 && !g_cpuset_static) continue;
    if (!(g_cpuset_seen[level] & (1u << g))) continue;
    char path[160], mask[64];
    snprintf(path, sizeof path, "/dev/cpuset/%s/cpus", g_cpuset_dirs[g]);
    if (access(path, F_OK)) continue;
    if (!cpuset_clip_present(g_cpuset_mask[level][g], mask, sizeof mask)) continue;
    /* 节点值已经和目标一样就别写了：反复重写 cpuset 会触发全核线程迁移，
       日志里 2 小时刷了 150+ 次，抖音这种前台场景很容易被拖死。 */
    {
      char cur[64] = {0};
      if (!read_file(path, cur, sizeof cur)) {
        trim(cur);
        if (!strcmp(cur, mask)) continue;
      }
    }
    if (!cpuset_write_journaled(path, mask)) n++;
  }
  if (n) {
    long now = mono_sec();
    if (now - log_at >= 600) {
      log_at = now;
      log("cpuset 分区已应用（%d 个节点）", n);
    }
  }
  return n;
}

static void cpuset_restore_all(void) {
  str_restore_all(CPUSET_JOURNAL, "cpuset");
}

/* 三档掩码完全相同的配置视为常态静态亲和性；bg 也由这里统一覆盖。 */
static void cpuset_finalize(void) {
  int any = 0, same = 1, bg_seen = 0;
  for (int g = 0; g < CPUSET_GROUPS; g++) {
    int first = -1;
    for (int lv = 0; lv < 3; lv++) {
      if (!(g_cpuset_seen[lv] & (1u << g))) continue;
      any = 1;
      if (first < 0) first = lv;
      else if (strcmp(g_cpuset_mask[lv][g], g_cpuset_mask[first][g])) same = 0;
    }
    if (g == 2 && first >= 0) bg_seen = 1;
  }
  g_cpuset_static = any && same;
  g_cpuset_bg_cfg = g_cpuset_static && bg_seen;
}

static void sort_ids(int *v, int n) {
  for (int i = 1; i < n; i++) {
    int x = v[i], j = i - 1;
    while (j >= 0 && v[j] > x) { v[j + 1] = v[j]; j--; }
    v[j + 1] = x;
  }
}

static void mask_from_ids(const int *v, int n, char *out, size_t cap) {
  unsigned char bits[MAX_CORES];
  memset(bits, 0, sizeof bits);
  for (int i = 0; i < n; i++)
    if (v[i] >= 0 && v[i] < MAX_CORES) bits[v[i]] = 1;
  cpulist_format(bits, MAX_CORES, out, cap);
}

/* 纯函数：从拓扑生成 top/fg/restricted/sysbg/bg 五组掩码。 */
static void cpuset_masks_from_topo(const struct topo_entry *t, int n,
                                   char *topmask, char *fgmask, char *sysmask,
                                   char *bgmask, char *rmask, size_t cap) {
  int all[MAX_CORES], fg[MAX_CORES], low[MAX_CORES];
  int na = 0, nf = 0, nl = 0;
  for (int i = 0; i < n; i++) {
    all[na++] = t[i].cpu;
    if (t[i].tier == 0) continue;
    fg[nf++] = t[i].cpu;
  }
  if (!nf) { for (int i = 0; i < na; i++) fg[nf++] = all[i]; }
  /* 低档不足 4 核时用次低档补齐，Tensor G5/G6 这类 2 小核机型
     不再让后台组只剩 2 核，也不把 BIG 放进后台。 */
  for (int tier = 3; tier >= 1 && nl < 4; tier--)
    for (int i = 0; i < n && nl < 4; i++)
      if (t[i].tier == tier) low[nl++] = t[i].cpu;
  if (!nl) { for (int i = 0; i < na; i++) low[nl++] = all[i]; }
  sort_ids(all, na);
  sort_ids(fg, nf);
  sort_ids(low, nl);
  mask_from_ids(all, na, topmask, cap);
  mask_from_ids(fg, nf, fgmask, cap);
  snprintf(rmask, cap, "%s", fgmask);
  mask_from_ids(low, nl < 4 ? nl : 4, sysmask, cap);
  mask_from_ids(low, nl < 3 ? nl : 3, bgmask, cap);
}

/* 按 policy 的档位生成所有芯片共用的常态亲和性。 */
static void cpuset_build_dynamic(void) {
  struct topo_entry t[MAX_CORES];
  int n = topo_load(t, MAX_CORES, NULL);
  if (n <= 0) n = topo_collect(t, MAX_CORES, NULL);
  if (n <= 0) return;
  char topmask[64], fgmask[64], sysmask[64], bgmask[64], rmask[64];
  cpuset_masks_from_topo(t, n, topmask, fgmask, sysmask, bgmask, rmask,
                         sizeof topmask);
  for (int lv = 0; lv < 3; lv++) {
    snprintf(g_cpuset_mask[lv][0], 64, "%s", topmask);
    snprintf(g_cpuset_mask[lv][1], 64, "%s", fgmask);
    snprintf(g_cpuset_mask[lv][2], 64, "%s", bgmask);
    snprintf(g_cpuset_mask[lv][3], 64, "%s", sysmask);
    snprintf(g_cpuset_mask[lv][4], 64, "%s", rmask);
    g_cpuset_seen[lv] = (1u << CPUSET_GROUPS) - 1;
  }
  g_cpuset_static = 1;
  g_cpuset_bg_cfg = 1;
  log("cpuset 动态亲和性：%d 核；top=%s fg=%s restricted=%s sysbg=%s bg=%s",
      n, topmask, fgmask, rmask, sysmask, bgmask);
}

/* 调速器                                                             */

static struct policy g_pol[MAX_POLICY];
static int g_npol;

static int prime_cluster_busy(const int *sum, const int *cnt) {
  if (g_npol <= 0) return -1;
  long best_hw = -1;
  int best_pol = -1;
  for (int i = 0; i < g_npol; i++) {
    if (g_pol[i].hw_max > best_hw) {
      best_hw = g_pol[i].hw_max;
      best_pol = g_pol[i].pol_no;
    }
  }
  if (best_pol < 0 || best_pol >= MAX_CORES || cnt[best_pol] <= 0) return -1;
  return sum[best_pol] / cnt[best_pol];
}

/* 智能模式快降判据：每个簇的当前频率都低于自己封顶的一半。 */
static int clusters_below_half(void) {
  if (g_npol <= 0) return 0;
  for (int i = 0; i < g_npol; i++) {
    if (g_pol[i].cap <= 0) return 0;
    char path[256];
    snprintf(path, sizeof path, "%s/scaling_cur_freq", g_pol[i].dir);
    if (!freq_below_half(read_num(path), g_pol[i].cap)) return 0;
  }
  return 1;
}
/* 未去重的原始 policy 列表：hispeed 数据按 cluster 序号写 */
static struct policy g_polraw[MAX_POLICY];
static int g_nraw;

/* CPU 封顶第二道锁（MTK PPM / 高通 msm_performance） */
static int g_ppm_ok;        /* /proc/ppm 存在、enabled、节点可读 */
static int g_ppm_enabled;   /* /proc/ppm/enabled 里读到 enabled */
static int g_ppm_lines;     /* PPM 硬限节点里读到的 cluster 行数 */
static int g_msm_ok;        /* msm_performance 节点可读可写 */
static char g_msm_max_path[128];

static long g_ppm_orig[MAX_POLICY];
static long g_ppm_last[MAX_POLICY];
static unsigned g_ppm_has_orig, g_ppm_has_last;  /* bit idx */
static char g_msm_orig[1024], g_msm_last[1024];
static int g_msm_has_orig, g_msm_has_last;

/* 0 和 -1 在 PPM/msm 里都表示“没有限制”，比较时当成无穷大。 */
static long be_eff(long v) { return v > 0 ? v : (1L << 60); }

static const char *cap_backend_name(int be) {
  switch (be) {
    case CAP_BE_PPM: return "ppm";
    case CAP_BE_MSM: return "msm";
    default: return "sysfs";
  }
}

/* 从 PPM 硬限节点里找某个 cluster 的当前值。返回 1=找到，0=没有该行 */
static int ppm_read_value(int idx, long *out) {
  char b[2048];
  if (read_file(PPM_MAX_NODE, b, sizeof b)) return -1;
  char *save = NULL;
  for (char *ln = strtok_r(b, "\n", &save); ln; ln = strtok_r(NULL, "\n", &save)) {
    int id = -1;
    long v = 0;
    if (sscanf(ln, "%d %ld", &id, &v) == 2 && id == idx) {
      *out = v;
      return 1;
    }
  }
  return 0;
}

static int ppm_count_lines(void) {
  char b[2048];
  if (read_file(PPM_MAX_NODE, b, sizeof b)) return 0;
  int n = 0;
  char *save = NULL;
  for (char *ln = strtok_r(b, "\n", &save); ln; ln = strtok_r(NULL, "\n", &save)) {
    int id = -1;
    long v = 0;
    if (sscanf(ln, "%d %ld", &id, &v) == 2) n++;
  }
  return n;
}

static int ppm_write_value(int idx, long val) {
  char b[64];
  snprintf(b, sizeof b, "%d %ld\n", idx, val);
  return write_text(PPM_MAX_NODE, b);
}

/* ppm.saved：每个 cluster 的原值。只在第一次写某个 cluster 时落盘 */
static void ppm_journal_save(void) {
  char b[1024];
  b[0] = 0;
  size_t n = 0;
  for (int i = 0; i < MAX_POLICY; i++) {
    if (!(g_ppm_has_orig & (1u << i))) continue;
    if (n >= sizeof b) break;
    int w = snprintf(b + n, sizeof b - n, "%d %ld\n", i, g_ppm_orig[i]);
    if (w < 0) break;
    n += (size_t)w;
    if (n >= sizeof b) break;
  }
  char tmp[sizeof PPM_JOURNAL + 8];
  snprintf(tmp, sizeof tmp, "%s.tmp", PPM_JOURNAL);
  if (write_text_file(tmp, b) == 0) rename(tmp, PPM_JOURNAL);
}

static void ppm_journal_load(void) {
  memset(g_ppm_orig, 0, sizeof g_ppm_orig);
  g_ppm_has_orig = 0;
  FILE *f = fopen(PPM_JOURNAL, "r");
  if (!f) return;
  int idx;
  long v;
  while (fscanf(f, "%d %ld", &idx, &v) == 2)
    if (idx >= 0 && idx < MAX_POLICY) {
      g_ppm_orig[idx] = v;
      g_ppm_has_orig |= 1u << idx;
    }
  fclose(f);
}

/* ppm.last 放在 tmpfs：每次写 PPM 都更新，崩溃后还能判断“这个值是不是 */
static void ppm_last_save(void) {
  char b[1024];
  b[0] = 0;
  size_t n = 0;
  for (int i = 0; i < MAX_POLICY; i++) {
    if (!(g_ppm_has_last & (1u << i))) continue;
    if (n >= sizeof b) break;
    int w = snprintf(b + n, sizeof b - n, "%d %ld\n", i, g_ppm_last[i]);
    if (w < 0) break;
    n += (size_t)w;
    if (n >= sizeof b) break;
  }
  char tmp[sizeof PPM_LAST + 8];
  snprintf(tmp, sizeof tmp, "%s.tmp", PPM_LAST);
  if (write_text_file(tmp, b) == 0) rename(tmp, PPM_LAST);
}

static void ppm_last_load(void) {
  memset(g_ppm_last, 0, sizeof g_ppm_last);
  g_ppm_has_last = 0;
  FILE *f = fopen(PPM_LAST, "r");
  if (!f) return;
  int idx;
  long v;
  while (fscanf(f, "%d %ld", &idx, &v) == 2)
    if (idx >= 0 && idx < MAX_POLICY) {
      g_ppm_last[idx] = v;
      g_ppm_has_last |= 1u << idx;
    }
  fclose(f);
}

static void ppm_note_orig(int idx, long orig) {
  if (g_ppm_has_orig & (1u << idx)) return;
  g_ppm_orig[idx] = orig;
  g_ppm_has_orig |= 1u << idx;
  ppm_journal_save();
}

static void ppm_note_last(int idx, long val) {
  g_ppm_last[idx] = val;
  g_ppm_has_last |= 1u << idx;
  ppm_last_save();
}

/* 恢复 PPM：clean=1 时连原值账本一起删（停用/卸载） */
static int ppm_restore_all(int clean) {
  int failed = 0, restored = 0;
  for (int i = 0; i < MAX_POLICY; i++) {
    if (!(g_ppm_has_orig & (1u << i))) continue;
    long cur = 0;
    int rr = ppm_read_value(i, &cur);
    if (rr < 0) {
      failed = 1;
      continue;
    }
    int ours = 0;
    if (g_ppm_has_last & (1u << i)) {
      ours = (rr == 1 && cur == g_ppm_last[i]);
    } else {
      /* 重启后 tmpfs 的 last 没了：我们只会把上限压低，所以“当前比原值低” */
      ours = (rr == 1 && be_eff(cur) < be_eff(g_ppm_orig[i]));
    }
    if (!ours) {
      if (g_ppm_has_last & (1u << i)) {
        log("PPM %d: 保留厂商值 %ld（模块最后写入 %ld）",
            i, cur, g_ppm_last[i]);
        g_ppm_has_last &= ~(1u << i);
      }
      continue;
    }
    if (ppm_write_value(i, g_ppm_orig[i]) == 0) {
      long got = 0;
      if (ppm_read_value(i, &got) == 1 && be_eff(got) == be_eff(g_ppm_orig[i])) {
        restored++;
        g_ppm_has_last &= ~(1u << i);
        log("PPM %d: 已恢复原值 %ld", i, g_ppm_orig[i]);
      } else {
        failed = 1;
      }
    } else {
      failed = 1;
    }
  }
  if (restored) ppm_last_save();
  if (clean) {
    if (failed) {
      log("WARN PPM 恢复未完成，保留 ppm.saved 下次重试");
    } else {
      unlink(PPM_JOURNAL);
      unlink(PPM_LAST);
      g_ppm_has_orig = 0;
      g_ppm_has_last = 0;
    }
  }
  return failed ? -1 : 0;
}

static void ppm_apply(struct policy *p, long want) {
  if (!p || p->be != CAP_BE_PPM || p->ppm_idx < 0 || p->be_fail >= 3) return;
  long cur = 0;
  int rr = ppm_read_value(p->ppm_idx, &cur);
  if (rr < 0) {
    if (p->be_fail++ == 0)
      log("PPM %d: 读取失败，本簇回退 sysfs", p->ppm_idx);
    return;
  }
  if (rr == 0) {
    /* 节点里没有这一行：先按“无限制”记原值，写入后再看能不能读到。 */
    cur = -1;
  }
  if (p->be_last <= 0) ppm_note_orig(p->ppm_idx, cur);
  int ours = 0;
  if (cur == want) {
    ppm_note_last(p->ppm_idx, cur);
    p->be_last = cur;
    return;
  }
  if (be_eff(cur) > be_eff(want)) {
    ours = 1;                       /* 当前比目标高：压回去 */
  } else if (p->be_last > 0 && cur == p->be_last && want > p->be_last) {
    ours = 1;                       /* 是自己的帽，允许放宽 */
  }
  if (!ours) return;                /* 厂商压得更低：保留 */
  if (ppm_write_value(p->ppm_idx, want)) {
    if (p->be_fail++ == 0)
      log("PPM %d: 写入 %ld 失败，本簇回退 sysfs", p->ppm_idx, want);
    return;
  }
  long got = 0;
  int gr = ppm_read_value(p->ppm_idx, &got);
  if (gr != 1 || be_eff(got) > be_eff(want)) {
    if (p->be_fail++ == 0)
      log("PPM %d: 写入 %ld 未生效（回读 %ld）", p->ppm_idx, want, got);
    return;
  }
  p->be_fail = 0;
  p->be_last = got;
  ppm_note_last(p->ppm_idx, got);
}

/* 高通 msm_performance */
static void msm_journal_save(void) {
  char tmp[sizeof MSM_JOURNAL + 8];
  snprintf(tmp, sizeof tmp, "%s.tmp", MSM_JOURNAL);
  if (write_text_file(tmp, g_msm_orig) == 0) rename(tmp, MSM_JOURNAL);
}

static void msm_last_save(void) {
  char tmp[sizeof MSM_LAST + 8];
  snprintf(tmp, sizeof tmp, "%s.tmp", MSM_LAST);
  if (write_text_file(tmp, g_msm_last) == 0) rename(tmp, MSM_LAST);
}

static void msm_journal_load(void) {
  g_msm_has_orig = !access(MSM_JOURNAL, F_OK);
  if (g_msm_has_orig) {
    if (read_file(MSM_JOURNAL, g_msm_orig, sizeof g_msm_orig))
      g_msm_orig[0] = 0;
  }
  g_msm_has_last = !access(MSM_LAST, F_OK);
  if (g_msm_has_last) {
    if (read_file(MSM_LAST, g_msm_last, sizeof g_msm_last))
      g_msm_last[0] = 0;
  }
}

static int msm_read_current(char *buf, size_t cap) {
  if (read_file(g_msm_max_path, buf, cap)) {
    buf[0] = 0;
    return access(g_msm_max_path, F_OK) == 0 ? 0 : -1;
  }
  return 0;
}

/* 厂商 CPU 上限 / 本机硬件上限；只做诊断，不抢写。 */
static int g_hr_dead_n;
static int vendor_headroom(int *valid, int *soft, int *hard) {
  *valid = 0; *soft = 0; *hard = 0;
  const char *path = g_msm_max_path[0] ? g_msm_max_path : MSM_MAX_NODE;
  if (access(path, F_OK) && !access(MSM_MAX_ALT, F_OK)) path = MSM_MAX_ALT;
  if (access(path, F_OK)) return -1;
  char b[1024];
  if (read_file(path, b, sizeof b)) return -1;
  long minf = 0;
  char *save = NULL;
  for (char *tok = strtok_r(b, " \t\n", &save); tok;
       tok = strtok_r(NULL, " \t\n", &save)) {
    int c = -1; long f = 0;
    if (sscanf(tok, "%d:%ld", &c, &f) == 2 && c >= 0 && f > 0 &&
        (!minf || f < minf)) minf = f;
  }
  long hw = 0;
  for (int i = 0; i < g_npol; i++)
    if (g_pol[i].hw_max > hw) hw = g_pol[i].hw_max;
  int hr = (hw > 0 && minf > 0) ? (int)(minf * 100 / hw) : 100;
  if (hr > 100) hr = 100;
  if (hr >= 100) {
    if (g_hr_dead_n < 10) g_hr_dead_n++;
    if (g_hr_dead_n >= 10) return hr;
  } else {
    g_hr_dead_n = 0;
  }
  *valid = 1;
  *soft = hr < (cfg.fsm_hr_soft > 0 ? cfg.fsm_hr_soft : 70);
  *hard = hr < (cfg.fsm_hr_hard > 0 ? cfg.fsm_hr_hard : 45);
  return hr;
}

/* msm 的写语义是“列出的 CPU 改值，没列出的保持原样”。 */
static int msm_build_restore(char *out, size_t cap) {
  long ov[MAX_CORES];
  int oh[MAX_CORES] = {0};
  char *save = NULL;
  char tmp[1024];
  snprintf(tmp, sizeof tmp, "%s", g_msm_orig);
  for (char *tok = strtok_r(tmp, " \t\n", &save); tok;
       tok = strtok_r(NULL, " \t\n", &save)) {
    int c = -1;
    long f = 0;
    if (sscanf(tok, "%d:%ld", &c, &f) == 2 && c >= 0 && c < MAX_CORES) {
      ov[c] = f;
      oh[c] = 1;
    }
  }
  size_t n = 0;
  out[0] = 0;
  for (int c = 0; c < MAX_CORES; c++) {
    char p[64];
    snprintf(p, sizeof p, CPUBASE "/cpu%d", c);
    if (access(p, F_OK)) continue;
    if (n >= cap) break;
    int w = snprintf(out + n, cap - n, "%s%d:%ld", n ? " " : "", c,
                     oh[c] ? ov[c] : 0L);
    if (w < 0) break;
    n += (size_t)w;
    if (n >= cap) break;
  }
  return n > 0;
}

/* 只撤自己写的；clean=1 时删账本。 */
static int msm_restore_all(int clean) {
  int failed = 0;
  if (g_msm_has_orig) {
    char cur[1024];
    if (msm_read_current(cur, sizeof cur) == 0) {
      int ours = g_msm_has_last && !strcmp(cur, g_msm_last);
      if (ours) {
        char payload[1024];
        if (!msm_build_restore(payload, sizeof payload) ||
            write_text(g_msm_max_path, payload)) {
          failed = 1;
        } else {
          char got[1024];
          if (msm_read_current(got, sizeof got) || strcmp(got, payload)) {
            failed = 1;
          } else {
            g_msm_has_last = 0;
            log("msm: 已恢复原值（未列出的 CPU 写 0 解除）");
          }
        }
      } else if (g_msm_has_last) {
        log("msm: 保留厂商值");
        g_msm_has_last = 0;
      }
    } else {
      failed = 1;
    }
  }
  if (clean) {
    if (failed) {
      log("WARN msm 恢复未完成，保留 msm.saved 下次重试");
    } else {
      unlink(MSM_JOURNAL);
      unlink(MSM_LAST);
      g_msm_has_orig = 0;
      g_msm_has_last = 0;
      g_msm_orig[0] = 0;
      g_msm_last[0] = 0;
    }
  } else if (!failed) {
    g_msm_has_last = 0;
    msm_last_save();
  }
  return failed ? -1 : 0;
}

/* 本 policy 管的 CPU 列表（用未去重的 raw policy 补全同频簇）。 */
static int msm_cluster_cpus(const struct policy *p, int *out, int max) {
  int n = 0;
  for (int r = 0; r < g_nraw; r++) {
    if (g_polraw[r].hw_max != p->hw_max) continue;
    for (int c = 0; c < MAX_CORES && n < max; c++)
      if (core_policy_of(c) == g_polraw[r].pol_no) out[n++] = c;
  }
  if (!n) {
    for (int c = 0; c < MAX_CORES && n < max; c++)
      if (core_policy_of(c) == p->pol_no) out[n++] = c;
  }
  return n;
}

static void msm_apply(struct policy *p, long want) {
  if (!p || p->be != CAP_BE_MSM || !g_msm_ok || p->be_fail >= 3) return;
  int cpus[MAX_CORES];
  int nc = msm_cluster_cpus(p, cpus, MAX_CORES);
  if (!nc) return;

  char cur[1024];
  if (msm_read_current(cur, sizeof cur)) {
    p->be_fail++;
    return;
  }
  long mf[MAX_CORES];
  int mh[MAX_CORES] = {0};
  int parsed = 0;
  char *save = NULL;
  for (char *tok = strtok_r(cur, " \t\n", &save); tok;
       tok = strtok_r(NULL, " \t\n", &save)) {
    int c = -1;
    long f = 0;
    if (sscanf(tok, "%d:%ld", &c, &f) == 2 && c >= 0 && c < MAX_CORES) {
      mf[c] = f;
      mh[c] = 1;
      parsed++;
    }
  }
  if (cur[0] && !parsed) {
    if (p->be_fail++ == 0)
      log("msm: 现有内容格式不识别，停用本簇后端");
    return;
  }
  for (int i = 0; i < nc; i++) {
    mf[cpus[i]] = want;
    mh[cpus[i]] = 1;
  }
  char payload[1024];
  payload[0] = 0;
  size_t n = 0;
  for (int c = 0; c < MAX_CORES; c++) {
    if (!mh[c]) continue;
    if (n >= sizeof payload) break;
    int w = snprintf(payload + n, sizeof payload - n, "%s%d:%ld",
                     n ? " " : "", c, mf[c]);
    if (w < 0) break;
    n += (size_t)w;
    if (n >= sizeof payload) break;
  }
  if (!n || !strcmp(payload, cur)) return;
  if (!g_msm_has_orig) {
    snprintf(g_msm_orig, sizeof g_msm_orig, "%s", cur);
    g_msm_has_orig = 1;
    msm_journal_save();
  }
  if (write_text(g_msm_max_path, payload)) {
    if (p->be_fail++ == 0) log("msm: 写入失败，本簇回退 sysfs");
    return;
  }
  char got[1024];
  if (msm_read_current(got, sizeof got) || strcmp(got, payload)) {
    if (p->be_fail++ == 0) log("msm: 写入未生效（回读 %s）", got);
    return;
  }
  p->be_fail = 0;
  p->be_last = want;
  snprintf(g_msm_last, sizeof g_msm_last, "%s", payload);
  g_msm_has_last = 1;
  msm_last_save();
}

static void be_apply_max(struct policy *p, long want) {
  if (!p || want <= 0) return;
  if (p->be == CAP_BE_PPM) ppm_apply(p, want);
  else if (p->be == CAP_BE_MSM) msm_apply(p, want);
}

/* 交权（游戏/熄屏）时把第二道锁放掉。只撤自己写的，厂商值不动。 */
static void be_handback(void) {
  if (g_ppm_ok) ppm_restore_all(0);
  if (g_msm_ok) msm_restore_all(0);
}

/* 停用/卸载/崩溃重启：连账本一起清。 */
static void be_restore_cleanup(void) {
  if (g_ppm_ok) ppm_restore_all(1);
  if (g_msm_ok) msm_restore_all(1);
}

/* 探测节点；不写任何东西。 */
static void cap_backend_detect(void) {
  g_ppm_ok = 0;
  g_ppm_enabled = 0;
  g_ppm_lines = 0;
  g_msm_ok = 0;
  g_msm_max_path[0] = 0;

  if (!access(PPM_DIR, F_OK) && !access(PPM_MAX_NODE, F_OK)) {
    char b[128];
    if (!read_file(PPM_ENABLED, b, sizeof b) && strstr(b, "enabled"))
      g_ppm_enabled = 1;
    if (g_ppm_enabled) {
      g_ppm_lines = ppm_count_lines();
      g_ppm_ok = 1;
    }
  }
  const char *mx = NULL;
  if (!access(MSM_MAX_NODE, R_OK | W_OK)) {
    mx = MSM_MAX_NODE;
  } else if (!access(MSM_MAX_ALT, R_OK | W_OK)) {
    mx = MSM_MAX_ALT;
  }
  if (mx) {
    snprintf(g_msm_max_path, sizeof g_msm_max_path, "%s", mx);
    g_msm_ok = 1;
  }
}

/* 启动时选后端并清掉上次崩溃留下的 PPM/msm 帽。 */
static void cap_backend_init(void) {
  cap_backend_detect();
  char soc[64];
  read_soc_name(soc, sizeof soc);
  int is_mtk = !strncasecmp(soc, "mt", 2);
  for (int i = 0; i < g_npol; i++) {
    g_pol[i].be = CAP_BE_SYSFS;
    g_pol[i].ppm_idx = -1;
    g_pol[i].be_last = 0;
    g_pol[i].be_fail = 0;
  }
  int want = cfg.cap_backend;
  if (want == CAP_BE_AUTO) {
    /* auto 只自动启用 MTK PPM：高通 msm_performance 的写语义各家 ROM 不一致
       （有的是 "cpu:freq" 列表，有的只是开关 + 另外的节点），自动接管风险高，
       所以保持只写 sysfs，检测到节点就提示用户可手动设 CAP_BACKEND=msm。 */
    if (g_ppm_ok) want = CAP_BE_PPM;
    else {
      want = CAP_BE_SYSFS;
      if (is_mtk) {
        if (!access(PPM_DIR, F_OK)) {
          if (!g_ppm_enabled)
            log("PPM 未启用：/proc/ppm/enabled 不是 enabled（或读不到），只走 sysfs");
          else if (access(PPM_MAX_NODE, F_OK))
            log("PPM 未启用：hard_userlimit_max_cpu_freq 节点不存在，只走 sysfs");
        } else {
          log("PPM 未启用：/proc/ppm 目录不存在，只走 sysfs");
        }
      }
    }
  }
  if (want == CAP_BE_PPM && !g_ppm_ok) {
    log("PPM 不可用（目录/开关/节点不满足），回退 sysfs");
    want = CAP_BE_SYSFS;
  }
  if (want == CAP_BE_SYSFS && g_msm_ok && !is_mtk)
    log("发现 msm_performance 节点：厂商可能在这里压上限（日志里的\"平台帽\"）；"
        "要接管请设 CAP_BACKEND=msm 后重启守护");
  if (want == CAP_BE_MSM && !g_msm_ok) {
    log("msm_performance 节点不可用，回退 sysfs");
    want = CAP_BE_SYSFS;
  }
  /* auto 下簇数对不上就不冒险：PPM cluster 号是顺序假设，错一个会压错簇。 */
  if (want == CAP_BE_PPM && cfg.cap_backend == CAP_BE_AUTO &&
      g_ppm_lines > 0 && g_ppm_lines != g_npol) {
    log("PPM 簇数 %d 与 policy 数 %d 不一致，auto 回退 sysfs",
        g_ppm_lines, g_npol);
    want = CAP_BE_SYSFS;
  }
  /* 先把上次崩溃留下的后端帽清掉，不管这次选哪个后端。 */
  int ppm_stale_failed = 0, msm_stale_failed = 0;
  if (g_ppm_ok) {
    ppm_journal_load();
    ppm_last_load();
    if (g_ppm_has_orig && g_ppm_has_last) {
      if (ppm_restore_all(1)) ppm_stale_failed = 1;
    } else if (g_ppm_has_orig) {
      /* 只有原值账本、没有 tmpfs 的 last：基本是重启过，PPM 已复位。 */
      unlink(PPM_JOURNAL);
      unlink(PPM_LAST);
      g_ppm_has_orig = 0;
    }
  }
  if (g_msm_ok) {
    msm_journal_load();
    if (g_msm_has_orig && g_msm_has_last) {
      if (msm_restore_all(1)) msm_stale_failed = 1;
    } else if (g_msm_has_orig) {
      unlink(MSM_JOURNAL);
      unlink(MSM_LAST);
      g_msm_has_orig = 0;
      g_msm_has_last = 0;
    }
  }
  if (want == CAP_BE_PPM && ppm_stale_failed) {
    log("PPM 旧帽未还原，回退 sysfs（账本保留，下次再试）");
    want = CAP_BE_SYSFS;
  }
  if (want == CAP_BE_MSM && msm_stale_failed) {
    log("msm 旧帽未还原，回退 sysfs（账本保留，下次再试）");
    want = CAP_BE_SYSFS;
  }
  if (want == CAP_BE_PPM) {
    for (int i = 0; i < g_npol; i++) {
      g_pol[i].be = CAP_BE_PPM;
      g_pol[i].ppm_idx = i;
    }
  } else if (want == CAP_BE_MSM) {
    for (int i = 0; i < g_npol; i++) g_pol[i].be = CAP_BE_MSM;
  }
  if (want == CAP_BE_PPM) {
    char map[256];
    map[0] = 0;
    size_t n = 0;
    for (int i = 0; i < g_npol; i++) {
      if (n >= sizeof map) break;
      int w = snprintf(map + n, sizeof map - n, "%s%s:%d",
                       n ? " " : "", g_pol[i].name, g_pol[i].ppm_idx);
      if (w < 0) break;
      n += (size_t)w;
      if (n >= sizeof map) break;
    }
    log("CPU 封顶后端：MTK PPM（%d 簇，%s）", g_npol, map);
  } else if (want == CAP_BE_MSM) {
    log("CPU 封顶后端：高通 msm_performance（%s）", g_msm_max_path);
  } else {
    log("CPU 封顶后端：sysfs（未启用 PPM/msm 第二道锁）");
  }
}

/* probe 用：只报告，不改 g_pol，也不恢复任何东西。 */
static void cap_backend_report(const struct policy *p, int n) {
  cap_backend_detect();
  int want = cfg.cap_backend;
  if (want == CAP_BE_AUTO) {
    if (g_ppm_ok && (g_ppm_lines == 0 || g_ppm_lines == n)) want = CAP_BE_PPM;
    else want = CAP_BE_SYSFS;
  }
  printf("capbe_cfg=%s\n", cfg.cap_backend == CAP_BE_AUTO ? "auto"
                            : cap_backend_name(cfg.cap_backend));
  printf("capbe=%s\n", cap_backend_name(want));
  printf("ppm_dir=%d\nppm_enabled=%d\nppm_node=%d\nppm_lines=%d\n",
         !access(PPM_DIR, F_OK), g_ppm_enabled, !access(PPM_MAX_NODE, F_OK),
         g_ppm_lines);
  {
    char raw[1024];
    if (read_file(PPM_MAX_NODE, raw, sizeof raw)) raw[0] = 0;
    for (char *c = raw; *c; c++) if (*c == '\n' || *c == '\r') *c = ' ';
    printf("ppm_raw_max=%s\n", raw);
  }
  printf("msm_ok=%d\nmsm_node=%s\n", g_msm_ok, g_msm_ok ? g_msm_max_path : "-");
  if (g_msm_ok) {
    char raw[1024];
    if (read_file(g_msm_max_path, raw, sizeof raw)) raw[0] = 0;
    for (char *c = raw; *c; c++) if (*c == '\n' || *c == '\r') *c = ' ';
    printf("msm_raw_max=%s\n", raw);
  }
  printf("ppm_map=");
  for (int i = 0; i < n; i++)
    printf("%s%s:%d", i ? " " : "", p[i].name, (want == CAP_BE_PPM) ? i : -1);
  printf("\n");
}

/* 厂商调速器一律不碰：hmbird / scx 这类自有调度会把写权限从调度器 */
static int is_vendor_gov(const char *g) {
  return !strncmp(g, "hmbird", 6) || !strncmp(g, "scx", 3);
}

/* 升频限速（调度器通用调参） */
static int gov_param_path(int i, const char *param, char *out, size_t cap) {
  char gov[32] = {0};
  char gp[256];
  snprintf(gp, sizeof gp, "%s/scaling_governor", g_pol[i].dir);
  if (read_file(gp, gov, sizeof gov)) return 0;
  trim(gov);
  if (!gov[0] || is_vendor_gov(gov)) return 0;
  snprintf(out, cap, "%s/%s/%s", g_pol[i].dir, gov, param);
  if (!access(out, F_OK)) return 1;
  snprintf(out, cap, "%s/%s", g_pol[i].dir, param);
  return !access(out, F_OK);
}

/* 档位 → 限速参数下标：0=超大核 1=大核（MID2/MID 共用） 2=小核 */
static int gov_rate_idx(int tier) {
  if ((tier & 3) == 0) return 0;
  if ((tier & 3) == 3) return 2;
  return 1;
}

/* 配置里的 GOV_* 是“手动基准”：还是旧默认或均衡默认时，跟随压制风格 */
static void gov_rate_for(int ri, int *up, int *down) {
  static const int old_up[3] = {3000, 2000, 1000};
  static const int old_dn[3] = {1000, 1500, 2000};
  static const int bal_up[3] = {500, 500, 500};
  static const int bal_dn[3] = {0, 0, 0};
  /* 省电风格的升频限速按簇分档：大核最窄（1000µs），小核最宽（2000µs），
     降频一律不限速——降得慢才是耗电的来源，不是降得快。
     这三个值就是"省电风格"的定义，别处不要再写第二份。 */
  static const int sav_up[3] = {1000, 1250, 1500};
  static const int sav_dn[3] = {0, 0, 0};
  int u = cfg.gov_up_us[ri], d = cfg.gov_down_us[ri];
  int auto_u = (u == old_up[ri] || u == bal_up[ri]);
  int auto_d = (d == old_dn[ri] || d == bal_dn[ri]);
  *up = auto_u ? (sup_power() ? sav_up[ri] : bal_up[ri]) : u;
  *down = auto_d ? (sup_power() ? sav_dn[ri] : bal_dn[ri]) : d;
}

static void suppress_smooth_apply(void) {
  /* 轻量风格不碰调速器：升/降频限速都交回厂商默认值。 */
  if (sup_light()) return;
  int n = 0;
  for (int i = 0; i < g_npol; i++) {
    char path[320];
    int ri = gov_rate_idx(g_pol[i].tier);
    int up, down;
    gov_rate_for(ri, &up, &down);
    static const char *const params[] = { "up_rate_limit_us", "down_rate_limit_us" };
    for (size_t k = 0; k < sizeof params / sizeof *params; k++) {
      if (!gov_param_path(i, params[k], path, sizeof path)) continue;
      long want = k == 0 ? up : down;
      if (read_num(path) == want) continue;   /* 已是目标值：不重复写 */
      if (!write_journaled(NODES_JOURNAL, path, want)) n++;
    }
  }
  if (n) {
    int u0, d0, u1, d1, u2, d2;
    gov_rate_for(0, &u0, &d0);
    gov_rate_for(1, &u1, &d1);
    gov_rate_for(2, &u2, &d2);
    log("调速器限速已应用（%d 个节点；超/大/小 %d-%d/%d-%d/%d-%dµs，%s）", n,
        u0, d0, u1, d1, u2, d2, sup_power() ? "省电" : "均衡");
  }
}

static void suppress_smooth_restore(void) {
  for (int i = 0; i < g_npol; i++) {
    char path[320];
    static const char *const params[] = { "up_rate_limit_us", "down_rate_limit_us" };
    for (size_t k = 0; k < sizeof params / sizeof *params; k++) {
      if (!gov_param_path(i, params[k], path, sizeof path)) continue;
      boost_restore_path(path);
    }
  }
}

/* 逐芯片调速器工作点参数（gov_[lv1_|lv2_]<tier>_<节点名>=数字） */
#define GOV_TIER_N     4
#define GOV_LEVELS     3
#define GOV_KV_MAX     12
#define GOV_PARAM_MAX  48
struct gov_kv { char param[GOV_PARAM_MAX]; long val; };
static struct gov_kv g_govkv[GOV_LEVELS][GOV_TIER_N][GOV_KV_MAX];
static int g_govkn[GOV_LEVELS][GOV_TIER_N];
/* 按 cluster 序号（policy 号升序）的写法：gov_lv1_cl0_hispeed_freq=… */
static struct gov_kv g_govcl[GOV_LEVELS][MAX_POLICY][GOV_KV_MAX];
static int g_govcln[GOV_LEVELS][MAX_POLICY];
static int g_gov_have;
static char g_gov_applied[128][128];
static int  g_gov_applied_n;
static long g_gov_log_at;   /* 调速器工作点写入日志的 60s 限流时刻 */

/* 纯函数：解析一行 gov_[lv1_|lv2_]<tier>_<param>=<数字>。 */
static int gov_parse_line(const char *line, int *level, int *tier, char *param,
                          size_t pn, long *val) {
  static const char *const tiers[GOV_TIER_N] = { "big", "mid2", "mid", "little" };
  if (!line || strncmp(line, "gov_", 4)) return 0;
  const char *rest = line + 4;
  int lv = 0;
  if (!strncmp(rest, "lv0_", 4)) { lv = 0; rest += 4; }
  else if (!strncmp(rest, "lv1_", 4)) { lv = 1; rest += 4; }
  else if (!strncmp(rest, "lv2_", 4)) { lv = 2; rest += 4; }
  for (int t = 0; t < GOV_TIER_N; t++) {
    size_t tl = strlen(tiers[t]);
    if (strncmp(rest, tiers[t], tl) || rest[tl] != '_') continue;
    const char *p = rest + tl + 1;
    const char *eq = strchr(p, '=');
    if (!eq || eq == p) return 0;
    size_t pl = (size_t)(eq - p);
    if (pl >= pn) return 0;
    for (size_t c = 0; c < pl; c++)
      if (!isalnum((unsigned char)p[c]) && p[c] != '_') return 0;
    const char *v = eq + 1;
    while (*v == ' ' || *v == '\t') v++;
    if (!isdigit((unsigned char)*v)) return 0;
    char num[24]; size_t ni = 0;
    while (isdigit((unsigned char)v[ni]) && ni < sizeof num - 1) ni++;
    /* 值必须是纯数字：85:1344000 这类 target_loads 表不能被截成 85 写进节点。 */
    while (v[ni] == ' ' || v[ni] == '\t' || v[ni] == '\r' || v[ni] == '\n') ni++;
    if (v[ni] != 0) return 0;
    char tmp[24];
    memcpy(tmp, v, ni); tmp[ni] = 0;
    memcpy(param, p, pl); param[pl] = 0;
    *val = strtol(tmp, NULL, 10);
    *level = lv;
    *tier = t;
    return 1;
  }
  return 0;
}

/* 纯函数：gov_[lv0_|lv1_|lv2_]cl<N>_<param>=<数字>。 */
static int gov_cl_parse_line(const char *line, int *level, int *cl, char *param,
                             size_t pn, long *val) {
  if (!line || strncmp(line, "gov_", 4)) return 0;
  const char *rest = line + 4;
  int lv = 0;
  if (!strncmp(rest, "lv0_", 4)) { lv = 0; rest += 4; }
  else if (!strncmp(rest, "lv1_", 4)) { lv = 1; rest += 4; }
  else if (!strncmp(rest, "lv2_", 4)) { lv = 2; rest += 4; }
  if (strncmp(rest, "cl", 2)) return 0;
  char *end;
  long idx = strtol(rest + 2, &end, 10);
  if (end == rest + 2 || idx < 0 || idx >= MAX_POLICY || *end != '_') return 0;
  const char *p = end + 1;
  const char *eq = strchr(p, '=');
  if (!eq || eq == p) return 0;
  size_t pl = (size_t)(eq - p);
  if (pl >= pn) return 0;
  for (size_t c = 0; c < pl; c++)
    if (!isalnum((unsigned char)p[c]) && p[c] != '_') return 0;
  const char *v = eq + 1;
  while (*v == ' ' || *v == '\t') v++;
  if (!isdigit((unsigned char)*v)) return 0;
  char num[24]; size_t ni = 0;
  while (isdigit((unsigned char)v[ni]) && ni < sizeof num - 1) ni++;
  while (v[ni] == ' ' || v[ni] == '\t' || v[ni] == '\r' || v[ni] == '\n') ni++;
  if (v[ni] != 0) return 0;
  memcpy(num, v, ni); num[ni] = 0;
  memcpy(param, p, pl); param[pl] = 0;
  *val = strtol(num, NULL, 10);
  *level = lv;
  *cl = (int)idx;
  return 1;
}

/* 从 adapt.conf 读 gov_/cpuset_ 行。装机脚本按 #match 选中的那份会落到 */
static void suppress_gov_load(void) {
  char soc[64], path[256];
  read_soc_name(soc, sizeof soc);
  for (char *c = soc; *c; c++) *c = (char)tolower((unsigned char)*c);
  snprintf(path, sizeof path, SF_DATADIR "/adapt.conf");
  FILE *f = fopen(path, "r");
  if (!f) {
    snprintf(path, sizeof path, SF_MODDIR "/adapt/%s.conf", soc);
    f = fopen(path, "r");
    if (!f && strlen(soc) > 1 && soc[strlen(soc) - 1] == 'p') {
      /* SM8750P / SM8850P 这类地区后缀：没有独立文件就吃基础型号的数据。 */
      soc[strlen(soc) - 1] = 0;
      snprintf(path, sizeof path, SF_MODDIR "/adapt/%s.conf", soc);
      f = fopen(path, "r");
    }
  }
  if (!f) {
    log("调速器工作点：%s 无适配数据，不调节", soc);
    return;
  }
  char line[512];
  int cpuset_groups = 0;
  while (fgets(line, sizeof line, f)) {
    char *h = strchr(line, '#');
    if (h) *h = 0;
    trim(line);   /* CRLF 文件：cpuset 掩码会把行尾 \r 当成非法字符 */
    int lv, group; char mask[64];
    if (cpuset_parse_line(line, &lv, &group, mask, sizeof mask)) {
      snprintf(g_cpuset_mask[lv][group], sizeof g_cpuset_mask[lv][group],
               "%s", mask);
      g_cpuset_seen[lv] |= 1u << group;
      cpuset_groups++;
      continue;
    }
    int cl; char cparam[GOV_PARAM_MAX]; long cval;
    if (gov_cl_parse_line(line, &lv, &cl, cparam, sizeof cparam, &cval)) {
      int dup = 0;
      for (int k = 0; k < g_govcln[lv][cl]; k++)
        if (!strcmp(g_govcl[lv][cl][k].param, cparam)) dup = 1;
      if (dup || g_govcln[lv][cl] >= GOV_KV_MAX) continue;
      snprintf(g_govcl[lv][cl][g_govcln[lv][cl]].param, GOV_PARAM_MAX, "%s",
               cparam);
      g_govcl[lv][cl][g_govcln[lv][cl]].val = cval;
      g_govcln[lv][cl]++;
      g_gov_have = 1;
      continue;
    }
    int tier; char param[GOV_PARAM_MAX]; long val;
    if (!gov_parse_line(line, &lv, &tier, param, sizeof param, &val)) continue;
    int dup = 0;
    for (int k = 0; k < g_govkn[lv][tier]; k++)
      if (!strcmp(g_govkv[lv][tier][k].param, param)) dup = 1;
    if (dup || g_govkn[lv][tier] >= GOV_KV_MAX) continue;
    snprintf(g_govkv[lv][tier][g_govkn[lv][tier]].param, GOV_PARAM_MAX, "%s", param);
    g_govkv[lv][tier][g_govkn[lv][tier]].val = val;
    g_govkn[lv][tier]++;
    g_gov_have = 1;
  }
  fclose(f);
  cpuset_finalize();
  if (g_gov_have) {
    int total = 0;
    for (int lv = 0; lv < GOV_LEVELS; lv++) {
      for (int t = 0; t < GOV_TIER_N; t++) total += g_govkn[lv][t];
      for (int c = 0; c < MAX_POLICY; c++) total += g_govcln[lv][c];
    }
    log("调速器工作点：%s 适配含 %d 组参数（随动态封顶档位生效）", soc, total);
  }
  if (cpuset_groups)
    log("cpuset 分区：%s 适配含 %d 个掩码（%s）",
        soc, cpuset_groups, g_cpuset_static ? "常态固定" : "随动态封顶档位");
}

static long sup_cap_for(const struct policy *p);

/* hispeed_freq / hispeed_ratio 都指向"负载到了要跳到哪个频率"，一律不写：
   各厂商 governor 自己有一份按机型调好的频点，我们按"封顶 × 比例"重算一个
   写进去，经常比原厂还高（4.32G 的簇能被写到 3.2GHz），日常滑动、切屏都会
   先冲到那个点再回落，功耗就是这么上去的。改成只抬 hispeed_load（均衡 90、
   省电 95），等于告诉 governor"没到这么高的负载别急着跳"。
   轻量风格连这一步都不做，调速器参数全部留原厂值。 */
static int is_hispeed_param(const char *param) {
  return !strcmp(param, "hispeed_freq") || !strcmp(param, "hispeed_ratio")
      || !strcmp(param, "hispeed_load");
}

/* hispeed_load 不依赖适配表：只要该簇 governor 暴露这个节点就写，
   换芯片/换 ROM 也能生效。频点参数一个都不碰。 */
static int gov_write_hispeed_load(long load) {
  int n = 0;
  for (int i = 0; i < g_npol; i++) {
    char path[320];
    if (!gov_param_path(i, "hispeed_load", path, sizeof path)) continue;
    if (read_num(path) == load) continue;
    if (!write_journaled(NODES_JOURNAL, path, load)) {
      n++;
      if (g_gov_applied_n < 128) {
        snprintf(g_gov_applied[g_gov_applied_n], 128, "%s", path);
        g_gov_applied_n++;
      }
    }
  }
  return n;
}

static void suppress_gov_apply(void) {
  if (!suppress_on()) return;
  if (sup_light()) return;
  const long want_load = 90;   /* Lucky powersave 同值：95 太钝，遇到突发要爬很多级 */
  int n = gov_write_hispeed_load(want_load);
  if (!g_gov_have) {
    if (n) log("调速器工作点：hispeed_load 已写 %d 个节点（%ld%%）", n, want_load);
    return;
  }
  int lv = sup_profile_level();
  if (lv < 0) lv = 0;
  if (lv >= GOV_LEVELS) lv = GOV_LEVELS - 1;
  for (int i = 0; i < g_npol; i++) {
    int tier = g_pol[i].tier;
    if (tier < 0 || tier >= GOV_TIER_N) continue;
    char gov[32] = {0};
    char gp[256];
    snprintf(gp, sizeof gp, "%s/scaling_governor", g_pol[i].dir);
    if (read_file(gp, gov, sizeof gov)) continue;
    trim(gov);
    if (!gov[0] || is_vendor_gov(gov)) continue;
    for (int k = 0; k < g_govkn[lv][tier]; k++) {
      char path[320];
      const char *param = g_govkv[lv][tier][k].param;
      long val = g_govkv[lv][tier][k].val;
      if (is_hispeed_param(param)) continue;   /* hispeed 统一在上面处理 */
      snprintf(path, sizeof path, "%s/%s/%s", g_pol[i].dir, gov, param);
      if (access(path, F_OK))
        snprintf(path, sizeof path, "%s/%s", g_pol[i].dir, param);
      if (access(path, F_OK)) continue;       /* 该内核没有此节点：跳过 */
      if (read_num(path) == val) continue;    /* 已是目标值 */
      if (!write_journaled(NODES_JOURNAL, path, val)) {
        n++;
        if (g_gov_applied_n < 128) {
          snprintf(g_gov_applied[g_gov_applied_n], 128, "%s", path);
          g_gov_applied_n++;
        }
      }
    }
  }
  /* cluster 写法：直接对原始 policy 列表下单，同频簇也不会丢。 */
  for (int i = 0; i < g_nraw; i++) {
    if (!g_govcln[lv][i]) continue;
    struct policy *rp = &g_polraw[i];
    char gov[32] = {0};
    char gp[256];
    snprintf(gp, sizeof gp, "%s/scaling_governor", rp->dir);
    if (read_file(gp, gov, sizeof gov)) continue;
    trim(gov);
    if (!gov[0] || is_vendor_gov(gov)) continue;
    for (int k = 0; k < g_govcln[lv][i]; k++) {
      char path[320];
      const char *param = g_govcl[lv][i][k].param;
      long val = g_govcl[lv][i][k].val;
      if (is_hispeed_param(param)) continue;
      snprintf(path, sizeof path, "%s/%s/%s", rp->dir, gov, param);
      if (access(path, F_OK)) snprintf(path, sizeof path, "%s/%s", rp->dir, param);
      if (access(path, F_OK)) continue;
      if (read_num(path) == val) continue;
      if (!write_journaled(NODES_JOURNAL, path, val)) {
        n++;
        if (g_gov_applied_n < 128) {
          snprintf(g_gov_applied[g_gov_applied_n], 128, "%s", path);
          g_gov_applied_n++;
        }
      }
    }
  }
  if (n) {
    /* 有的 ROM/perfd 会周期性重置工作点；写入必须继续做 */
    long now = mono_sec();
    if (now - g_gov_log_at >= 60) {
      g_gov_log_at = now;
      log("调速器工作点已应用（%d 个节点；hispeed_load=%ld%%）", n, want_load);
    }
  }
}

static void suppress_gov_restore(void) {
  for (int i = 0; i < g_gov_applied_n; i++) boost_restore_path(g_gov_applied[i]);
  g_gov_applied_n = 0;
}

/* 档位附加层：uclamp.max + cpuset + 分级 hispeed 一起随 g_sup_level 换。 */
static int g_sup_extra_level = -1;
/* 上次生效的风格：从省电/均衡切到轻量（或反向）时，要先把上一套附加层还原，
   否则用户会看到"切成轻量了，但 uclamp/cpuset 还是省电那套"。 */
static int g_sup_extra_style = -1;

static void suppress_extra_restore(void) {
  suppress_uclamp_max_restore();
  cpuset_restore_all();
  suppress_gov_restore();
  g_sup_extra_level = -1;
  g_sup_extra_style = -1;
}

/* ── 内核参数动态调优（KERNEL_TUNE）─────────────────────────
   只做两件事：调速器升/降频限速、uclamp.max 三层。
   0 = 关闭（还原成模块写入前的值），1 = 均衡，2 = 省电。 */
static const int kt_sav_up[3] = {1000, 1250, 1500};  /* BIG / MID / LITTLE */
static const int kt_bal_up[3] = {500, 500, 500};
static const int kt_sav_um[3] = {60, 40, 20};        /* top-app / fg / dex2oat */
static const int kt_bal_um[3] = {70, 50, 30};
static const char *const kt_um_path[3] = {
    "/dev/cpuctl/top-app/cpu.uclamp.max",
    "/dev/cpuctl/foreground/cpu.uclamp.max",
    "/dev/cpuctl/dex2oat/cpu.uclamp.max",
};

static void ktune_apply(int style, int force) {
  static int last = -1;
  if (!force && style == last) return;
  last = style;
  if (style <= 0) {
    for (int i = 0; i < g_npol; i++) {
      char path[320];
      static const char *const params[] = {"up_rate_limit_us", "down_rate_limit_us"};
      for (size_t k = 0; k < sizeof params / sizeof *params; k++) {
        if (gov_param_path(i, params[k], path, sizeof path)) boost_restore_path(path);
      }
    }
    for (int k = 0; k < 3; k++) boost_restore_path(kt_um_path[k]);
    return;
  }
  int n = 0;
  for (int i = 0; i < g_npol; i++) {
    char path[320];
    /* 按政策顺序定档：最后一个（频率最高）是超大核，往前依次 大/中/小。
       不用 gov_rate_idx——它在两簇机器上把 p0 判成中核、p6 判成小核。 */
    int rank = g_npol - 1 - i;
    if (rank < 0) rank = 0;
    if (rank > 3) rank = 3;
    static const int sav_by_rank[4] = {1000, 1250, 1500, 1500};
    int up, dn;
    if (style == 2) {
      up = (g_npol == 2) ? (i == g_npol - 1 ? sav_by_rank[0] : sav_by_rank[3])
                         : sav_by_rank[rank];
      dn = 0;
    }
    else if (style == 1) { up = 500; dn = 0; }
    else { up = cfg.kt_up[rank]; dn = cfg.kt_dn[rank]; }
    static const char *const params[] = {"up_rate_limit_us", "down_rate_limit_us"};
    for (size_t k = 0; k < sizeof params / sizeof *params; k++) {
      long want = k == 0 ? up : dn;
      if (!gov_param_path(i, params[k], path, sizeof path)) {
        snprintf(path, sizeof path, "%s/walt/%s", g_pol[i].dir, params[k]);
      }
      chmod(path, 0666);
      if (read_num(path) == want) continue;
      if (write_num(path, want)) {
        log("内核调优：%s %s 写入失败", g_pol[i].name, params[k]);
      } else n++;
    }
  }
  for (int k = 0; k < 3; k++) {
    int v = (style == 2) ? kt_sav_um[k] : (style == 1 ? kt_bal_um[k] : cfg.kt_um[k]);
    if (read_num(kt_um_path[k]) == v) continue;
    chmod(kt_um_path[k], 0666);
    if (write_num(kt_um_path[k], v)) log("内核调优：%s 写入失败", kt_um_path[k]);
    else n++;
  }
  if (n) log("内核调优：%s（%d 个节点）", style == 2 ? "省电" : style == 1 ? "均衡" : "自定义", n);
}

static void suppress_extra_apply(void) {
  if (!suppress_on()) {
    if (g_sup_extra_level >= 0 || g_sup_extra_style >= 0) suppress_extra_restore();
    return;
  }
  if (g_sup_extra_style >= 0 && g_sup_extra_style != cfg.sup_style)
    suppress_extra_restore();
  g_sup_extra_style = cfg.sup_style;
  int prof = sup_profile_level();
  if (g_sup_extra_level != prof) {
    suppress_uclamp_max_restore();
    /* cpuset 直接覆盖成新档位，不要先还原原掩码再写；否则每次换档都会
       cpuset 原值 → 新值跳一次。 */
    suppress_gov_restore();
    g_sup_extra_level = prof;
  }
  /* 轻量风格只保留"压封顶 + 静置档"这一层：uclamp / cpuset / 调速器
     全部不写，等同于在厂商调度上面加了个天花板，不去改它的调参。 */
  if (sup_light()) return;
  suppress_uclamp_max_apply();
  cpuset_apply_level(prof);
  suppress_gov_apply();
}

/* 荣耀/华为/三星的 cpufreq 只认自家调度策略：把 scaling_governor 切成 */
static int governor_locked(void) {
  static int cached = -1;
  if (cached < 0) {
    char b[64] = "", m[64] = "";
    __system_property_get("ro.product.brand", b);
    __system_property_get("ro.product.manufacturer", m);
    cached = !strncasecmp(b, "honor", 5) || !strncasecmp(m, "honor", 5) ||
             !strncasecmp(b, "huawei", 6) || !strncasecmp(m, "huawei", 6) ||
             !strncasecmp(b, "samsung", 7) || !strncasecmp(m, "samsung", 7);
  }
  return cached;
}

/* 在空白分隔的列表里整词查找。 */
static int token_has(const char *list, const char *word) {
  size_t n = strlen(word);
  if (!n) return 0;
  const char *p = list;
  while (*p) {
    while (*p == ' ' || *p == '\t' || *p == '\n' || *p == '\r') p++;
    const char *s = p;
    while (*p && *p != ' ' && *p != '\t' && *p != '\n' && *p != '\r') p++;
    if ((size_t)(p - s) == n && !strncmp(s, word, n)) return 1;
  }
  return 0;
}

static void apply_governor(const struct policy *p) {
  if (!cfg.governor[0]) return;
  if (p->offline) return;   /* 簇离线：节点读不到，别做无效写入 */
  if (governor_locked()) {
    static int warned = 0;
    if (!warned) {
      log("  荣耀/华为/三星内核不切换调速器，CPU_GOVERNOR 已忽略");
      warned = 1;
    }
    return;
  }
  char path[224], cur[64], avail[512];
  snprintf(path, sizeof path, "%s/scaling_governor", p->dir);
  if (read_file(path, cur, sizeof cur)) return;
  if (!strcmp(cur, cfg.governor) || is_vendor_gov(cur)) return;
  snprintf(path, sizeof path, "%s/scaling_available_governors", p->dir);
  if (read_file(path, avail, sizeof avail)) return;
  if (!token_has(avail, cfg.governor)) {
    log("WARN %s 不支持调速器 %s（可用: %s）", p->name, cfg.governor, avail);
    return;
  }
  /* 调速器是字符串，单独记一份账，恢复时按名字写回 */
  snprintf(path, sizeof path, "%s/scaling_governor", p->dir);
  if (!journal_has(GOV_JOURNAL, path)) {
    journal_add(GOV_JOURNAL, path, 0, read_mode(path));
    FILE *f = fopen(GOV_JOURNAL, "a");
    if (f) {
      fprintf(f, "%s %s\n", path, cur);
      fclose(f);
    }
  }
  if (write_str_perm(path, cfg.governor))
    log("WARN %s 调速器写入失败 -> %s", p->name, cfg.governor);
  else
    log("  %s 调速器 -> %s", p->name, cfg.governor);
}

static void snapshot_governors(void) {
  /* 已有账本就说明还欠着还原，绝不能用当前值覆盖原值 */
  if (!access(GOV_JOURNAL, F_OK)) return;
  unlink(GOV_JOURNAL);
  for (int i = 0; i < g_npol; i++) {
    char path[224], cur[64];
    snprintf(path, sizeof path, "%s/scaling_governor", g_pol[i].dir);
    if (read_file(path, cur, sizeof cur)) continue;
    journal_add(GOV_JOURNAL, path, 0, read_mode(path));
    FILE *f = fopen(GOV_JOURNAL, "a");
    if (f) {
      fprintf(f, "%s %s\n", path, cur);
      fclose(f);
    }
  }
}

/* keep=1：只把名字写回出厂值，账本留着（交权用，回常态还要按用户选择再写一次） */
static int restore_governors_core(int keep) {
  if (access(GOV_JOURNAL, F_OK)) return 0;
  FILE *f = fopen(GOV_JOURNAL, "r");
  if (!f) return 0;
  char line[512], node[512], gov[64];
  int mode, failed = 0, count = 0, skipped = 0;
  while (fgets(line, sizeof line, f)) {
    /* govs.saved 里同一个节点有两行 */
    if (sscanf(line, "%511s %63s %o", node, gov, &mode) == 3) {
      /* 旧版权限行：只跳过，不再改节点权限 */
      continue;
    }
    if (sscanf(line, "%511s %63s", node, gov) != 2) continue;
    if (!gov[0] || strspn(gov, "01234567") == strlen(gov)) continue; /* 纯八进制数不是名字 */
    if (access(node, F_OK)) continue;
    /* 写不进去（该调速器本机不可用 / 只读）：跳过，不能因为它让整本账永远删不掉 */
    if (write_str(node, gov)) { skipped++; failed = 1; }
    else count++;
  }
  fclose(f);
  if (failed) {
    log("WARN 调速器恢复未完成，保留快照下次重试");
    return -1;
  }
  if (!keep) {
    unlink(GOV_JOURNAL);
    log("已恢复 %d 个调速器（跳过 %d）", count, skipped);
  }
  return count;
}

static void restore_governors(void) { (void)restore_governors_core(0); }

/* 游戏判定                                                           */

static char g_pkgs[MAX_PKG][PKG_LEN];
static int g_npkg;
static uint64_t g_pkg_stamp;

/* 按纳秒级指纹判重，避免每轮都重读整个名单 */
static void load_game_pkgs(void) {
  uint64_t stamp = file_stamp(GAME_LIST);
  if (!stamp || stamp == g_pkg_stamp) return;
  FILE *f = fopen(GAME_LIST, "r");
  if (!f) return;
  g_npkg = 0;
  char line[PKG_LEN];
  while (fgets(line, sizeof line, f) && g_npkg < MAX_PKG) {
    trim(line);
    if (!line[0] || *line == '#' || !strchr(line, '.')) continue;
    int dup = 0;
    for (int i = 0; i < g_npkg; i++)
      if (!strcmp(g_pkgs[i], line)) dup = 1;
    if (dup) continue;
    snprintf(g_pkgs[g_npkg], PKG_LEN, "%s", line);
    g_npkg++;
  }
  fclose(f);
  g_pkg_stamp = stamp;
  log("游戏名单已加载: %d 个包名", g_npkg);
}

/* 抓一行里的前台包名。 */
/* 没有 " u0" 的 ROM（部分 realme / ColorOS）也抓一次 */
static int grab_pkg_relaxed(const char *line, char *out) {
  const char *p = line;
  while ((p = strchr(p, '/'))) {
    const char *s = p;
    while (s > line) {
      char c = s[-1];
      if (!(isalnum((unsigned char)c) || c == '.' || c == '_' || c == ':')) break;
      s--;
    }
    size_t l = (size_t)(p - s);
    if (l) {
      for (size_t i = 0; i < l; i++)
        if (s[i] == ':') { l = i; break; }   /* 分身/多开：剥掉 :process */
      int dot = 0, ok = 1;
      for (size_t i = 0; i < l; i++) {
        char c = s[i];
        if (c == '.') dot = 1;
        if (!(isalnum((unsigned char)c) || c == '.' || c == '_')) { ok = 0; break; }
      }
      if (ok && dot && l >= 4 && l < PKG_LEN) {
        memcpy(out, s, l);
        out[l] = 0;
        return 0;
      }
    }
    p++;
  }
  return -1;
}

static int grab_pkg(const char *line, char *out) {
  const char *p = strstr(line, " u");
  if (!p) return grab_pkg_relaxed(line, out);
  p += 2; /* 越过 " u"，落在用户号上 */
  if (!isdigit((unsigned char)*p)) return grab_pkg_relaxed(line, out);
  while (isdigit((unsigned char)*p)) p++;
  /* 有些 ROM 的窗口行是 u0a123（用户号 + app id），不是 u0。 */
  if (*p == 'a') {
    p++;
    if (!isdigit((unsigned char)*p)) return grab_pkg_relaxed(line, out);
    while (isdigit((unsigned char)*p)) p++;
  }
  if (*p != ' ') return grab_pkg_relaxed(line, out);
  p++;
  
  size_t l = 0;
  while (p[l] && p[l] != '/' && p[l] != ':') l++;
  if (!p[l] || l >= PKG_LEN) return grab_pkg_relaxed(line, out);
  /* 只接受包名允许的字符，杜绝把 Activity 路径或异常内容当成包名 */
  for (size_t i = 0; i < l; i++) {
    char c = p[i];
    if (!(isalnum((unsigned char)c) || c == '.' || c == '_'))
      return grab_pkg_relaxed(line, out);
  }
  memcpy(out, p, l);
  out[l] = 0;
  return 0;
}

/* 游戏助手/浮窗：ColorOS/realme 的风驰、游戏空间、游戏助手会把焦点抢到 */
/* 焦点落在这些包上时，说明真正的前台是它下面的游戏/应用 */
static int focus_aux(const char *p) {
  if (!p || !p[0]) return 1;
  if (!strcmp(p, "com.android.systemui")) return 1;
  if (strstr(p, "launcher") || strstr(p, ".launcher")) return 1;
  if (strstr(p, "inputmethod") || strstr(p, ".ime") || strstr(p, "sogou") ||
      strstr(p, "baidu.input") || strstr(p, "iflytek")) return 1;
  if (!strcmp(p, "com.omarea.vtools") || !strcmp(p, "bin.mt.plus") ||
      !strcmp(p, "bin.mt.plus.canary")) return 1;
  return 0;
}

static int is_game_overlay(const char *p) {
  return p && (strstr(p, "gamespace") || strstr(p, "gameassist") ||
               strstr(p, "gameopt") || strstr(p, "gamecenter") ||
               strstr(p, "oplus.games") || strstr(p, "coloros.games"));
}

static int is_game(const char *pkg);

/* 从 dumpsys 输出流里取前台包名。 */
static int fg_from_stream(FILE *f, char *out) {
  char line[2048];
  char focus[PKG_LEN] = {0}, app[PKG_LEN] = {0};
  char resumed[PKG_LEN] = {0}, top[PKG_LEN] = {0};
  char game[PKG_LEN] = {0};
  int game_kind = 0;        /* 1 焦点 2 mFocusedApp 3 resumed 4 全屏栈顶 */
  while (fgets(line, sizeof line, f)) {
    int kind = 0;
    if (strstr(line, "mCurrentFocus")) kind = 1;
    else if (strstr(line, "mFocusedApp")) kind = 2;
    else if (strstr(line, "mResumedActivity") ||
             strstr(line, "topResumedActivity")) kind = 3;
    else if (strstr(line, "mTopFullscreenOpaqueWindowState")) kind = 4;
    if (!kind) continue;
    char tmp[PKG_LEN] = {0};
    if (grab_pkg(line, tmp)) continue;
    /* 每一条窗口行都参与“游戏候选”判断：录屏/虚拟显示会把游戏放到 */
    if (!game[0] && is_game(tmp) && !is_game_overlay(tmp)) {
      snprintf(game, sizeof game, "%s", tmp);
      game_kind = kind;
    }
    if (kind == 1 && !focus[0]) snprintf(focus, sizeof focus, "%s", tmp);
    else if (kind == 2 && !app[0]) snprintf(app, sizeof app, "%s", tmp);
    else if (kind == 3 && !resumed[0]) snprintf(resumed, sizeof resumed, "%s", tmp);
    else if (kind == 4 && !top[0]) snprintf(top, sizeof top, "%s", tmp);
  }

  const char *pick = focus[0] ? focus
                   : (app[0] ? app
                   : (resumed[0] ? resumed : top));
  /* 游戏白名单优先：任一窗口行命中游戏就认它作前台。
     小窗、游戏助手、输入法浮窗抢焦点时，只看 pick 会判成"不在游戏"，
     表现就是人在游戏里却还在限频。
     例外：只从 mFocusedApp 认出来的游戏不改判——它记的是"最后一个被聚焦的
     应用"，退回桌面后仍停在那款游戏上，单凭它改判会变成"没玩也在游戏"。 */
  /* 真焦点优先：游戏退到后台后，它的窗口行仍会留在 dumpsys 里，
     旧逻辑只要任意一行命中游戏就改判，结果人在管理器里也一直算"游戏中"。
     只有焦点是桌面/输入法/系统 UI/游戏浮窗时，才让位给游戏候选。 */
  /* 焦点优先：dumpsys 里可能还留着别的任务的 mResumedActivity（游戏退后台
     那条仍在），先看 resumed 会被它带偏。焦点是桌面/输入法时才看 resumed。 */
  if (focus[0] && !focus_aux(focus) && !is_game_overlay(focus))
    pick = focus;
  else if (resumed[0] && !focus_aux(resumed) && !is_game_overlay(resumed))
    pick = resumed;
  else if (game[0] && (game_kind != 2 || !focus[0]))
    pick = game;
  else if (pick && game[0] && top[0] && is_game(top) && !is_game(pick))
    pick = top;
  /* 工具类浮窗在上面挡着时，优先用它下面真正的游戏，其次才是全屏窗口 */
  if (pick && (!strcmp(pick, "com.omarea.vtools") ||
               !strcmp(pick, "bin.mt.plus") ||
               !strcmp(pick, "bin.mt.plus.canary"))) {
    if (game[0]) pick = game;
    else if (top[0]) pick = top;
  }
  /* 厂商游戏助手/风驰浮窗抢焦点时，改看它下面的游戏进程 */
  if (pick && is_game_overlay(pick)) {
    if (game[0]) pick = game;
    else if (app[0] && !is_game_overlay(app)) pick = app;
    else if (top[0] && !is_game_overlay(top)) pick = top;
    else if (resumed[0] && !is_game_overlay(resumed)) pick = resumed;
  }
  if (!pick || !pick[0]) return -1;
  snprintf(out, PKG_LEN, "%s", pick);
  return 0;
}

/* 取前台包名。dumpsys 会卡，套 timeout，否则 pclose 一直等。 */
/* 只取当前焦点包名（mCurrentFocus）。游戏态专用的一次复核：
   只要焦点不在游戏上、也不是桌面/输入法/浮窗，就认定游戏已退到后台。 */
static int focus_pkg_now(char *out) {
  FILE *f = popen("timeout 2 dumpsys window 2>/dev/null | grep -m1 mCurrentFocus", "r");
  if (!f) return -1;
  char line[1024];
  int rc = -1;
  if (fgets(line, sizeof line, f) && !grab_pkg(line, out)) rc = 0;
  pclose(f);
  return rc;
}

static int foreground_pkg(char *out) {
  FILE *f = popen("timeout 2 dumpsys window 2>/dev/null", "r");
  if (!f) return -1;
  int rc = fg_from_stream(f, out);
  pclose(f);
  /* ColorOS 的 dumpsys window 经常不给 mResumedActivity，
     而游戏退到后台后窗口行还留着，结果一直判成"游戏中"。
     这种情况再用 activity 栈顶校正一次（只在判成游戏时才多跑一条命令）。 */
  if (rc == 0 && is_game(out)) {
    FILE *fa = popen("timeout 2 dumpsys activity activities 2>/dev/null | "
                     "grep -m1 -E 'topResumedActivity|ResumedActivity'", "r");
    if (fa) {
      char line[2048], top[PKG_LEN] = {0};
      if (fgets(line, sizeof line, fa) && !grab_pkg(line, top) &&
          top[0] && !is_game_overlay(top) && !focus_aux(top))
        snprintf(out, PKG_LEN, "%s", top);
      pclose(fa);
    }
  }
  return rc;
}

/* 前台探测节流 */
#define FG_PIDS_MAX 64
#define FG_FORCE_S  60   /* 集合一直不变也每 60 秒强探一次（防同进程内切焦点） */
#define FG_FAIL_S   10   /* 探失败后 10 秒内不重复砸 dumpsys */

/* 可观测性：每拍一次 tick，只有真的跑了 dumpsys 才 +1。 */
static long g_tick_n;
static long g_fg_probe_n;
static long g_fg_pids[FG_PIDS_MAX];
static int  g_fg_npid;
static char g_fg_cache[PKG_LEN];
static int  g_fg_cache_ok;
static long g_fg_probed_at;

/* 纯函数：空格/换行分隔的 PID 列表 → 升序数组。返回个数。单测直接喂字符串。 */
static int parse_pid_list(char *b, long *out, int max) {
  int c = 0;
  for (char *p = b; *p && c < max; ) {
    while (*p == '\n' || *p == '\r' || *p == ' ' || *p == '\t') p++;
    if (!*p) break;
    char *end = NULL;
    long v = strtol(p, &end, 10);
    if (end == p) break;
    if (v > 0) out[c++] = v;
    p = end;
  }
  for (int i = 1; i < c; i++) {
    long k = out[i];
    int j = i - 1;
    while (j >= 0 && out[j] > k) { out[j + 1] = out[j]; j--; }
    out[j + 1] = k;
  }
  return c;
}

/* 读 top-app 的 PID 集合。返回个数；-1 = 读不到（调用处回落到每拍探测）。 */
static int topapp_pids(long *out, int max) {
  int fd = open("/dev/cpuset/top-app/cgroup.procs", O_RDONLY);
  if (fd < 0) return -1;
  static char b[2048];
  ssize_t n = read(fd, b, sizeof b - 1);
  close(fd);
  if (n <= 0) return -1;
  b[n] = 0;
  return parse_pid_list(b, out, max);
}

static int same_pids(const long *a, int na, const long *b, int nb) {
  if (na != nb) return 0;
  for (int i = 0; i < na; i++)
    if (a[i] != b[i]) return 0;
  return 1;
}

/* ── 前台快路径：1:1 Kin Utils::getTopAppFast ──
   top-app cpuset 的 cgroup.procs（优）→ tasks → /proc/<pid>/cmdline，
   剥掉 ":xxx" 子进程后缀；300ms 缓存（空结果也缓存，避免扫描风暴）。
   不 fork、不 dumpsys，是 Kin 在 auto 模式下的标准前台来源。 */
static char g_fast_pkg[PKG_LEN];
static long g_fast_ms;
static int  g_fast_ready;
static char g_last_good[PKG_LEN];
static int  g_fast_black;
static int  g_fast_ambig;
static long g_last_good_ms;

static int fg_valid_pkg(const char *p) {
  if (!p || !*p || strlen(p) > 255) return 0;
  if (!strchr(p, '.')) return 0;
  if (strchr(p, '/')) return 0;
  for (const char *c = p; *c; c++)
    if (!(isalnum((unsigned char)*c) || *c == '.' || *c == '_')) return 0;
  return 1;
}

/* Kin 的黑名单语义：桌面 / 输入法 / systemui 不算"前台应用" */
static int fg_blacklisted(const char *p) {
  if (!p || !*p) return 1;
  static const char *exact[] = {
    "com.android.systemui", "com.android.inputmethod.latin",
    "com.google.android.inputmethod.latin", "com.android.phone",
    "com.miui.home", "com.oppo.launcher", "com.android.launcher3",
    "com.google.android.apps.nexuslauncher", "com.bbk.launcher2",
    "com.huawei.android.launcher", "com.sec.android.app.launcher",
    "com.coloros.launcher", "com.realme.launcher",
    /* OPPO 的"内容直达"等系统服务会挂一个窗口抢焦点，它不是前台应用，
       认它会让我们以为用户还停在那个服务上，分应用档位全失效。 */
    "com.coloros.colordirectservice", "com.coloros.assistantscreen",
    "com.oplus.eyeprotect", "com.coloros.safecenter",
  };
  for (size_t i = 0; i < sizeof exact / sizeof *exact; i++)
    if (!strcmp(p, exact[i])) return 1;
  if (strstr(p, "launcher")) return 1;      /* 各种桌面 */
  if (strstr(p, "inputmethod")) return 1;
  if (strstr(p, "accessibility")) return 1; /* 无障碍服务常驻 top-app，不是前台 */
  if (strstr(p, "ttsengine")) return 1;
  return 0;
}

/* 扫一遍 top-app，返回最像前台的包；want != NULL 时额外报告它是否还在 top-app。 */
static int fg_scan_top_app(char *best, size_t bn, int *want_found, const char *want,
                           int *saw_black, int *ambig) {
  static const char *paths[] = {
    "/dev/cpuset/top-app/cgroup.procs",
    "/dev/cpuset/top-app/tasks",
  };
  if (want_found) *want_found = 0;
  if (saw_black) *saw_black = 0;
  if (ambig) *ambig = 0;
  if (best && bn) best[0] = 0;
  for (size_t pi = 0; pi < sizeof paths / sizeof *paths; pi++) {
    int fd = open(paths[pi], O_RDONLY);
    if (fd < 0) continue;
    char buf[4096];
    ssize_t n = read(fd, buf, sizeof buf - 1);
    close(fd);
    if (n <= 0) continue;
    buf[n] = 0;
    char *save = NULL;
    for (char *t = strtok_r(buf, "\n", &save); t; t = strtok_r(NULL, "\n", &save)) {
      int pid = atoi(t);
      if (pid <= 0) continue;
      char cmdp[64], cmd[256];
      snprintf(cmdp, sizeof cmdp, "/proc/%d/cmdline", pid);
      int cf = open(cmdp, O_RDONLY);
      if (cf < 0) continue;
      ssize_t cn = read(cf, cmd, sizeof cmd - 1);
      close(cf);
      if (cn <= 0) continue;
      cmd[cn] = 0;
      char *colon = strchr(cmd, ':');
      if (colon) *colon = 0;
      if (!fg_valid_pkg(cmd)) continue;
      if (want && !strcmp(cmd, want) && want_found) *want_found = 1;
      /* Kin：best = cmd（后面的覆盖前面的），黑名单只在选出结果后判 */
      if (fg_blacklisted(cmd)) {
        if (saw_black) *saw_black = 1;
        continue;
      }
      /* Kin 的判定：只看"唯一候选"。原来后来者覆盖前者（last wins），
         上一个 App 的进程还活着时会被误当成前台，档位就挂错了 App。 */
      /* 查询"某包是否还在 top-app"是成员判定，不是选前台：
         这里遇到第二个候选就返回，A+B+want 的场景会漏判。 */
      if (want) continue;
      if (!best || !best[0]) {
        if (best && bn) snprintf(best, bn, "%s", cmd);
      } else if (strcmp(best, cmd)) {
        /* 出现第二个候选：歧义。和"只有黑名单"必须分开——
           混为一谈会让调用方以为前台是桌面，直接跳过慢探测。 */
        if (bn) best[0] = 0;
        if (ambig) *ambig = 1;
        return -1;
      }
    }
    /* 查询"某个包是否还在 top-app"时要扫完，不能撞到它就早退 */
    if (!want && best && best[0]) return 0;
  }
  return best && best[0] ? 0 : -1;
}

/* 300ms 缓存的快路径；拿不到返回 -1（并缓存空结果）。 */
static int fg_top_app_fast(char *out, size_t n) {
  long now = mono_ms();
  if (g_fast_ready && now - g_fast_ms < 300) {
    if (!g_fast_pkg[0]) return -1;
    snprintf(out, n, "%s", g_fast_pkg);
    return 0;
  }
  g_fast_ready = 1;
  g_fast_ms = now;
  int black = 0, ambig = 0;
  if (fg_scan_top_app(g_fast_pkg, sizeof g_fast_pkg, NULL, NULL, &black, &ambig)) {
    g_fast_pkg[0] = 0;
    /* 歧义 ≠ 只有黑名单：歧义要继续走慢探测，黑名单才跳过 */
    g_fast_black = ambig ? 0 : black;
    g_fast_ambig = ambig;
    return -1;
  }
  g_fast_black = 0;
  snprintf(out, n, "%s", g_fast_pkg);
  return 0;
}

/* 无障碍服务写进来的前台包名（App 侧 GameWatchService）。
 *
 * 为什么需要这条路：厂商 ROM 上 top-app cpuset 和 dumpsys 都可能拿不到真正的
 * 前台包。实测某台机器在游戏里一直报 com.android.incallui（通话界面的包名），
 * 于是"游戏在前台"永远不成立，游戏里也照常封顶。
 * 无障碍的 TYPE_WINDOW_STATE_CHANGED 带的就是系统认的窗口包名，最可靠。
 *
 * 协议：App 把包名写成一行，每次切窗口重写；服务在连上时每 20 秒刷一次 mtime
 * 当心跳。守护只读、不写；超过 TTL 没更新就认为服务被关了，回退原有探测。
 */
#define FG_ACC_FILE "/data/user/0/com.mess1on.socfreqcap/files/fg_acc"
/* Kin 的语义：推送只是"最近一次切换"，15 秒没更新就该让兜底接管。
   90 秒会把"上一个 App"当成前台太久，分应用档位跟着错。 */
#define FG_ACC_TTL_S 15
/* Kin App 的无障碍服务把前台包名写在这里，App 不必常开。
   /storage/emulated/0 走 FUSE，守护在 init 命名空间里可能读不到；
   /data/media/0 是同一份数据的底层路径，root 一定能读。按顺序试。 */
static const char *const FG_KIN_FILES[] = {
  "/data/media/0/Android/Kin/topapp.txt",
  "/storage/emulated/0/Android/Kin/topapp.txt",
  "/sdcard/Android/Kin/topapp.txt",
};
static char g_fg_src[8] = "sys";

/* 读一个"推送文件"：mtime 在 15 秒内、内容合法才算数。 */
static int fg_read_push(const char *path, char *out, size_t n) {
  struct stat st;
  if (stat(path, &st) != 0) return -1;
  long now = (long)time(NULL);
  if (st.st_mtime <= 0 || now - (long)st.st_mtime > FG_ACC_TTL_S) return -1;
  FILE *f = fopen(path, "r");
  if (!f) return -1;
  char buf[128] = {0};
  size_t r = fread(buf, 1, sizeof buf - 1, f);
  fclose(f);
  if (!r) return -1;
  char *nl = strchr(buf, '\n');
  if (nl) *nl = 0;
  for (char *c = buf; *c; c++) if (*c == '\r') *c = 0;
  if (!fg_valid_pkg(buf)) return -1;
  if (fg_blacklisted(buf)) return -1;   /* 桌面/输入法不算前台 */
  snprintf(out, n, "%s", buf);
  return 0;
}

static int fg_from_app(char *out, size_t n) {
  if (!cfg.fg_acc) return -1;
  /* Kin 的推送优先：它是窗口切换的直接结果，比 cpuset 更接近"用户看到的界面" */
  for (size_t i = 0; i < sizeof FG_KIN_FILES / sizeof *FG_KIN_FILES; i++) {
    if (fg_read_push(FG_KIN_FILES[i], out, n) == 0) {
      snprintf(g_fg_src, sizeof g_fg_src, "kin");
      return 0;
    }
  }
  if (fg_read_push(FG_ACC_FILE, out, n) == 0) return 0;
  return -1;
}

/* 带节流的前台探测。语义与 foreground_pkg 相同：0 = 拿到包名，-1 = 没拿到。 */
static int foreground_pkg_throttled_ex(char *out, int force) {
  /* 0) 无障碍给的前台包名优先：它是系统直接给的窗口包名，
        比 top-app cpuset 更接近"用户看到的那个界面"。300ms 缓存，
        避免每个快拍都 fopen 一次。 */
  {
    static char c_pkg[PKG_LEN];
    static long c_ms;
    static int c_ok = -1;
    long t = mono_ms();
    if (c_ok < 0 || t - c_ms >= 300) {
      c_ok = (fg_from_app(c_pkg, sizeof c_pkg) == 0) ? 1 : 0;
      c_ms = t;
    }
    if (c_ok) {
      /* 无障碍上报的是"最近一次通知的窗口包名"，切走后不一定更新：
         它停在游戏上时，用户其实早回到桌面/管理器了，状态就一直退不出游戏。
         这种"上报是游戏"的情况用 dumpsys 复核一次，不一致就以 dumpsys 为准。 */
      if (is_game(c_pkg)) {
        char chk[PKG_LEN] = {0};
        if (foreground_pkg(chk) == 0 && chk[0] && strcmp(chk, c_pkg) &&
            !focus_aux(chk) && !is_game_overlay(chk)) {
          snprintf(out, PKG_LEN, "%s", chk);
          snprintf(g_fg_src, sizeof g_fg_src, "sys");
          return 0;
        }
      }
      snprintf(out, PKG_LEN, "%s", c_pkg);
      /* fg_from_app 里已经把来源标成 kin 的，别在这里覆盖成 acc */
      if (strcmp(g_fg_src, "kin")) snprintf(g_fg_src, sizeof g_fg_src, "acc");
      return 0;
    }
    snprintf(g_fg_src, sizeof g_fg_src, "sys");
  }
  /* 1:1 Kin：优先 top-app cpuset 快路径（300ms 缓存、不 fork）；
     黑名单（桌面/输入法/systemui）→ 用 2s 内的 last_good；都没有才退回 dumpsys。 */
  {
    char fast[PKG_LEN];
    int fr = fg_top_app_fast(fast, sizeof fast);
    if (fr != 0 && g_fast_black) {
      out[0] = 0;
      return -1;                     /* 前台是桌面/输入法：按"没有前台应用"处理 */
    }
    if (fr == 0 && fast[0]) {
      /* top-app cpuset 里游戏进程会一直挂着（退到后台也还在 top-app 组），
         直接采信就会永远停在"游戏中"。这种情况下用 dumpsys 复核。 */
      if (is_game(fast)) {
        char chk[PKG_LEN] = {0};
        if (foreground_pkg(chk) == 0 && chk[0] && strcmp(chk, fast) &&
            !focus_aux(chk) && !is_game_overlay(chk)) {
          snprintf(out, PKG_LEN, "%s", chk);
          snprintf(g_last_good, sizeof g_last_good, "%s", chk);
          g_last_good_ms = mono_ms();
          return 0;
        }
      }
      snprintf(out, PKG_LEN, "%s", fast);
      snprintf(g_last_good, sizeof g_last_good, "%s", fast);
      g_last_good_ms = mono_ms();
      return 0;
    }
    long now = mono_ms();
    if (g_last_good[0] && g_last_good_ms > 0 && now - g_last_good_ms < 2000) {
      int in_top = 0;
      char tmp[PKG_LEN];
      fg_scan_top_app(tmp, sizeof tmp, &in_top, g_last_good, NULL, NULL);
      if (in_top) {
        /* 小窗盖住游戏时游戏仍在 top-app，可以直接采信；
           但"游戏退到后台"时它也还在 top-app，这种情况必须用 dumpsys 复核，
           否则会永远停在游戏中。 */
        if (!is_game(g_last_good)) {
          snprintf(out, PKG_LEN, "%s", g_last_good);
          return 0;
        }
        char chk[PKG_LEN] = {0};
        if (foreground_pkg(chk) == 0 && chk[0] && !strcmp(chk, g_last_good)) {
          snprintf(out, PKG_LEN, "%s", g_last_good);
          return 0;
        }
      }
    }
  }
  long pids[FG_PIDS_MAX];
  int np = topapp_pids(pids, FG_PIDS_MAX);
  long now = mono_sec();
  int changed = 1;
  if (np >= 0) {
    changed = !same_pids(pids, np, g_fg_pids, g_fg_npid);
    for (int i = 0; i < np; i++) g_fg_pids[i] = pids[i];
    g_fg_npid = np;
  }
  long ttl = g_fg_cache_ok ? FG_FORCE_S : FG_FAIL_S;
  if (!force && !changed && g_fg_probed_at > 0 && now - g_fg_probed_at < ttl) {
    if (!g_fg_cache_ok) return -1;      /* 上一拍也没探到：别每拍都砸一次 */
    /* 缓存里是游戏时不能吃满 60 秒：游戏退到后台并不改变 top-app 的 PID 集合，
       集合不变就永远命中缓存，状态也就永远退不出游戏。这里压到 3 秒重探。 */
    if (is_game(g_fg_cache) && now - g_fg_probed_at >= 3) {
      /* 继续往下走，真的探一次 */
    } else {
      snprintf(out, PKG_LEN, "%s", g_fg_cache);
      return 0;
    }
  }
  int rc = foreground_pkg(out);
  g_fg_probe_n++;
  g_fg_probed_at = now ? now : 1;
  if (rc == 0) {
    snprintf(g_fg_cache, sizeof g_fg_cache, "%s", out);
    g_fg_cache_ok = 1;
  } else {
    g_fg_cache[0] = 0;
    g_fg_cache_ok = 0;
  }
  return rc;
}

static int foreground_pkg_throttled(char *out) {
  return foreground_pkg_throttled_ex(out, 0);
}

/* 多窗口扫描 TTL（ASB V64 / Kin ProbeCadence）：重载或 GPU/CPU 已起来 8s，
   中等活动 25s，安静 120s。省掉的是"游戏不是顶层包时才用得上"的那次 fork。 */
static int multi_window_ttl_s(void) {
  if (!cfg.probe_cadence) return 0;          /* 0 = 每次强制探测（旧行为） */
  int gpu = gpu_busy_pct();
  int cpu = g_cpu_overall;
  if (g_sm.fsm >= SMART_HEAVY) return 8;
  if ((gpu >= 50) || (cpu >= 50)) return 8;
  if ((gpu >= 25) || (cpu >= 30)) return 25;
  return 120;
}

/* 包名比较：忽略进程后缀（:xxx）。部分游戏的前台窗口报的是 */
static int pkg_base_eq(const char *a, const char *b) {
  size_t la = strcspn(a, ":");
  size_t lb = strcspn(b, ":");
  return la == lb && !strncmp(a, b, la);
}

static int is_game(const char *pkg) {
  for (int i = 0; i < g_npkg; i++)
    if (pkg_base_eq(g_pkgs[i], pkg)) return 1;
  return 0;
}

/* 分应用档位（app_modes.conf）                                        */

/* 一行一条，值是以下三种之一 */
#define MODE_FULL (-1)
#define MODE_KEEP (-2)
#define MODE_SOFF (-3)   /* 熄屏时交还，亮屏仍按全局 */
struct app_mode {
  char pkg[PKG_LEN];
  int pct;    /* MODE_FULL / MODE_KEEP / MODE_SOFF / 0（CPU 跟随全局）或 1..100 */
  int big;    /* 0 = 跟随 pct/全局；否则 BIG 簇 1..100 */
  int little; /* 0 = 跟随 pct/全局；否则 LITTLE 簇 1..100 */
  int gpu;    /* 0 = GPU 跟随全局，否则 1..100 */
};
static struct app_mode g_modes[MAX_PKG];
static int g_nmode;
static uint64_t g_mode_stamp;

/* 当前生效的应用档位：包名 + 值。空串 = 没有生效中的专属档位 */
static char g_app[PKG_LEN];
static int g_app_pct;
static int g_app_big;
static int g_app_little;
/* 应用专属 GPU 档位，0 = 跟随全局 GPU_PCT。full 走交还系统那条路，不在这里。 */
static int g_app_gpu;

/* 读一个档位文件。路径做成参数，便于指向临时件而不改用户生效的配置。 */
static int load_app_modes_from(const char *path) {
  uint64_t stamp = file_stamp(path);
  if (!stamp) { g_nmode = 0; g_mode_stamp = 0; return 0; }
  if (stamp == g_mode_stamp) return g_nmode;
  FILE *f = fopen(path, "r");
  if (!f) return g_nmode;
  g_nmode = 0;
  char line[512];
  while (fgets(line, sizeof line, f) && g_nmode < MAX_PKG) {
    trim(line);
    if (!line[0] || *line == '#') continue;
    char *eq = strchr(line, '=');
    if (!eq) continue;
    *eq = 0;
    char *pkg = line, *val = eq + 1;
    trim(pkg);
    trim(val);
    /* 值后面允许跟一段注释：学习写回来的那条长这样 */
    char *hash = strchr(val, '#');
    if (hash) { *hash = 0; trim(val); }
    /* 包名必须含点且字符合法：和 api.sh 的 is_package 同一套判据。 */
    if (!pkg[0] || !strchr(pkg, '.') || strlen(pkg) >= PKG_LEN) continue;
    for (char *c = pkg; *c; c++)
      if (!isalnum((unsigned char)*c) && *c != '.' && *c != '_') { pkg[0] = 0; break; }
    if (!pkg[0]) continue;
    int pct = 0, gpuv = 0, bigv = 0, litv = 0;
    char *colon = strchr(val, ':');
    char *gpu_part = NULL;
    if (colon) {
      *colon = 0;
      gpu_part = colon + 1;
      trim(val);
      trim(gpu_part);
    }
    if (!val[0] && (!gpu_part || !gpu_part[0])) continue;
    char *slash = strchr(val, '/');
    if (slash) {
      /* big/little：只给 BIG 和 LITTLE 两档；MID/MID2 跟随全局。 */
      *slash = 0;
      char *bp = val, *lp = slash + 1;
      trim(bp); trim(lp);
      if (!bp[0] || !lp[0]) continue;
      if (bp[strspn(bp, "0123456789")] || lp[strspn(lp, "0123456789")]) continue;
      bigv = atoi(bp);
      litv = atoi(lp);
      if (bigv < 1 || bigv > 100 || litv < 1 || litv > 100) continue;
    } else if (!val[0]) {
      /* :40 = 只设 GPU，CPU 四档全部跟随全局 */
    } else if (!strcmp(val, "full") || !strcmp(val, "FULL")) {
      if (gpu_part) continue;   /* full 不带 GPU 段 */
      pct = MODE_FULL;
    } else if (!strcmp(val, "keep") || !strcmp(val, "KEEP")) {
      if (gpu_part) continue;
      pct = MODE_KEEP;      /* 只影响熄屏；亮屏仍按全局分档 */
    } else if (!strcmp(val, "soff") || !strcmp(val, "SOFF")) {
      if (gpu_part) continue;
      pct = MODE_SOFF;      /* 熄屏时交还系统；亮屏仍按全局分档 */
    } else if (val[strspn(val, "0123456789")]) {
      continue;             /* 非纯数字 */
    } else {
      pct = atoi(val);
      if (pct < 1 || pct > 100) continue;
    }
    if (gpu_part && gpu_part[0]) {
      if (gpu_part[strspn(gpu_part, "0123456789")]) continue;
      gpuv = atoi(gpu_part);
      if (gpuv < 1 || gpuv > 100) continue;
    }
    int dup = 0;
    for (int i = 0; i < g_nmode; i++)
      if (!strcmp(g_modes[i].pkg, pkg)) {
        g_modes[i].pct = pct;
        g_modes[i].big = bigv;
        g_modes[i].little = litv;
        g_modes[i].gpu = gpuv;
        dup = 1;
        break;
      }
    if (dup) continue;      /* 同一包重复出现：取后一条，不再加一行 */
    snprintf(g_modes[g_nmode].pkg, PKG_LEN, "%s", pkg);
    g_modes[g_nmode].pct = pct;
    g_modes[g_nmode].big = bigv;
    g_modes[g_nmode].little = litv;
    g_modes[g_nmode].gpu = gpuv;
    g_nmode++;
  }
  fclose(f);
  g_mode_stamp = stamp;
  log("分应用档位已加载: %d 条", g_nmode);
  return g_nmode;
}

static void load_app_modes(void) { load_app_modes_from(MODE_FILE); }

/* 应用分类：视频/社交/阅读。分类上限只压不抬，写入时与全局/应用档取更低。 */
enum { CAT_VIDEO = 0, CAT_SOCIAL = 1, CAT_READING = 2, CAT_TOOL = 3, CAT_COUNT = 4 };
static const char *const g_cat_names[CAT_COUNT] = {"video", "social", "reading", "tool"};
static int g_cat_cpu[CAT_COUNT][4] = {
  {44, 44, 44, 44}, {55, 55, 55, 55}, {50, 50, 50, 50}, {0, 0, 0, 0}};
static int g_cat_gpu[CAT_COUNT] = {0, 0, 0, 0};
struct cat_pkg { char pkg[PKG_LEN]; int cat; };
static struct cat_pkg g_catpkgs[MAX_PKG];
static int g_ncatpkg;
static int g_cat_idx = -1;
static int g_cat_gpu_cur;
static uint64_t g_cat_stamp;
static uint64_t g_cat_def_stamp;

static int cat_id(const char *s) {
  for (int i = 0; i < CAT_COUNT; i++)
    if (!strcasecmp(s, g_cat_names[i])) return i;
  return -1;
}

static void cat_parse_file(const char *path, int with_packages) {
  FILE *f = fopen(path, "r");
  if (!f) return;
  char line[512];
  while (fgets(line, sizeof line, f)) {
    trim(line);
    if (!line[0] || line[0] == '#') continue;
    char *eq = strchr(line, '=');
    if (!eq) continue;
    *eq = 0;
    char *k = line, *v = eq + 1;
    while (*k == ' ' || *k == '\t') k++;
    while (*v == ' ' || *v == '\t') v++;
    char *ke = k + strlen(k);
    while (ke > k && (ke[-1] == ' ' || ke[-1] == '\t')) *--ke = 0;
    char *ve = v + strlen(v);
    while (ve > v && (ve[-1] == ' ' || ve[-1] == '\t')) *--ve = 0;
    char *us = strchr(k, '_');
    if (!us) {
      int cat = cat_id(k);
      if (with_packages && cat >= 0 && strchr(v, '.') && g_ncatpkg < MAX_PKG) {
        snprintf(g_catpkgs[g_ncatpkg].pkg, PKG_LEN, "%s", v);
        g_catpkgs[g_ncatpkg].cat = cat;
        g_ncatpkg++;
      }
      continue;
    }
    *us = 0;
    int cat = cat_id(k);
    const char *field = us + 1;
    if (cat < 0) continue;
    if (!strcmp(field, "gpu")) {
      g_cat_gpu[cat] = clampi(atoi(v), 0, 100, 0);
    } else if (!strcmp(field, "cpu")) {
      int pct = clampi(atoi(v), 0, 100, g_cat_cpu[cat][0]);
      for (int t = 0; t < 4; t++) g_cat_cpu[cat][t] = pct;
    } else if (!strcmp(field, "cpu_big")) {
      g_cat_cpu[cat][0] = clampi(atoi(v), 0, 100, g_cat_cpu[cat][0]);
    } else if (!strcmp(field, "cpu_mid2")) {
      g_cat_cpu[cat][1] = clampi(atoi(v), 0, 100, g_cat_cpu[cat][1]);
    } else if (!strcmp(field, "cpu_mid")) {
      g_cat_cpu[cat][2] = clampi(atoi(v), 0, 100, g_cat_cpu[cat][2]);
    } else if (!strcmp(field, "cpu_little")) {
      g_cat_cpu[cat][3] = clampi(atoi(v), 0, 100, g_cat_cpu[cat][3]);
    }
  }
  fclose(f);
}

static void cat_load_paths(const char *user, const char *defs) {
  for (int c = 0; c < CAT_COUNT; c++) {
    int d = c == CAT_VIDEO ? 44 : c == CAT_SOCIAL ? 55 : c == CAT_TOOL ? 0 : 50;
    for (int t = 0; t < 4; t++) g_cat_cpu[c][t] = d;
  }
  g_cat_gpu[CAT_VIDEO] = g_cat_gpu[CAT_SOCIAL] = g_cat_gpu[CAT_READING] = g_cat_gpu[CAT_TOOL] = 0;
  g_ncatpkg = 0;
  /* defaults 只提供按芯片算好的数值；包名归属仍以用户文件为准。 */
  if (defs) cat_parse_file(defs, 0);
  if (user) cat_parse_file(user, 1);
}

static void load_app_categories(void) {
  const char *path = CAT_FILE;
  uint64_t stamp = file_stamp(path);
  if (!stamp) { path = CAT_FALLBACK; stamp = file_stamp(path); }
  uint64_t dstamp = file_stamp(CAT_DEFAULTS);
  if (stamp == g_cat_stamp && dstamp == g_cat_def_stamp) return;
  g_cat_stamp = stamp;
  g_cat_def_stamp = dstamp;
  cat_load_paths(stamp ? path : NULL, dstamp ? CAT_DEFAULTS : NULL);
}

static int cat_lookup(const char *pkg) {
  if (!pkg || !pkg[0]) return -1;
  for (int i = 0; i < g_ncatpkg; i++)
    if (pkg_base_eq(g_catpkgs[i].pkg, pkg)) return g_catpkgs[i].cat;
  return -1;
}

static long cap_with_cat(const struct policy *p, long want) {
  if (g_screen_off) return want;
  /* 分类只收紧：分类帽比当前目标高时不要抬帽，否则一换应用就把动态档顶回去 */
  if (p->cat_cap > 0 && (want <= 0 || p->cat_cap < want)) return p->cat_cap;
  return want;
}

static void category_apply(const char *pkg) {
  int cat = cat_lookup(pkg);
  /* 画像自动匹配：没显式配置、也没命中分类的应用，落到「其他」档（默认 0 = 不覆盖） */
  if (cat < 0 && cfg.app_profile && pkg && pkg[0]) cat = CAT_TOOL;
  g_cat_idx = cat;
  g_cat_gpu_cur = cat >= 0 ? g_cat_gpu[cat] : 0;
  for (int i = 0; i < g_npol; i++) {
    g_pol[i].cat_cap = 0;
    int t = g_pol[i].tier & 3;
    int pct = cat >= 0 ? g_cat_cpu[cat][t] : 0;
    if (pct > 0) g_pol[i].cat_cap = cap_from_pct(&g_pol[i], pct);
  }
}

static void category_clear(void) {
  g_cat_idx = -1;
  g_cat_gpu_cur = 0;
  for (int i = 0; i < g_npol; i++) g_pol[i].cat_cap = 0;
}

/* 命中返回 1 并给出 CPU 统一值 / BIG / LITTLE / GPU 四段 */
static int mode_lookup(const char *pkg, int *out, int *out_big, int *out_little,
                       int *out_gpu) {
  if (!pkg || !pkg[0]) return 0;
  for (int i = 0; i < g_nmode; i++)
    if (pkg_base_eq(g_modes[i].pkg, pkg)) {
      if (out) *out = g_modes[i].pct;
      if (out_big) *out_big = g_modes[i].big;
      if (out_little) *out_little = g_modes[i].little;
      if (out_gpu) *out_gpu = g_modes[i].gpu;
      return 1;
    }
  return 0;
}

/* 前台类型码：对齐 Android ApplicationInfo.CATEGORY_*（Kin 日志里的「类型=N」）。
   我们没有 PackageManager 类别，用游戏名单 + 自有分类映射：
   0=GAME / 2=VIDEO / 4=SOCIAL / 5=NEWS，其余 -1（未知）。 */
static int fg_type_code(void) {
  if (g_fg[0] && is_game(g_fg)) return 0;
  if (g_cat_idx == CAT_VIDEO) return 2;
  if (g_cat_idx == CAT_SOCIAL) return 4;
  if (g_cat_idx == CAT_READING) return 5;
  return -1;
}

/* Kin 的 INFO 契约：前台变化 / FSM 切换 / 60s 心跳都打同一行。
   详细指标仍由「智能模式：…」与 status 提供。 */
static void smart_log_fg(void) {
  log("前台: %s 类型=%d FSM=%s", g_fg[0] ? g_fg : "-", fg_type_code(),
      smart_fsm_name(g_sm.fsm));
  g_smart_fg_log_ms = mono_ms();
}

/* ── 相机保持（Kin camera_hold）：相机前台时 caps 软钳到 hwmax×pct%（默认 80） ── */
static int camera_is(const char *pkg) {
  if (!pkg || !*pkg) return 0;
  static const char *builtin[] = {
    "com.android.camera", "com.oplus.camera", "com.coloros.camera",
    "com.google.android.GoogleCamera", "com.miui.camera", "com.huawei.camera",
    "com.samsung.android.cameraxservice", "com.meitu.meiyancamera",
    "com.lemon.lv", "com.ss.android.ugc.aweme.lite.camera",
  };
  for (size_t i = 0; i < sizeof builtin / sizeof *builtin; i++)
    if (!strcmp(pkg, builtin[i])) return 1;
  if (cfg.camera_pkgs[0]) {
    char b[256];
    snprintf(b, sizeof b, "%s", cfg.camera_pkgs);
    char *save = NULL;
    for (char *t = strtok_r(b, ", ", &save); t; t = strtok_r(NULL, ", ", &save))
      if (!strcmp(t, pkg)) return 1;
  }
  return 0;
}

static int camera_hold_update(const char *fg) {
  if (!cfg.camera_hold) {
    int changed = g_cam_hold;
    g_cam_hold = 0;
    return changed;
  }
  int on = camera_is(fg);
  if (on != g_cam_hold) {
    g_cam_hold = on;
    log("相机保持：%s（caps 软钳到 %d%%）", on ? "进入" : "退出",
        cfg.camera_hold_pct);
    return 1;
  }
  return 0;
}

/* 重算每个 policy 的封顶值。app_pct>0 = 四档统一；app_big/app_little>0 = */
static void set_caps_tiers(int app_pct, int app_big, int app_little, const char *why) {
  for (int i = 0; i < g_npol; i++) {
    int t = g_pol[i].tier & 3;
    int pct, explicit = 0, big_min_hit = 0;
    if (t == 0 && app_big > 0) {
      pct = app_big;
      explicit = 1;
    } else if (t == 3 && app_little > 0) {
      pct = app_little;
      explicit = 1;
    } else if (app_pct > 0) {
      pct = app_pct;
      explicit = 1;
    } else {
      pct = cfg.pct[t];
    }
    /* 超大核省电：全局 BIG 没被应用单独指定时压到最低频 */
    if (!explicit && cfg.big_min && t == 0) {
      pct = 1;
      explicit = 1;
      big_min_hit = 1;
    }
    if (pct < 1 || pct > 100) pct = 1;
    /* 专属档位也吃实时偏移（热了照样降），但不吃充电态那块地板 */
    pct = big_min_hit ? 1 : eff_pct(pct, explicit);
    g_pol[i].pct = pct;
    g_pol[i].cap = cap_floor_apply(&g_pol[i],
                                   snap_freq(&g_pol[i], cap_from_pct(&g_pol[i], pct)));
  }
  if (app_pct > 0 || app_big > 0 || app_little > 0)
    log("  封顶重算（%s 专属档位 %d/%d/%d）", why, app_pct, app_big, app_little);
  else log("  封顶重算（%s）", why);
}

static void set_caps(int app_pct, const char *why) {
  set_caps_tiers(app_pct, 0, 0, why);
}

/* GPU 的生效值。只吃温控与电量阶梯两项收紧偏移，PSI 不参与 */
static long gpu_target_for(int base_pct, int delta) {
  int pct = (base_pct > 0 ? base_pct : cfg.gpu_pct) + delta;
  if (pct < 1) pct = 1;
  if (pct > 100) pct = 100;
  return gpu_snap(pct);
}

static long gpu_target(void) {
  int base = g_app_gpu > 0 ? g_app_gpu : cfg.gpu_pct;
  if (!g_screen_off && g_cat_gpu_cur > 0) base = g_cat_gpu_cur;
  if (cfg.strategy == 1) {
    int cap = cfg.fsm_gpu[g_sm.fsm] > 0 ? cfg.fsm_gpu[g_sm.fsm]
                                         : kSmartGpuPct[g_sm.fsm];
    if (cap > 0 && cap < base) base = cap;
  }
  struct adapt a;
  adapt_snapshot(&a);
  /* 充电地板同样抬 GPU：只抬 CPU 不抬 GPU，插电打游戏仍会被 GPU 上限 */
  /* GPU 只吃"收紧"项：温控 + 电量阶梯。PSI 是 CPU 排队信号 */
  int d = -(a.th_steps * cfg.ad.th_step) - (cfg.auto_batt ? a.batt_cut : 0);
  if (cfg.ad.th_high > 0 && a.temp_m >= cfg.ad.th_high * 1000 &&
      (cfg.th_protect <= 0 || a.temp_m < cfg.th_protect * 1000))
    d -= cfg.ad.th_step;
  if (cfg.th_protect > 0 && a.temp_m >= cfg.th_protect * 1000) d -= cfg.ad.th_step * 2;
  if (cfg.strategy == 1) d = cfg.auto_batt ? -a.batt_cut : 0;
  /* 应用 GPU 档是用户明确设的，电量阶梯不往下盖它。 */
  if (g_app_gpu > 0) d += a.batt_cut;
  /* 和 CPU 同一口径：有收紧时不抬充电地板 */
  if (g_app_gpu <= 0 && !g_screen_off && a.chg_on && a.chg_pct > base && d >= 0)
    base = a.chg_pct;
  return gpu_target_for(base, d);
}

/* 把 GPU 上限写到当前目标值。force=0 时目标没变就不重复写。 */
static void apply_gpu_cap(int force) {
  if (!g_gpu.ok) return;
  long t = gpu_target();
  if (!force && t == g_gpu.active) return;
  write_gpu(t, 0);
  g_gpu.active = t;
}

/* GPU 稳态巡检：厂商 boost/调频会把上限顶回去，CPU 那条巡检管不到它。 */
static void gpu_patrol(void) {
  if (!g_gpu.ok) return;
  long t = gpu_target();
  long got = read_num(g_gpu.max_node);
  if (g_gpu.ged) got = gpu_ged_freq_of((int)got);
  else if (g_gpu.max_is_mhz && got > 0) got *= 1000000;
  if (got > t) write_gpu(t, 0);
  g_gpu.active = t;
  gpu_min_to_floor();
  /* 厂商 powerhal / 调试口可能把 idle_timer 改回 80：每轮补一次 */
  kgsl_idle_trim();
}

/* 动态封顶（持续负载驱动的三档天花板） */
#define SUP_FALL       20    /* busy<20：计入降档 */
#define SUP_RELEASE_MID   75 /* 中间→最优解：要求更高，避免两级连跳 */
#define SUP_LEVEL_HOLD_S  20 /* 换档后先稳这么久，再允许继续升/降。
                                  * 6 秒会让档位在阈值附近来回跳，每跳一次重写 max，
                                  * walt 一被写就顶到帽上——表现就是 cpu 一直贴在封顶值。 */
/* 风格参数（SUP_STYLE）：均衡中间档 90%，省电 85% */
static int sup_mid(void)        { return sup_power() ? 85 : 90; }
static int sup_fall_ticks(void) { return sup_power() ? 2 : 3; }

static int g_sup_fall_n;    /* 连续低载计数 */
static int g_sup_up_n;      /* 连续高载计数：2 拍才放一档，滤掉滑动抖动 */
static int g_sup_release_n; /* 连续高载计数：连续过线才放档 */
static long g_sup_level_at; /* 当前档位进入时刻，换档后先稳住 */
static int g_sup_last_busy = -1; /* 最近一次压制负载样本，仅 status 诊断用 */
static int g_sup_chg_pause; /* 插电暂停中（插电不封顶策略） */
static long g_sup_reapply_at; /* 上次补写 boost/uclamp 的时刻 */
/* 内核钳制记忆：写 max 被夹回（目标低于该簇实际下限）时记住回读值 */
static long g_sup_stuck[MAX_POLICY];
static long g_sup_stuck_at[MAX_POLICY];

static int sup_floor(void) { return sup_power() ? 70 : 75; }

static int sup_pct(void) {
  if (g_sup_level == SUP_FLOOR_LV) return sup_floor();
  if (g_sup_level == SUP_MID_LV) return sup_mid();
  return 100;
}

/* 附加层（uclamp.max / cpuset / hispeed）用哪一档 */
static int sup_profile_level(void) {
  /* 省电风格连最优解也用中间档的 uclamp，避免一开就顶满 */
  if (sup_power()) return SUP_MID_LV;
  return g_sup_level == SUP_MID_LV ? SUP_MID_LV : SUP_OPT;
}

/* 静置档的帽子按"本簇真实频点"选，不再依赖 960 MHz 一定存在，也不用 2×hw_min 猜。
 *
 *   lo   = max(scaling_min_freq, hw_min)     当前有效下限
 *   mid  = 满足 lo < OPP <= base*85% 的最大频点
 *   idle = 满足 lo < OPP <= mid 且 OPP >= 960MHz 的最小频点
 *
 * 读不到频点表、没有 mid：保持 base 不猜；有 mid 没有 idle：就用 mid。
 * 静置帽不会超过 mid，也不会反向上抬（之前 2×hw_min 在低频机型上会抬到中间档之上）。 */
static long sup_idle_cap(const struct policy *p, long base) {
  long lo = p->hw_min > 0 ? p->hw_min : 0;
  char b[4096], path[224];
  snprintf(path, sizeof path, "%s/scaling_min_freq", p->dir);
  long smin = read_num(path);
  if (smin > lo) lo = smin;

  snprintf(path, sizeof path, "%s/scaling_available_frequencies", p->dir);
  if (read_file(path, b, sizeof b)) return base;

  long v[96];
  int n = 0;
  char *save = NULL;
  for (char *t = strtok_r(b, " \t\n", &save); t; t = strtok_r(NULL, " \t\n", &save)) {
    if (!isdigit((unsigned char)*t)) continue;
    long f = strtol(t, NULL, 10);
    if (f <= 0) continue;
    if (n < (int)(sizeof v / sizeof *v)) v[n++] = f;
  }
  if (n == 0) return base;

  long ceiling = base > 0 ? base * 85 / 100 : 0;
  long mid = 0;
  for (int i = 0; i < n; i++)
    if (v[i] > lo && ceiling > 0 && v[i] <= ceiling && v[i] > mid) mid = v[i];
  if (mid <= 0) return base;

  long idle = 0;
  for (int i = 0; i < n; i++) {
    if (v[i] <= lo || v[i] > mid || v[i] < 960000) continue;
    if (idle == 0 || v[i] < idle) idle = v[i];
  }
  return idle > 0 ? idle : mid;
}

static long sup_cap_for(const struct policy *p) {
  if (g_sup_level <= SUP_OPT) return p->cap;
  /* V2.0 没有"静置档降帽"这一层：低载只是不再抬频，不会把 max 压到 960。
     这条是 V2.2 残留，退出静置时又因为"cur<=封顶就跳过"格不上来，
     表现就是小核 cpumax 长期卡在 960MHz。按 V2.0 语义直接去掉。 */
  if (g_sup_level == SUP_FLOOR_LV)
    return p->cap;
  long want = p->cap * sup_pct() / 100;
  if (p->hw_min > 0 && want < p->hw_min) want = p->hw_min;
  return cap_floor_apply(p, snap_freq(p, want));
}

/* 用户设的进阶最低频；0 = 没设，返回 0。目标夹在 hw_min 与当前封顶之间 */
static long user_min_for(const struct policy *p) {
  int pct = cfg.min_pct[p->tier & 3];
  if (pct < 1) return 0;
  long want = p->hw_max * pct / 100;
  want = snap_freq(p, want);
  if (p->hw_min > 0 && want < p->hw_min) want = p->hw_min;
  /* 分类帽才是实际生效的封顶；只按全局 cap 算会造出 min > max */
  long cap = cap_with_cat(p, p->cap);
  if (cap > 0 && want > cap) want = cap;
  /* 窗口守护：下限贴着封顶时 governor 没有下降空间，空载也跑在封顶上 */
  long wf = window_floor(p, cap);
  if (wf > 0 && want > wf) want = wf;
  return want;
}

/* 模块自己的下限目标：用户设了就用用户的，否则用硬件最低。 */
static long min_floor_for(const struct policy *p) {
  long u = user_min_for(p);
  return u > 0 ? u : p->hw_min;
}

/* 下限压放（记账）。on=0 时只还原本策略压过的，不动系统后来的改写。 */
/* ── 下限仲裁层（唯一写 scaling_min_freq 的地方）──
   各子系统只"提交请求"，不再自己写节点。优先级（高→低）：
     用户 CPU_MIN_PCT > 状态包络(FSM) > 跟随下限(限频) > 压制静置 > 硬件最低
   仲裁结果再过窗口守护（至少比封顶低 N 档），最后交给 floor_commit() 写。 */
enum { FLOOR_HW = 0, FLOOR_SUP, FLOOR_FOLLOW, FLOOR_FSM, FLOOR_USER, FLOOR_SRC_N };

static long g_floor_req[MAX_POLICY][FLOOR_SRC_N];

static void floor_req_set(int i, int src, long hz) {
  if (i < 0 || i >= MAX_POLICY || src < 0 || src >= FLOOR_SRC_N) return;
  g_floor_req[i][src] = hz > 0 ? hz : 0;
}

static void floor_req_clear(int i) {
  if (i < 0 || i >= MAX_POLICY) return;
  memset(g_floor_req[i], 0, sizeof g_floor_req[i]);
}

/* 仲裁：取最高优先级的有效请求；再过窗口守护 */
static long floor_pick(const struct policy *p, int i) {
  long t = p->hw_min > 0 ? p->hw_min : 0;
  for (int s = FLOOR_SUP; s < FLOOR_SRC_N; s++)
    if (g_floor_req[i][s] > t) t = g_floor_req[i][s];
  /* 实际生效帽可能是分类帽；按 p->cap 仲裁会让下限越过它，形成 min > max */
  long cap = cap_with_cat(p, p->cap);
  long wf = window_floor(p, cap);
  if (wf > 0 && t > wf) t = wf;
  if (p->hw_min > 0 && t < p->hw_min) t = p->hw_min;
  if (cap > 0 && t > cap) t = cap;
  return t;
}

/* 亮屏常态的 CPU 下限巡检（CPU_MIN_LOCK）。
 *
 * 平台侧（MTK PPM / 厂商 powerhint / perfd）在插电、boost 期间会把 cpufreq
 * 的硬下限抬到 1.8~2.2GHz。这时写 scaling_min_freq 是"写成功但被当场夹回"：
 * store_scaling_min_freq() 返回写入长度（不算错），policy->min 却停在平台的
 * 下限上，回读拿到的那个数不是"内核拒绝写入"，而是平台此刻的下限，会随
 * 插拔电/温控漂移（本机 policy7 在 1.85M / 2.0M / 2.15M 之间跳）。
 *
 * 所以夹回不再算"失败"：记下"被平台钉在 X"，按簇退避 60→180→300→600 秒
 * 封顶，永不"本启动放弃"；插拔电、亮屏、改配置/状态立刻清零重探。
 * 写完隔一拍（约 1 秒）再复核，区分"当场被夹"和"写成功后被人覆盖"。 */
static long g_min_writes, g_min_last, g_min_fail_at;
static int  g_min_fails;                  /* 夹回累计，只在 status 里展示 */
static int  g_min_pfails[MAX_POLICY];     /* 每簇连续夹回次数，决定退避长度 */
static int  g_min_giveup[MAX_POLICY];     /* 1 = 该簇正被平台下限钉住 */
static long g_min_pinned[MAX_POLICY];     /* 最近一次夹回值（平台下限） */
static long g_min_logpin[MAX_POLICY];     /* 上次打过日志的钉住值，同值不重复报 */
static long g_min_log_at[MAX_POLICY];     /* 上次打日志的时间（同一簇 60s 一条） */
static long g_min_target[MAX_POLICY];
static long g_min_next[MAX_POLICY];       /* 该簇下次允许重探的时间 */
static long g_min_pend_at[MAX_POLICY];    /* > now：写完还没复核 */
static long g_min_pend_val[MAX_POLICY];
static int  g_min_pend_soft[MAX_POLICY];  /* 1 = 只要"不低于目标"就算成功 */
static int  g_min_pend_chg[MAX_POLICY];   /* 写入时的充电态，只给日志用 */
static int  g_min_chg = -1;               /* 上一拍充电态，-1 = 还没读过 */

/* 退避阶梯：封顶 10 分钟，绝不"本启动放弃"。 */
static long min_backoff_sec(int fails) {
  static const long step[] = {60, 180, 300, 600};
  int n = (int)(sizeof step / sizeof step[0]);
  if (fails <= 1) return step[0];
  return step[fails >= n ? n - 1 : fails - 1];
}

/* 清掉所有退避/夹回记忆，下一拍立刻重探（why 只用于日志）。 */
static void cpu_min_reset_backoff(const char *why) {
  int any = 0;
  for (int i = 0; i < g_npol; i++) {
    if (g_min_pfails[i] || g_min_giveup[i] || g_min_next[i]) any = 1;
    g_min_pfails[i] = 0;
    g_min_giveup[i] = 0;
    g_min_next[i] = 0;
    g_min_pinned[i] = 0;
    g_min_logpin[i] = 0;
    g_min_pend_at[i] = 0;
  }
  if (g_min_fails) any = 1;
  g_min_fails = 0;
  g_min_fail_at = 0;
  g_min_last = 0;
  if (any && why) log("CPU 下限：%s，退避清零重新探底", why);
}

/* 一簇"达成"：清掉该簇退避；之前被钉过的补一行放开日志。 */
static void min_note_ok(int i, long cur) {
  if (g_min_giveup[i] || g_min_pfails[i])
    log("CPU 下限：%s 已生效（%ld），平台下限放开",
        g_pol[i].name, cur > 0 ? cur : g_min_target[i]);
  g_min_pfails[i] = 0;
  g_min_giveup[i] = 0;
  g_min_next[i] = 0;
  g_min_pinned[i] = 0;
  g_min_logpin[i] = 0;
  g_min_fails = 0;
}

/* 一簇"没达成"：记平台下限 + 按簇退避，日志带上充电态便于定位。 */
static void min_note_clamp(int i, long target, long got, int charging) {
  int n = ++g_min_pfails[i];
  long wait = min_backoff_sec(n);
  long now = mono_sec();
  g_min_giveup[i] = 1;
  g_min_pinned[i] = got;
  g_min_next[i] = now + wait;
  g_min_fails++;
  g_min_fail_at = now;
  /* 同一个钉住值只报一次；平台换档（回读值变了）再报，且同一簇 60s 最多一条 */
  if (got > 0 && got != g_min_logpin[i] && now - g_min_log_at[i] >= 60) {
    g_min_logpin[i] = got;
    g_min_log_at[i] = now;
    log("CPU 下限：%s 目标 %ld，平台下限夹在 %ld（%s，第 %d 次，%ld 秒后重探）",
        g_pol[i].name, target, got, charging ? "插电中" : "未插电", n, wait);
  }
}

/* 平台帽（max 侧）清零：配置/状态/亮屏/插拔电一变就重探，别把旧帽带过去。 */
static void cap_vendor_reset(const char *why) {
  int any = 0;
  for (int i = 0; i < g_npol; i++) {
    if (g_pol[i].vcap > 0) any = 1;
    g_pol[i].vcap = 0;
    g_pol[i].vcap_at = 0;
    g_pol[i].vcap_fails = 0;
  }
  if (any && why) log("CPU 上限：%s，平台帽记忆清零重探", why);
}

/* 配置/状态刚变过：清掉 30 秒节流与退避，下一拍立刻按新下限写一次。 */
static void cpu_min_refresh(void) {
  cpu_min_reset_backoff(NULL);
  cap_vendor_reset(NULL);
}

/* 只还原本模块按“进阶最低频/下限锁”压过的簇，不动 suppression 或厂商 */
static void cpu_min_restore_user(void) {
  for (int i = 0; i < g_npol; i++) {
    if (g_min_target[i] <= 0) continue;
    char path[256];
    snprintf(path, sizeof path, "%s/scaling_min_freq", g_pol[i].dir);
    boost_restore_path(path);
    g_min_target[i] = 0;
  }
}

static void floor_commit(int i, long target, int soft, long now);

/* 退出压制，只清标志与还原下限，不动天花板 */
static void sup_cancel(void) {
  g_sup_level = 0;
  g_sup_fall_n = 0;
  g_sup_up_n = 0;
  g_sup_release_n = 0;
  g_sup_level_at = 0;
  g_sup_reapply_at = 0;
}

/* 退出压制并回到生效封顶：留在常态的暂停点（熄屏、配置关闭）用。 */
/* 只清压制状态，不碰任何节点。
   交权（游戏/满血/充电/暂停）期间改配置时用它：sup_exit() 会写 CPU max 和后端帽，
   而同一个游戏不会每轮重新 unlock_game()，写一次就把交权废掉了。 */
static void sup_exit_soft(void) {
  sup_cancel();
  suppress_boost_restore();
  suppress_smooth_restore();
  suppress_gov_restore();
}

static void sup_exit(void) {
  sup_cancel();
  suppress_boost_restore();
  suppress_smooth_restore();
  suppress_gov_restore();
  /* 归零档（最优解）仍然在压制态里，只是没有硬封顶：这时把 uclamp 还原成 max
     等于白设。真正的退出（游戏/充电/暂停/卸载）才还原。 */
  if (!(suppress_on() && g_sup_level == SUP_OPT)) {
    suppress_uclamp_restore();
    suppress_extra_restore();
  }
  for (int i = 0; i < g_npol; i++) {
    char path[256];
    long want = cap_with_cat(&g_pol[i], g_pol[i].cap);
    snprintf(path, sizeof path, "%s/scaling_max_freq", g_pol[i].dir);
    long cur = read_num(path);
    if (cur < 0) continue;          /* 簇离线：节点读不到，跳过 */
    if (want > 0 && cur != want) {
      /* V2.0：只压高帽，不往回抬。cur < want 说明厂商/平台压得更低，
         除非这个值就是本模块上一轮写的，否则保留。 */
      if (cur < want) {
        int own = g_pol[i].max_owned > 0 && cur == g_pol[i].max_owned;
        if (!own) continue;
      }
      if (!write_journaled(NODES_JOURNAL, path, want)) {
        long got = read_num(path);
        g_pol[i].last_cap = want;
        g_pol[i].last_got = got > 0 ? got : want;
        be_apply_max(&g_pol[i], want);
      }
    }
  }
}

/* 每个快拍调一次（亮屏常态尾部，1s 粒度）。 */
static void suppress_tick(void) {
  if (!suppress_on()) return;
  long nows = mono_sec();
  /* 系统在切前台/亮屏时会把 input_boost_ms 恢复成 100，手指一滑就重新抬频。 */
  suppress_boost_apply();
  if (!g_sup_reapply_at || nows - g_sup_reapply_at >= 60) {
    suppress_uclamp_apply();
    g_sup_reapply_at = nows;
  }
  /* 逐簇贴顶会把"刚好停在 cap"误判成饥饿：静置档的 cap 本身就是 */
  int busy = cpu_busy_pct_ex(1);
  if (busy < 0) busy = SUP_FALL;           /* 无样本：按"不升不压"处理 */
  g_sup_last_busy = busy;
  /* 快退：任一核 ≥80% 或最忙簇均值 ≥60%，立刻回最优解，不等 20 秒驻留。
     无有效样本（busy<0）时不降档也不快退。 */
  if (busy >= 0 && g_sup_level != SUP_OPT && (g_core_peak >= 80 || busy >= 60)) {
    g_sup_level = SUP_OPT;
    g_sup_level_at = nows;
    g_sup_release_n = 0; g_sup_up_n = 0; g_sup_fall_n = 0;
    log("动态封顶：检测到高负载（peak %d%% / 簇 %d%%），立即退出低档", g_core_peak, busy);
  }
  int hungry = 0;
  int i;
  if (g_sup_level_at == 0) g_sup_level_at = nows;
  int stable = nows - g_sup_level_at >= SUP_LEVEL_HOLD_S;
  if (g_sup_level >= SUP_MID_LV) {
    if (stable && busy >= SUP_RELEASE_MID) {
      if (g_sup_release_n < 5) g_sup_release_n++;
    } else {
      g_sup_release_n = 0;
    }
    hungry = g_sup_release_n >= 2;
  } else {
    g_sup_release_n = 0;
  }
  if (hungry) {
    /* 连续高载才放一档：单次滑动/切屏的瞬时顶帽不把天花板拉回满频。 */
    if (g_sup_up_n < 2) {
      g_sup_up_n++;
    } else {
      if (g_sup_level == SUP_FLOOR_LV) {
        g_sup_level = SUP_MID_LV;
        g_sup_level_at = nows;
        g_sup_release_n = 0;
        log("动态封顶：活动恢复，回到 %d%%", sup_pct());
      } else if (g_sup_level == SUP_MID_LV) {
        g_sup_level = SUP_OPT;
        g_sup_level_at = nows;
        g_sup_release_n = 0;
        log("动态封顶：持续高载，放开到最优解");
      }
      g_sup_up_n = 0;
    }
    g_sup_fall_n = 0;
  } else if (busy < SUP_FALL) {
    g_sup_up_n = 0;
    /* 无饥饿且占用低：连续 N 拍收到中间档 */
    if (g_sup_fall_n < sup_fall_ticks()) g_sup_fall_n++;
    else if (g_sup_level == SUP_OPT && stable) {
      g_sup_level = SUP_MID_LV;
      g_sup_level_at = nows;
      g_sup_fall_n = 0;
      log("动态封顶：持续低载，收到 %d%%", sup_pct());
    } else if (g_sup_level == SUP_MID_LV && stable) {
      g_sup_level = SUP_FLOOR_LV;
      g_sup_level_at = nows;
      g_sup_fall_n = 0;
      log("动态封顶：仍然低载，收到静置档 %d%%", sup_pct());
    }
  } else {
    /* 负载在释放线以下：保持当前档不升不降 */
    g_sup_fall_n = 0;
    g_sup_up_n = 0;
  }
  /* 天花板写入：只写与当前值不同的拍（level 0 时等价于 1s 巡检压回）。 */
  for (i = 0; i < g_npol; i++) {
    char path[256];
    long want = cap_with_cat(&g_pol[i], sup_cap_for(&g_pol[i]));
    snprintf(path, sizeof path, "%s/scaling_max_freq", g_pol[i].dir);
    long cur = read_num(path);
    /* 回读值不等于当初写不进去的那个值，或已经达到目标：退避前提已消失。 */
    if (g_sup_stuck[i] && cur > 0 &&
        (cur != g_sup_stuck[i] || cur == want))
      g_sup_stuck[i] = 0;
    if (g_sup_stuck[i] && want <= g_sup_stuck[i] &&
        nows - g_sup_stuck_at[i] < 600)
      continue;                              /* 已知写不进去：退避 */
    if (cur > 0 && cur != want) {
      /* 当前帽比目标更低：可能是厂商/官方调度压下来的，不要抬回去。
         只有当前值确实是本模块上一轮写下的档位时，才允许随压制档位回升。 */
      if (cur < want) {
        int own = g_pol[i].last_got > 0 && cur == g_pol[i].last_got &&
                  cur == g_pol[i].last_cap;
        if (!own) continue;
      }
      /* 压制帽低于当前下限时先让下限让路，否则 min > max 会被内核拒绝，
         既写不进封顶，又会每秒重复一次注定失败的写入。 */
      char mpath[256];
      snprintf(mpath, sizeof mpath, "%s/scaling_min_freq", g_pol[i].dir);
      long floor = read_num(mpath);
      if (floor > 0 && want > 0 && floor > want) {
        long wf = window_floor(&g_pol[i], want);
      /* 封顶本来就贴着硬件最低时，频点表里凑不出 N 档，window_floor 返回 0：
         这时直接落到硬件最低，否则 min 会一直顶在 max 上。 */
      if (wf <= 0 && g_pol[i].hw_min > 0 && g_pol[i].hw_min < want)
        wf = g_pol[i].hw_min;
        if (wf > 0 && wf < floor && !write_journaled(NODES_JOURNAL, mpath, wf)) {
          long got_min = read_num(mpath);
          if (got_min > 0 && got_min < floor) floor = got_min;
        }
        if (floor > want) {
          g_sup_stuck[i] = cur;
          g_sup_stuck_at[i] = nows;
          continue;
        }
      }
      if (!write_journaled(NODES_JOURNAL, path, want)) {
        long got = read_num(path);
        if (got == cur && got != want) {     /* 写了没动：被内核夹住 */
          g_sup_stuck[i] = got;
          g_sup_stuck_at[i] = nows;
        } else {
          g_sup_stuck[i] = 0;                /* 写进去了（或值变了） */
        }
        g_pol[i].last_cap = want;
        g_pol[i].last_got = got > 0 ? got : want;
        be_apply_max(&g_pol[i], want);
      } else {
        /* 内核直接拒写（例如平台下限仍高于目标）：按当前帽退避，别每拍重试 */
        g_sup_stuck[i] = cur;
        g_sup_stuck_at[i] = nows;
      }
    }
  }
  /* 档位换了就换 uclamp.max / cpuset / hispeed；同一档内幂等补写 */
  suppress_extra_apply();
}

/* 模式切换                                                           */

/* 配置指纹：变了才需要重新探测分档，重启时无需 */
static uint64_t cfg_stamp(void) {
  return file_stamp(CFG_FILE);
}

/* force：配置变更或启动时为 1，无条件重写一遍。 */
/* 建目录（含父级）。数据目录 /data/adb/soc_freqcap 不在解包范围内 */
static void mkdir_p(const char *path) {
  char tmp[256];
  size_t n = strlen(path);
  if (n >= sizeof tmp) return;
  memcpy(tmp, path, n + 1);
  for (size_t i = 1; i <= n; i++) {
    if (tmp[i] == '/' || tmp[i] == 0) {
      char save = tmp[i];
      tmp[i] = 0;
      mkdir(tmp, 0700);          /* 已存在时失败无所谓，继续往下建 */
      tmp[i] = save;
    }
  }
}

/* 开机至今的秒数。用 /proc/uptime 而不是墙钟 */
static long uptime_sec(void) {
  char b[64];
  if (read_file("/proc/uptime", b, sizeof b)) return -1;
  double u = strtod(b, NULL);
  return u <= 0 ? -1 : (long)u;
}

/* 屏幕是否亮着。只在 SCREEN_UNCAP=1 时才被调用，*/
static int screen_awake(void) {
  FILE *f = popen("timeout 2 dumpsys power 2>/dev/null | grep -m1 mWakefulness", "r");
  if (!f) return 1;
  char line[256];
  int awake = 1, got = 0;
  while (fgets(line, sizeof line, f)) {
    if (strstr(line, "Awake")) { awake = 1; got = 1; break; }
    if (strstr(line, "Asleep") || strstr(line, "Dozing")) { awake = 0; got = 1; break; }
  }
  int rc = pclose(f);
  if (!got || rc != 0) return 1;
  return awake;
}

/* 亮屏信号取值：blank 语义 0=亮、1=灭；backlight 语义 >0=亮、0=灭。 */
int screen_value_on(long v, int invert) {
  if (v < 0) return -1;
  return invert ? (v == 0) : (v > 0);
}

/* current_now 归一化成 mA。PJZ110 实测是 mA 且充电为负（与 AOSP 常见约定相反） */
long batt_current_ma(long raw, int unit_ma) {
  long a = raw < 0 ? -raw : raw;
  return unit_ma ? a : a / 1000;
}

/* 10A 以上的手机电流不可能出现；超过这个量级肯定是 µA 节点。 */
#define BATT_CURRENT_UA_MIN 10000
long batt_current_ma_auto(long raw, int unit_ma, int auto_unit) {
  long a = raw < 0 ? -raw : raw;
  if (a >= BATT_CURRENT_UA_MIN) return a / 1000;
  if (auto_unit) return a;
  return unit_ma ? a : a / 1000;
}

static long batt_current_ma_now(void) {
  long raw;
  if (!read_signed(cfg.batt_current_path, &raw)) return -1;
  return batt_current_ma_auto(raw, cfg.batt_current_ma_unit, cfg.batt_current_auto);
}

/* 深度空闲纯步进。返回 0=不变、1=进入深睡、2=电流突增（让调用方做一次亮屏确认）。 */
int idle_step(long *ema, int *hold, long ma, int valid,
              int idle_ma, int hold_cycle, int wake_delta) {
  if (!valid) { *hold = 0; return 0; }
  if (*ema <= 0) { *ema = ma; *hold = 0; return 0; }
  int wake = (ma > *ema + wake_delta);
  *ema = (*ema * 7 + ma) / 8;
  if (wake) { *hold = 0; return 2; }
  if (ma < idle_ma) {
    if (++*hold >= hold_cycle) return 1;
  } else {
    *hold = 0;
  }
  return 0;
}

/* 挑一个亮屏信号：用户指定 > fb0/blank > 任意 backlight/brightness。 */
static void screen_state_init(void) {
  char want[192];
  snprintf(want, sizeof want, "%s", cfg.screen_state_path);
  /* 已经因为假归零降级过，且用户没改 SCREEN_STATE_PATH：保持 dumpsys 兜底。 */
  if (g_scr_fallback && !strcmp(want, g_scr_cfg_seen)) {
    g_scr_path[0] = 0;
    g_scr_invert = 0;
    g_scr_check = 0;
    log("亮屏信号继续使用 dumpsys 兜底（配置未变）");
    return;
  }
  snprintf(g_scr_cfg_seen, sizeof g_scr_cfg_seen, "%s", want);
  g_scr_fallback = 0;
  g_scr_path[0] = 0;
  g_scr_invert = 0;
  g_scr_bad = 0;
  g_scr_check = 0;
  if (cfg.screen_state_path[0]) {
    if (!access(cfg.screen_state_path, F_OK)) {
      snprintf(g_scr_path, sizeof g_scr_path, "%s", cfg.screen_state_path);
      g_scr_invert = strstr(g_scr_path, "blank") ? 1 : 0;
    } else {
      log("WARN 亮屏信号 %s 不存在，改为自动挑选", cfg.screen_state_path);
    }
  }
  /* 优先已知可用的节点：三星 One UI 的 panel0-backlight 才是真值 */
  if (!g_scr_path[0]) {
    static const char *const pref[] = {
        "/sys/class/backlight/panel0-backlight/brightness",
        "/sys/class/backlight/panel0-backlight/actual_brightness",
        "/sys/class/leds/lcd-backlight/brightness",
        "/sys/class/backlight/panel/brightness",
        "/sys/class/backlight/panel/actual_brightness",
        NULL
    };
    for (int i = 0; pref[i]; i++) {
      if (access(pref[i], F_OK)) continue;
      snprintf(g_scr_path, sizeof g_scr_path, "%s", pref[i]);
      g_scr_invert = 0;
      break;
    }
  }
  if (!g_scr_path[0] && !access("/sys/class/graphics/fb0/blank", F_OK)) {
    snprintf(g_scr_path, sizeof g_scr_path, "%s", "/sys/class/graphics/fb0/blank");
    g_scr_invert = 1;
  }
  if (!g_scr_path[0]) {
    DIR *d = opendir("/sys/class/backlight");
    if (d) {
      struct dirent *e;
      while ((e = readdir(d))) {
        if (e->d_name[0] == '.') continue;
        char t[224];
        snprintf(t, sizeof t, "/sys/class/backlight/%s/brightness", e->d_name);
        if (!access(t, F_OK)) {
          snprintf(g_scr_path, sizeof g_scr_path, "%s", t);
          g_scr_invert = 0;
          break;
        }
      }
      closedir(d);
    }
  }
  if (g_scr_path[0])
    log("亮屏信号: %s（%s）", g_scr_path,
        g_scr_invert ? "blank 0=亮" : "亮度>0=亮");
  else {
    g_scr_fallback = 1;
    log("WARN 没有可用的亮屏信号，改用 dumpsys power 兜底");
  }
}

static int screen_sig_read(void) {
  if (!g_scr_path[0]) return -1;
  return screen_value_on(read_num(g_scr_path), g_scr_invert);
}

/* ACTIVE 态判断是否已经熄屏。信号说灭时用 dumpsys 复核一次 */
static int screen_is_off_now(int force_check) {
  int sig = screen_sig_read();
  if (sig == 0) {
    if (screen_awake()) {
      g_scr_bad++;
      log("WARN 亮屏信号说灭但系统仍 Awake（%d/3）", g_scr_bad);
      if (g_scr_bad >= 3 && g_scr_path[0]) {
        g_scr_path[0] = 0;
        g_scr_fallback = 1;
        log("停用亮屏信号，改用 dumpsys power 兜底（重载配置也不再启用）");
      }
      return 0;
    }
    g_scr_bad = 0;
    return 1;
  }
  if (sig < 0 && !force_check) return 0;   /* 暂时当亮屏，保守 */
  if (!force_check) return 0;
  return screen_awake() ? 0 : 1;           /* 每 6 轮兜底校验一次 */
}

/* SCREEN_OFF 态是否已经亮屏。主判据是 sysfs；读不到时每 6 轮问一次 dumpsys。 */
static int screen_wake_seen(void) {
  int sig = screen_sig_read();
  if (sig == 1) return 1;
  if (sig < 0 || ++g_scr_check >= 6) {
    g_scr_check = 0;
    return screen_awake();
  }
  return 0;
}

/* 开机满血窗口是否还在有效。service.sh 写的是"第几秒结束"（uptime 口径） */
static int boot_boost_active(void) {
  long until = read_num(BOOT_BOOST_FILE);
  if (until <= 0) return 0;
  long up = uptime_sec();
  if (up < 0) return 0;                 /* 读不到 uptime 就当窗口不在，保守压回 */
  if (up >= until) { unlink(BOOT_BOOST_FILE); return 0; }
  return 1;
}

/* 超大核离线：只关最高频簇，游戏/满血时先把核拉回在线。 */
#define BIG_OFF_JOURNAL RUN_DIR "/bigoffline.saved"
static int g_big_offline_on;

/* 上电顺序必须从小到大：同一簇里先叫醒低号核，再叫醒高号核。
   反着写（cpu7 先于 cpu6）在部分高通内核上会把簇电源状态打乱。 */
struct bo_saved {
  char path[256];
  char val[16];
  unsigned mode;
  int cpu;
};
static int bo_saved_cmp(const void *a, const void *b) {
  int x = ((const struct bo_saved *)a)->cpu;
  int y = ((const struct bo_saved *)b)->cpu;
  return (x > y) - (x < y);
}
static int big_offline_restore_online(const char *tag) {
  FILE *f = fopen(BIG_OFF_JOURNAL, "r");
  if (!f) return 0;
  struct bo_saved e[MAX_CORES];
  int n = 0, failed = 0;
  char ln[640];
  while (n < MAX_CORES && fgets(ln, sizeof ln, f)) {
    if (sscanf(ln, "%255s %15s %o", e[n].path, e[n].val, &e[n].mode) != 3)
      continue;
    const char *p = strstr(e[n].path, "/cpu");
    e[n].cpu = p ? atoi(p + 4) : 999;
    n++;
  }
  fclose(f);
  if (n > 1) qsort(e, n, sizeof e[0], bo_saved_cmp);
  for (int i = 0; i < n; i++) {
    if (access(e[i].path, F_OK)) { failed = 1; continue; }
    char cur[16] = {0};
    if (write_str(e[i].path, e[i].val) ||
        read_file(e[i].path, cur, sizeof cur) || strcmp(cur, e[i].val))
      failed = 1;
    usleep(100000);
  }
  if (failed) {
    log("WARN 超大核离线：%s上电未全部完成，保留快照下次重试", tag);
    return -1;
  }
  unlink(BIG_OFF_JOURNAL);
  log("超大核离线：%s，已按 cpu 号从小到大上电", tag);
  return n;
}

static int big_cpu_list(int *out, int max) {
  static int ids[MAX_CORES];
  static int n = -1;
  if (n < 0) {
    n = 0;
    struct policy all[MAX_POLICY];
    int na = detect_policies_raw(all);
    long ladder[MAX_POLICY];
    int m = na > 0 ? build_ladder(all, na, ladder) : 0;
    for (int c = 0; c < MAX_CORES; c++) {
      if (!core_exists(c)) continue;
      int pol = core_policy_of(c);
      if (pol < 0) continue;
      for (int i = 0; i < na; i++) {
        if (all[i].pol_no != pol) continue;
        if (tier_key_of(ladder, m, all[i].hw_max) == 0 && n < MAX_CORES)
          ids[n++] = c;
        break;
      }
    }
  }
  int k = n > max ? max : n;
  memcpy(out, ids, (size_t)k * sizeof *out);
  return k;
}

static int cpu_online_path(int c, char *out, size_t n) {
  return snprintf(out, n, CPUBASE "/cpu%d/online", c);
}

static int boot_completed_now(void) {
  char b[92] = "";
  return __system_property_get("sys.boot_completed", b) > 0 && b[0] == '1';
}

static void big_offline_restore(const char *why) {
  int had = access(BIG_OFF_JOURNAL, F_OK) == 0;
  if (!had && !g_big_offline_on) return;
  if (had) big_offline_restore_online("关闭");
  g_big_offline_on = 0;

  int ids[MAX_CORES];
  int nb = big_cpu_list(ids, MAX_CORES);
  if (had && nb > 0) {
    /* 等内核把核拉回 online 再交还频率，最多等 2.5s。 */
    for (int try = 0; try < 25; try++) {
      int all = 1;
      for (int i = 0; i < nb; i++) {
        char path[96];
        cpu_online_path(ids[i], path, sizeof path);
        if (read_num(path) != 1) { all = 0; break; }
      }
      if (all) break;
      usleep(100000);
    }
  }
  int off = 0;
  for (int i = 0; i < nb; i++) {
    char path[96];
    cpu_online_path(ids[i], path, sizeof path);
    if (read_num(path) == 0) off++;
  }
  if (off) log("WARN 超大核离线：%s后仍有 %d 个核未上线", why, off);
  else log("超大核离线：%s，超大核已上线", why);
}

/* 启动时先恢复离线核再探测 policy；这里不初始化 big_cpu_list 缓存。 */
static void big_offline_restore_boot(void) {
  if (access(BIG_OFF_JOURNAL, F_OK)) return;
  big_offline_restore_online("启动");
  struct topo_entry topo[MAX_CORES];
  int tn = topo_load(topo, MAX_CORES, NULL);
  if (tn <= 0) usleep(200000);
  for (int try = 0; try < 25; try++) {
    int all = 1;
    for (int i = 0; i < tn; i++) {
      char path[96];
      cpu_online_path(topo[i].cpu, path, sizeof path);
      if (access(path, F_OK)) continue;
      if (read_num(path) != 1) { all = 0; break; }
    }
    if (all) break;
    usleep(100000);
  }
  log("超大核离线：启动前已恢复离线核");
}

static int big_offline_vendor_blocked(void) {
  static int cached = -1;
  if (cached < 0) {
    char b[64] = "", m[64] = "";
    __system_property_get("ro.product.brand", b);
    __system_property_get("ro.product.manufacturer", m);
    cached = !strncasecmp(b, "honor", 5) || !strncasecmp(m, "honor", 5) ||
             !strncasecmp(b, "huawei", 6) || !strncasecmp(m, "huawei", 6);
  }
  return cached;
}

static void big_offline_apply(void) {
  static long log_at = -600, fail_at = 0;
  if (!cfg.big_offline) {
    if (g_big_offline_on) big_offline_restore("关闭");
    return;
  }
  if (big_offline_vendor_blocked()) {
    static int warned;
    if (!warned) {
      warned = 1;
      log("超大核离线：荣耀/华为内核不支持热插拔，已跳过");
    }
    return;
  }
  /* 第一次在这个运行实例上开离线：先把完整拓扑写下来，导出才不会把
     只剩小核的现状重新分档。 */
  if (access(TOPO_FILE, F_OK)) topology_save();
  if (!boot_completed_now() || boot_boost_active()) return;

  int ids[MAX_CORES];
  int nb = big_cpu_list(ids, MAX_CORES);
  if (nb <= 0) return;

  int total = 0, big_online = 0;
  for (int c = 0; c < MAX_CORES; c++) {
    char path[96];
    cpu_online_path(c, path, sizeof path);
    if (!access(path, F_OK)) {
      if (read_num(path) == 1) total++;
    } else if (core_exists(c)) {
      total++;  /* 没有 online 节点的小核按常在线算 */
    }
  }
  for (int i = 0; i < nb; i++) {
    char path[96];
    cpu_online_path(ids[i], path, sizeof path);
    if (read_num(path) == 1) big_online++;
  }
  /* 单 policy 机器会把所有核判成 BIG：至少留一颗在线，绝不整机关核。 */
  if (total <= 0 || big_online >= total) {
    static int warned;
    if (!warned) {
      warned = 1;
      log("WARN 超大核离线：关掉后没有剩余在线核，跳过");
    }
    return;
  }

  int changed = 0, failed = 0;
  for (int i = nb - 1; i >= 0; i--) {
    char path[96];
    cpu_online_path(ids[i], path, sizeof path);
    long cur = read_num(path);
    if (cur != 1) continue;
    str_write_journaled(BIG_OFF_JOURNAL, path, "0");
    if (read_num(path) == 0) changed++;
    else failed++;
  }

  long now = mono_sec();
  if (changed) {
    g_big_offline_on = 1;
    if (now - log_at >= 600) {
      log_at = now;
      log("超大核离线：已关闭 %d 个核%s", changed,
          failed ? "（部分内核拒绝 offline）" : "");
    }
  } else if (failed && now - fail_at >= 300) {
    fail_at = now;
    log("WARN 超大核离线：内核拒绝 offline，%d 个核仍在线", failed);
  }
}

/* 只做 CPU 上限巡检，不碰 state/权限。apply_normal 和熄屏 keep 轻巡检共用。 */
static long g_capfloor_log_at = -600;  /* 初值 -600：开机头 10 分钟也能打第一条 */
/* 厂商 perf/热控每隔几秒把 max 顶回去时，巡检每拍都会写一次 */
static long g_restore_log_at[MAX_POLICY];

/* 限频模式的跟随下限（Scene 式）：
   负载落在 [lo, hi) 用低档百分比，≥ hi 用高档；< lo 回硬件最低。
   hi_mode 带迟滞（由 cpu_min_patrol 维护），避免在阈值上抖动。 */
static int g_capmin_hi_mode;

/* 平台帽退避阶梯：5 → 15 → 60 → 180 秒，封顶 3 分钟。 */
static long vcap_backoff_sec(int fails) {
  static const long step[] = {5, 15, 60, 180};
  if (fails <= 1) return step[0];
  return step[fails >= 4 ? 3 : fails - 1];
}

/* WALT 的频率类节点跟随封顶（默认关，页面「高级选项」里开）。

   walt 除了 hispeed_freq/hispeed_load，还有两个按满频调出来的频率节点：

     rtg_boost_freq    RTG（实时组：音频/渲染等）任务的最低频
                       本机原值 787200（policy0）/ 864000（policy6）
     hispeed_cond_freq 条件跳点，原值 787200 / 0（0 = 禁用该机制）

   厂商是按满频调的。封顶压到比它们更低时，这两个值已经高于封顶，
   等于没有任何约束（写进去也会被 scaling_max_freq 夹回去）。
   开启后按 min(原值, 当前封顶) 收，封顶抬回来时自动跟着回去。

   原值为 0 的节点保持 0（0 是禁用语义，不能改成正数）。
   关闭开关时还原首次读到的原值，不是无脑写 0。 */
static long g_waltf_orig[MAX_POLICY][2];
static const char *const WALT_FREQ_NODES[] = { "rtg_boost_freq", "hispeed_cond_freq" };
#define WALT_FREQ_N ((int)(sizeof WALT_FREQ_NODES / sizeof *WALT_FREQ_NODES))

static void walt_follow_apply(void) {
  for (int i = 0; i < g_npol; i++) {
    char gov[32] = {0}, gp[256];
    snprintf(gp, sizeof gp, "%s/scaling_governor", g_pol[i].dir);
    if (read_file(gp, gov, sizeof gov)) continue;
    trim(gov);
    if (!gov[0] || is_vendor_gov(gov)) continue;
    long cap = cap_with_cat(&g_pol[i], g_pol[i].cap);
    /* 下限跟的是"实际生效的封顶"，不是意图值：max 侧为了压封顶会把下限
       先让开，如果这里还按意图 cap（更高）算，就会把下限立刻抬回去，
       两边互相打架，结果 min 停在旧高位、max 也压不下去。 */
    {
      char mpath2[256];
      snprintf(mpath2, sizeof mpath2, "%s/scaling_max_freq", g_pol[i].dir);
      long live = read_num(mpath2);
      if (live > 0 && live < cap) cap = live;
    }
    for (int k = 0; k < WALT_FREQ_N; k++) {
      char path[320];
      snprintf(path, sizeof path, "%s/%s/%s", g_pol[i].dir, gov,
               WALT_FREQ_NODES[k]);
      if (access(path, F_OK)) continue;          /* 该内核没这个节点 */
      long cur = read_num(path);
      if (cur < 0) continue;
      if (!cfg.gov_walt_follow) {
        /* 关掉时把原值还回去；留下 0 表示“这台机器没有需要还原的节点” */
        if (g_waltf_orig[i][k] > 0 && cur != g_waltf_orig[i][k]) {
          write_journaled(NODES_JOURNAL, path, g_waltf_orig[i][k]);
          g_waltf_orig[i][k] = 0;
        }
        continue;
      }
      if (g_waltf_orig[i][k] <= 0) g_waltf_orig[i][k] = cur;  /* 首次记原值 */
      if (g_waltf_orig[i][k] <= 0) continue;  /* 原值 0 = 机制禁用，别动 */
      if (cap <= 0) continue;
      long want = g_waltf_orig[i][k] < cap ? g_waltf_orig[i][k] : cap;
      if (cur == want) continue;
      write_journaled(NODES_JOURNAL, path, want);
    }
  }
}

/* ── 辅助调速器 ─────────────────────────────────────────────
 *
 * 思路来自 Scene 的 Limiter：内核自带的调速器在某些场景下要么太激进、要么太钝，
 * 这里用用户态按"实际负载 + 固定余量"自己算一个上限，直接写 scaling_max_freq。
 *
 *   next = 当前频率 × 负载 + 余量
 *
 * 余量是固定的（不是百分比），所以低频时余量占比大、高频时占比小，
 * 天然形成"低频敢降、高频收着"的效果，这一点和 Scene 的取舍一致。
 * 降频侧用近 N 拍的负载做平滑（prefer 决定取平均还是取峰值），避免抖动。
 *
 * 采样用 /proc/stat 按簇累加（perf event 要额外权限，代价不划算），
 * 节奏是 1 秒一拍，比 Scene 的 10ms 粗，但我们是压功耗不是追帧。
 */
#define LIM_WIN 16
static long g_lim_target[MAX_POLICY];
static int  g_lim_pct[MAX_POLICY];        /* 当前收紧百分比（100 = 不限制） */
static long g_lim_applied[MAX_POLICY];

/* ── 提交一：只记录"这条节点是不是 limiter 自己写的" ──
   写前值 base、写后回读 last_readback、是否确认持有 owned。
   同值未写不新建所有权：值相等不代表是我们写的（厂商也可能写同一个值）。 */
struct lim_owner {
  int  valid;          /* 有记录 */
  int  owned;          /* 确认由 limiter 写入并回读一致 */
  int  matched_nowrite;/* 值相等但没有写动作，仅用于诊断 */
  long base;           /* 首次确认写入前的值 */
  long last_readback;  /* 最近一次确认的读回 */
};
static struct lim_owner g_own_max[MAX_POLICY];
static struct lim_owner g_own_min[MAX_POLICY];

enum lim_write_result { LIM_NO_WRITE, LIM_WRITE_OK, LIM_WRITE_FAILED };

/* before/readback < 0 表示未知。o 必须已按节点身份校验过。 */
static void lim_observe(struct lim_owner *o, long before, long requested,
                        enum lim_write_result result, long readback) {
  if (!o) return;

  if (result == LIM_WRITE_OK) {
    /* 只有"真实写入 + 回读等于请求值 + 写前值有效且不同"才算新建/续期。
       回读不符或未知：这次写入没有形成可信所有权，作废旧会话。 */
    if (before >= 0 && before != requested && readback == requested) {
      if (!o->valid || !o->owned) o->base = before;   /* 新会话才取写前值 */
      o->valid = 1;
      o->owned = 1;
      o->matched_nowrite = 0;
      o->last_readback = readback;
    } else {
      o->owned = 0;
    }
    return;
  }

  if (result == LIM_WRITE_FAILED) {
    /* 保留旧所有权的前提：本来就持有、写前值与失败后回读都等于上次确认值。
       不能把诊断记录升成 owner。 */
    if (o->valid && o->owned &&
        before >= 0 && before == o->last_readback &&
        readback >= 0 && readback == o->last_readback) {
      o->owned = 1;
    } else {
      o->owned = 0;
    }
    return;
  }

  /* LIM_NO_WRITE：值已等于目标，但没有发生写入。
     只更新诊断位，绝不改 valid/base/last_readback，更不能取得所有权。 */
  o->matched_nowrite = (o->valid && o->owned && readback >= 0 &&
                        readback == o->last_readback) ? 1 : 0;
}

/* 巡检让路/恢复判断用：有记录、确认持有、当前读回仍等于上次确认值 */
static int lim_still_owns(const struct lim_owner *o, long cur) {
  return o && o->valid && o->owned && cur >= 0 && cur == o->last_readback;
}
static int  g_lim_probe = -1;   /* SF_LIM_PROBE=1 才输出影子探针 */    /* 速率限制后的实际目标 */
static int  g_lim_low_n[MAX_POLICY];      /* 连续低载计数 */
static int  g_lim_high_n[MAX_POLICY];     /* 连续高载计数 */
static int  g_lim_load[MAX_POLICY];
static int  g_lim_map[MAX_POLICY][16], g_lim_mapn[MAX_POLICY];
static int  g_lim_ready;

static int limiter_active(void) {
  if (!cfg.limiter) return 0;
  if (g_screen_off) return 0;
  if (!strcmp(g_state, "normal")) return cfg.limiter_apps;
  /* 游戏里也开：只有"真游戏"这一支，满血应用仍然交还 */
  if (!strcmp(g_state, "game") && !strcmp(g_reason, "game")) return cfg.limiter_games;
  return 0;
}

/* 每簇管哪几颗核：affected_cpus 是现成的，比按 tier 猜可靠 */
static void lim_build_map(void) {
  for (int i = 0; i < g_npol; i++) {
    char path[256], b[256];
    g_lim_mapn[i] = 0;
    snprintf(path, sizeof path, "%s/affected_cpus", g_pol[i].dir);
    if (read_file(path, b, sizeof b)) continue;
    char *save = NULL;
    for (char *t = strtok_r(b, " \n", &save); t && g_lim_mapn[i] < 16;
         t = strtok_r(NULL, " \n", &save)) {
      int c = atoi(t);
      if (c >= 0 && c < 32) g_lim_map[i][g_lim_mapn[i]++] = c;
    }
  }
  g_lim_ready = 1;
}

/* ── 三种负载采集 ─────────────────────────────────────────────
 * 和 Scene 一样给三种：perf event（最准，需要内核允许）、/proc/stat（最通用）、
 * /proc/schedstat（只统计真正在跑的时长）。选了 perf 但打不开会自动退回 stat，
 * 实际用了哪条写进 status 的 lmsrc。
 */
static int g_lim_src;          /* 1 = perf, 2 = stat, 3 = schedstat */

static int lim_map_cpu(int c) {
  for (int i = 0; i < g_npol; i++)
    for (int k = 0; k < g_lim_mapn[i]; k++)
      if (g_lim_map[i][k] == c) return i;
  return -1;
}

/* /proc/stat：jiffies 口径 */
static int lim_sample_stat(unsigned long long *busy, unsigned long long *total) {
  FILE *f = fopen("/proc/stat", "r");
  if (!f) return -1;
  memset(busy, 0, sizeof(unsigned long long) * MAX_POLICY);
  memset(total, 0, sizeof(unsigned long long) * MAX_POLICY);
  char line[256];
  while (fgets(line, sizeof line, f)) {
    if (strncmp(line, "cpu", 3) || line[3] < '0' || line[3] > '9') continue;
    int c = atoi(line + 3);
    int i = lim_map_cpu(c);
    if (i < 0) continue;
    unsigned long long v[8] = {0};
    if (sscanf(line + 3, "%*d %llu %llu %llu %llu %llu %llu %llu %llu",
               &v[0], &v[1], &v[2], &v[3], &v[4], &v[5], &v[6], &v[7]) < 4)
      continue;
    unsigned long long sum = 0;
    for (int k = 0; k < 8; k++) sum += v[k];
    busy[i] += sum - (v[3] + v[4]);
    total[i] += sum;
  }
  fclose(f);
  return 0;
}

/* /proc/schedstat：每 CPU 一行，倒数第三个字段是 rq_cpu_time（ns，真正跑任务的时间） */
static int lim_sample_sched(unsigned long long *busy, unsigned long long *total) {
  FILE *f = fopen("/proc/schedstat", "r");
  if (!f) return -1;
  memset(busy, 0, sizeof(unsigned long long) * MAX_POLICY);
  memset(total, 0, sizeof(unsigned long long) * MAX_POLICY);
  char line[512];
  while (fgets(line, sizeof line, f)) {
    if (strncmp(line, "cpu", 3) || line[3] < '0' || line[3] > '9') continue;
    int c = atoi(line + 3);
    int i = lim_map_cpu(c);
    if (i < 0) continue;
    unsigned long long fld[32];
    int n = 0;
    char *save = NULL;
    for (char *t = strtok_r(line, " \n", &save); t && n < 32;
         t = strtok_r(NULL, " \n", &save)) {
      if (t == line) continue;                 /* 跳过 "cpuN" */
      fld[n++] = strtoull(t, NULL, 10);
    }
    if (n < 3) continue;
    busy[i] += fld[n - 3];                     /* rq_cpu_time */
    total[i] += fld[n - 3] + fld[n - 2];       /* + run_delay */
  }
  fclose(f);
  return 0;
}

/* perf event：每颗核一个 CPU_CYCLES 计数器，读增量就是"这段时间跑了多少周期"。
 * 打不开（perf_event_paranoid 太严 / 厂商禁用）就退回 /proc/stat。 */
#ifndef SYS_perf_event_open
#define SYS_perf_event_open 241            /* arm64 */
#endif
static int g_perf_fd[32];
static int g_perf_tried;
static int g_perf_src_ok;
static int lim_perf_open(void) {
  if (g_perf_tried) return g_perf_src_ok;
  g_perf_tried = 1;
  g_perf_src_ok = 1;
  for (int c = 0; c < 32; c++) {
    g_perf_fd[c] = -1;
    if (lim_map_cpu(c) < 0) continue;
    /* 不引 <linux/perf_event.h>（musl sysroot 里不一定有）：
       PERF_ATTR_SIZE_VER0 = 64，前 64 字节的布局是固定的：
         type(u32) size(u32) config(u64) sample_period(u64) sample_type(u64)
         read_format(u64) flags(u64 位域) …
       flags: bit0 disabled, bit5 exclude_kernel, bit6 exclude_hv。 */
    unsigned char attr[64];
    memset(attr, 0, sizeof attr);
    *(uint32_t *)(attr + 0) = 0;               /* PERF_TYPE_HARDWARE */
    *(uint32_t *)(attr + 4) = sizeof attr;     /* size */
    *(uint64_t *)(attr + 8) = 0;               /* PERF_COUNT_HW_CPU_CYCLES */
    /* read_format = TOTAL_TIME_ENABLED | TOTAL_TIME_RUNNING（bit0|bit1）。
       这样一次 read 能拿到 value/enabled/running 三个累计值，
       用来判断采样覆盖（multiplex）是否可信。 */
    *(uint64_t *)(attr + 32) = 0x3ULL;
    *(uint64_t *)(attr + 40) = (1ULL << 5) | (1ULL << 6);
    int fd = (int)syscall(SYS_perf_event_open, attr, -1, c, -1, 0);
    if (fd < 0) {
      log("辅助调速器：perf event 打不开（cpu%d errno=%d），改用 /proc/stat", c, errno);
      g_perf_src_ok = 0;
      break;
    }
    g_perf_fd[c] = fd;
  }
  if (!g_perf_src_ok) {
    for (int c = 0; c < 32; c++)
      if (g_perf_fd[c] >= 0) { close(g_perf_fd[c]); g_perf_fd[c] = -1; }
  }
  return g_perf_src_ok;
}

/* 读周期数（kHz 口径：周期/毫秒 ≈ kHz），按簇累加 */
/* read_format 开了 ENABLED|RUNNING，单次读回 24 字节：
   u64 value, u64 time_enabled, u64 time_running */
struct perf_read3 { unsigned long long value, enabled, running; };

static int lim_sample_perf(long *khz_out) {
  static unsigned long long prev[32];
  static unsigned long long prev_en[32], prev_run[32];
  static int have_prev[32];
  static long long prev_ns;
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  long long now = (long long)ts.tv_sec * 1000000000LL + ts.tv_nsec;
  long long dns = now - prev_ns;
  if (dns <= 0) return -1;
  for (int i = 0; i < MAX_POLICY; i++) khz_out[i] = 0;
  int any = 0;
  for (int c = 0; c < 32; c++) {
    if (g_perf_fd[c] < 0) continue;
    struct perf_read3 r;
    memset(&r, 0, sizeof r);
    ssize_t n = read(g_perf_fd[c], &r, sizeof r);
    /* 短读/结构不符：这一窗该核作废，不用半截数据 */
    if (n != (ssize_t)sizeof r) { have_prev[c] = 0; continue; }
    if (!have_prev[c]) {                 /* 首样只建基线 */
      prev[c] = r.value; prev_en[c] = r.enabled; prev_run[c] = r.running;
      have_prev[c] = 1;
      continue;
    }
    /* 先判倒退，再做差：倒过来减会下溢成天文数字 */
    if (r.value < prev[c] || r.enabled < prev_en[c] || r.running < prev_run[c]) {
      prev[c] = r.value; prev_en[c] = r.enabled; prev_run[c] = r.running;
      continue;
    }
    unsigned long long dv = r.value - prev[c];
    unsigned long long den = r.enabled - prev_en[c];
    unsigned long long drun = r.running - prev_run[c];
    prev[c] = r.value; prev_en[c] = r.enabled; prev_run[c] = r.running;
    if (den == 0 || drun == 0) continue;   /* 本窗没跑过 */
    int i = lim_map_cpu(c);
    if (i < 0) continue;
    /* 周期 / 毫秒 = kHz；覆盖不足（running/enabled 小）照样按实际运行时间算，
       由上层决定要不要用这一窗。 */
    double khz = (double)dv * 1e6 / (double)dns;
    khz_out[i] += (long)khz;
    any = 1;
  }
  prev_ns = now;
  return any ? 0 : -1;   /* 全是首样/坏窗：本窗不作决策 */
}

/* 关掉总开关时也要把节点交还：原来这里直接 return，
   max/min 和 limt* 历史值一直留着，下一次打开会从旧值继续。 */
static void limiter_release_nodes(void) {
  for (int i = 0; i < g_npol; i++) {
    g_lim_target[i] = 0;
    g_lim_pct[i] = 100;
    g_lim_applied[i] = 0;
    g_own_max[i].owned = 0;
    g_own_max[i].valid = 0;
    g_own_min[i].owned = 0;
    g_own_min[i].valid = 0;
    long want = cap_with_cat(&g_pol[i], g_pol[i].cap);
    if (want <= 0) continue;
    char path[256];
    snprintf(path, sizeof path, "%s/scaling_max_freq", g_pol[i].dir);
    if (read_num(path) != want)
      write_journaled(NODES_JOURNAL, path, want);
    long wmin = user_min_for(&g_pol[i]);
    if (wmin <= 0) wmin = g_pol[i].hw_min;
    if (wmin > 0 && wmin <= want) {
      char mpath[256];
      snprintf(mpath, sizeof mpath, "%s/scaling_min_freq", g_pol[i].dir);
      if (read_num(mpath) != wmin)
        write_journaled(NODES_JOURNAL, mpath, wmin);
    }
  }
  log("辅助调速器：已关闭，节点交还常态帽");
}

void limiter_tick(void) {
  static int lim_off_done;
  if (!cfg.limiter) {
    if (!lim_off_done) { lim_off_done = 1; limiter_release_nodes(); }
    return;
  }
  lim_off_done = 0;
  if (!g_lim_ready) lim_build_map();
  static int was_active;
  if (!limiter_active()) {
    if (was_active) {
      /* 交还时必须主动把上限写回常态封顶。靠后面的巡检"自己发现要抬高"不可靠：
         它只认自己写过的值，调速器写下去的低值会被当成厂商值留着，
         结果整个簇被钉在最低频上跑一整天——又卡又费电。 */
      for (int i = 0; i < g_npol; i++) {
        g_lim_target[i] = 0;
        g_lim_pct[i] = 100;
        g_lim_applied[i] = 0;
        long want = cap_with_cat(&g_pol[i], g_pol[i].cap);
        if (want <= 0) continue;
        char path[256];
        snprintf(path, sizeof path, "%s/scaling_max_freq", g_pol[i].dir);
        if (read_num(path) != want)
          write_journaled(NODES_JOURNAL, path, want);
      }
      log("辅助调速器：已交还，上限恢复常态封顶");
      was_active = 0;
    }
    return;
  }
  was_active = 1;

  /* 选采样源：perf 打不开就退 stat */
  if (cfg.limiter_sample == 3 && lim_perf_open()) g_lim_src = 1;
  else if (cfg.limiter_sample == 2) g_lim_src = 3;
  else g_lim_src = 2;

  static unsigned long long pb[MAX_POLICY], pt[MAX_POLICY];
  unsigned long long nb[MAX_POLICY] = {0}, nt[MAX_POLICY] = {0};
  long perf_khz[MAX_POLICY] = {0};

  if (g_lim_src == 1) {
    if (lim_sample_perf(perf_khz)) return;
  } else {
    if (g_lim_src == 3) { if (lim_sample_sched(nb, nt)) return; }
    else { if (lim_sample_stat(nb, nt)) return; }
  }

  long long tick_ms = (long long)mono_ms();   /* 本拍采样边界，所有簇共用 */
  for (int i = 0; i < g_npol && i < MAX_POLICY; i++) {
    char path[256];
    snprintf(path, sizeof path, "%s/scaling_cur_freq", g_pol[i].dir);
    long cur = read_num(path);
    snprintf(path, sizeof path, "%s/scaling_max_freq", g_pol[i].dir);
    long now_max = read_num(path);
    if (cur <= 0 || now_max <= 0) continue;

    /* 本拍负载（0~100） */
    /* 负载按"占本簇最大能力的比例"算，不是"当前频率的占用率"。
       按当前频率算会自我追逐：压上限 → 占用率升高 → 继续压 → 卡死。
       按本簇上限算就是一个稳定的需求信号：
         stat/schedstat: 忙时比例 × 当前频率 / 本簇上限
         perf:           周期/毫秒 ÷ 本簇上限(kHz) */
    long load = 0;
    if (g_lim_src == 1) {
      long d = perf_khz[i];
      long hk = g_pol[i].hw_max / 1000;
      load = hk > 0 ? d * 100 / hk : 0;
    } else {
      unsigned long long dt = nt[i] - pt[i];
      if (!dt) continue;
      unsigned long long db = nb[i] - pb[i];
      long busy = (long)(db * 100 / dt);
      long hk = g_pol[i].hw_max;
      load = hk > 0 ? busy * cur / hk : busy;
    }
    if (load < 0) load = 0;
    if (load > 100) load = 100;
    g_lim_load[i] = (int)load;

    /* #7 影子探针：只落日志、不参与决策。SF_LIM_PROBE=1 时才输出，
       用来核对采样单位、归一化与"贴帽"判断，跑一天再定判据。 */
    if (g_lim_probe < 0) {
      const char *pv = getenv("SF_LIM_PROBE");
      g_lim_probe = (pv && !strcmp(pv, "1")) ? 1 : 0;
    }
    if (g_lim_probe) {
      /* 影子探针：频率一律输出 sysfs 原值，不做单位换算（避免"到底除没除 1000"的争议）；
         cap_calc 是算出来的目标，不是节点读回；t_ms 是本拍采样边界，所有簇共用。 */
      log("WIN t_ms=%lld policy=%d hw_raw=%ld max_read_raw=%ld cur_raw=%ld "
          "cap_calc_raw=%ld load=%ld src=%d",
          tick_ms, i,
          g_pol[i].hw_max,
          now_max,
          cur,
          cap_with_cat(&g_pol[i], g_pol[i].cap),
          load, g_lim_src);
    }

    /* 百分比收紧：高载收 STEP、低载放 STEP，绝不低于 floor。
     * 这是 Scene 的实际做法（dore 逆向记录：DYN_HIGH 85 / DYN_LOW 45 /
     * STEP 5 / FLOOR 25），比"算一个绝对频率"稳，也不依赖任何具体频点。 */
    /* 方向必须是"负载高 → 放（升上限），负载低 → 收（降上限）"。
       之前写成反的：一降频负载就更高，于是每秒再收 5%，十几秒就收到底，
       所有簇卡在最低频——这是死循环，不是省电。 */
    int pct = g_lim_pct[i] > 0 ? g_lim_pct[i] : 100;
    if (load >= cfg.limiter_hi && pct < 100) {
      if (++g_lim_high_n[i] >= 2) {          /* 连续 2 拍高载才放一步 */
        pct += cfg.limiter_step;
        if (pct > 100) pct = 100;
        g_lim_high_n[i] = 0;
      }
    } else if (load <= cfg.limiter_lo && pct > cfg.limiter_floor) {
      if (++g_lim_low_n[i] >= 3) {          /* 连续 3 拍低载才降一步 */
        pct -= cfg.limiter_step;
        if (pct < cfg.limiter_floor) pct = cfg.limiter_floor;
        g_lim_low_n[i] = 0;
      }
    }
    if (load < cfg.limiter_hi) g_lim_high_n[i] = 0;
    if (load > cfg.limiter_lo) g_lim_low_n[i] = 0;
    g_lim_pct[i] = pct;

    long cap = cap_with_cat(&g_pol[i], g_pol[i].cap);
    if (cap <= 0) continue;

    /* 目标上限 = 用户封顶 × 百分比，向下吸附 */
    long want = snap_freq(&g_pol[i], cap * pct / 100);
    if (want < g_pol[i].hw_min) want = g_pol[i].hw_min;
    if (want > cap) want = cap;

    /* 速率限制：一步一步挪，不整档跳变（升 600MHz/s、降 300MHz/s） */
    long prev = g_lim_applied[i] > 0 ? g_lim_applied[i] : now_max;
    long up = (long)cfg.limiter_ramp_up * 1000;      /* MHz/s → Hz/s，1s 一拍 */
    long dn = (long)cfg.limiter_ramp_down * 1000;
    if (want > prev + up) want = prev + up;
    if (want < prev - dn) want = prev - dn;
    if (want > cap) want = cap;
    if (want < g_pol[i].hw_min) want = g_pol[i].hw_min;
    want = snap_freq(&g_pol[i], want);
    if (want <= 0 || g_snap_miss) {
      /* 没有真实档位就别写：写下去的是百分比算出来的假频点 */
      continue;
    }
    /* 先不要登记"已接管"：写失败/回读不符时，caps_patrol 会误以为这簇归 limiter 管，
       从而整簇跳过巡检。登记放到写后确认的位置。 */

    /* 下限联动：关键档 min=max，其余按档位比例跟目标（prime 50 / mid 60 / little 70）。
     * Scene/FAS 这么做是为了收敛频率区间，避免 min 还挂在厂商值上乱跳。
     * 写入顺序先 min 后 max：反过来的话，上一轮抬起的 min 会把本次 max 挡回去。 */
    char mpath[256];
    snprintf(mpath, sizeof mpath, "%s/scaling_min_freq", g_pol[i].dir);
    long cur_min = read_num(mpath);
    long ratio = (g_pol[i].tier & 3) == 0 ? cfg.limiter_ratio_prime
               : ((g_pol[i].tier & 3) == 3 ? cfg.limiter_ratio_little
                                           : cfg.limiter_ratio_mid);
    long want_min = (long)cfg.limiter_dyn_min ? want * ratio / 100 : 0;
    if (want_min > 0) {
      if (want_min < g_pol[i].hw_min) want_min = g_pol[i].hw_min;
      if (want_min > want) want_min = want;
      want_min = snap_freq(&g_pol[i], want_min);
      if (g_snap_miss) want_min = 0;
      if (want_min > 0 && want_min != cur_min) {
        int rc = write_journaled(NODES_JOURNAL, mpath, want_min);
        lim_observe(&g_own_min[i], cur_min, want_min,
                    rc ? LIM_WRITE_FAILED : LIM_WRITE_OK, read_num(mpath));
      }
    }
    if (want == now_max) {
      /* 值已等于目标：没有写动作。只记"匹配未写"，不让路。 */
      lim_observe(&g_own_max[i], -1, want, LIM_NO_WRITE, now_max);
      g_lim_target[i] = want;
      g_lim_applied[i] = lim_still_owns(&g_own_max[i], now_max) ? want : 0;
      continue;
    }
    if (!write_journaled(NODES_JOURNAL, path, want)) {
      long got = read_num(path);
      lim_observe(&g_own_max[i], now_max, want, LIM_WRITE_OK, got);
      g_pol[i].last_cap = want;
      g_pol[i].last_got = got;
      be_apply_max(&g_pol[i], want);
      g_lim_target[i] = want;
      g_lim_applied[i] = lim_still_owns(&g_own_max[i], got) ? want : 0;
    } else {
      /* 写失败：旧值就算还在也不能登记，否则巡检整簇跳过 */
      lim_observe(&g_own_max[i], now_max, want, LIM_WRITE_FAILED, read_num(path));
      g_lim_applied[i] = 0;
    }
  }
  if (g_lim_src != 1) {
    memcpy(pb, nb, sizeof pb);
    memcpy(pt, nt, sizeof pt);
  }
}

/* 兜底：min 顶到 max 时主动让开。
   这条不依赖封顶写入路径——那条路上有一堆 continue（值没变、平台帽、
   离线等），任何一个都会让 min==max 永远解不开，表现就是"整簇锁死、
   厂商压更低也压不动"。 */
static void min_window_guard(void) {
  return;   /* V2.0 不写下限，这条兜底一并关闭 */
  for (int i = 0; i < g_npol; i++) {
    char mp[256], xp[256];
    snprintf(mp, sizeof mp, "%s/scaling_min_freq", g_pol[i].dir);
    snprintf(xp, sizeof xp, "%s/scaling_max_freq", g_pol[i].dir);
    long mn = read_num(mp), mx = read_num(xp);
    if (mn <= 0 || mx <= 0 || mn < mx) continue;
    long wf = window_floor(&g_pol[i], mx);
    if (wf <= 0) wf = g_pol[i].hw_min;
    if (wf <= 0 || wf >= mx) continue;
    if (write_journaled(NODES_JOURNAL, mp, wf)) continue;
    static long glog;
    long now = mono_sec();
    if (now - glog >= 300) {
      glog = now;
      log("%s 下限 %ld 顶住封顶 %ld，让到 %ld（留下降空间）",
          g_pol[i].name, mn, mx, wf);
    }
  }
}

/* 固定封顶（strategy != smart）：V2.0 语义——只压高帽。
   厂商设得更低时不抬高、不重探、不碰下限，避免动态封顶那套把 max 钉死。 */
static void caps_patrol_v20(int force) {
  ktune_apply(cfg.kernel_tune, 0);
  for (int i = 0; i < g_npol; i++) {
    struct policy *p = &g_pol[i];
    char path[256];
    snprintf(path, sizeof path, "%s/scaling_max_freq", p->dir);
    long cur = read_num(path);
    if (cur != p->max_owned) p->max_owned = 0;
    if (cur <= 0) continue;
    long want = cap_with_cat(p, p->cap);
    /* KTU 的 cpu_external：只要 max 不是我们写的、且和上次看到的不同，
       就记一条"交还厂商"。这条不看 cap 大小，厂商压多少都能看到。 */
    if (p->last_seen_max > 0 && cur != p->last_seen_max && cur != p->max_owned) {
      static long ext_at[MAX_POLICY];
      if (mono_sec() - ext_at[i] >= 60) {
        ext_at[i] = mono_sec();
        log("%s CPU 上限交还厂商：%ld -> %ld", p->name, p->last_seen_max, cur);
      }
    }
    p->last_seen_max = cur;
    /* 参考 KTU：外部（厂商/平台）把上限压得更低时，直接把这个值当成新的
       生效帽（owns_cap 归零、baseline 跟着走），而不是每拍再写回原帽。
       这样厂商热控往下压就能生效，模块只在"当前值高于帽"时动手。 */
    if (!force && cur > 0 && cur < want && cur != p->max_owned) {
      p->cap = cur;
      p->max_owned = 0;
      static long adopt_at[MAX_POLICY];
      if (mono_sec() - adopt_at[i] >= 60) {
        adopt_at[i] = mono_sec();
        log("%s 采用厂商更低封顶 %ld（原帽 %ld），后续按它生效",
            p->name, cur, want);
      }
      continue;
    }
    if (!force && cur <= want) continue;
    if (!freq_sane(p, want)) continue;
    /* KTU 的 CPU_FLOOR：下限已经不低于目标时，写 max 也会被夹回，
       还会把 min 和 max 钉在一起。直接让位，不动节点。 */
    {
      char mpath[256];
      snprintf(mpath, sizeof mpath, "%s/scaling_min_freq", p->dir);
      long mn = read_num(mpath);
      if (mn > 0 && mn >= want) {
        static long flo_at[MAX_POLICY];
        if (mono_sec() - flo_at[i] >= 300) {
          flo_at[i] = mono_sec();
          log("%s 下限 %ld ≥ 目标封顶 %ld，本次不写（CPU_FLOOR）",
              p->name, mn, want);
        }
        continue;
      }
    }
    if (!write_journaled(NODES_JOURNAL, path, want)) {
      long got = read_num(path);
      /* 相等不代表接管；仅实际改变、且回读命中目标，才登记为自己写的帽。 */
      if (cur != want && got == want) { p->max_owned = want; p->last_seen_max = got; }
      else if (got != p->max_owned) p->max_owned = 0;
      if (force)
        log("  %-8s 上限 -> %ld%s", p->name, got,
            got > 0 && got < want ? "（厂商已压更低）" : "");
      else if (mono_sec() - g_restore_log_at[i] >= 60) {
        g_restore_log_at[i] = mono_sec();
        log("RESTORE %s: %ld -> %ld", p->name, cur, got);
      }
    }
    apply_governor(p);
  }
}
static void caps_patrol(int force) {
  if (cfg.strategy != 1) { caps_patrol_v20(force); return; }
  /* uclamp 软上限每拍补一次（60 秒节流）：系统切前台/亮屏会重写这些节点，
     靠事件驱动补不全；caps_patrol 是常态巡检必经之路，挂这里最稳。 */
  if (suppress_on() && !g_sup_chg_pause) {
    static long um_at;
    long nowu = mono_sec();
    if (!um_at || nowu - um_at >= 60) {
      um_at = nowu;
      suppress_uclamp_max_apply();
    }
  }
  /* 辅助调速器接管 max 的时候，普通巡检让路——但只让被接管的那几簇。
     原来整段 return，limiter 只管一簇时其他簇的巡检也停了。 */
  int lim_on = limiter_active();
  for (int i = 0; i < g_npol; i++) {
    char path[224];
    long cur;
    snprintf(path, sizeof path, "%s/scaling_max_freq", g_pol[i].dir);
    cur = read_num(path);
    /* 确认由 limiter 写入、且当前回读仍等于上次确认值，才让路；
       回读不符说明被外部改写，当场作废旧记录，后续重新接管取新的写前值。 */
    if (lim_on) {
      if (lim_still_owns(&g_own_max[i], cur)) continue;
      g_own_max[i].owned = 0;
      g_own_max[i].valid = 0;
    }
    /* 每拍都喂一次高水位：厂商临时压低不会改它，真的放宽会抬上去。 */
    if (cur > 0) vendor_max_observe(&g_pol[i], cur);
    if (cur < 0) {
      /* 核心全离线时 policy 节点会读不到：静默跳过，回来那拍自动重压。 */
      if (!g_pol[i].offline) {
        g_pol[i].offline = 1;
        log("  %-8s 节点暂不可读（核心离线/热插拔），暂停写入", g_pol[i].name);
      }
      continue;
    }
    if (g_pol[i].offline) {
      g_pol[i].offline = 0;
      log("  %-8s 已恢复，重新压回封顶", g_pol[i].name);
    }
    long want = cap_with_cat(&g_pol[i], g_pol[i].cap);
    long now = mono_sec();
    int retest = 0;
    /* 平台把 min 钉在比封顶更高的位置时，内核不允许 max < min：
       这时再写封顶只会被夹回来（表现为"上限锁死在 1.5~2GHz、降不下去"）。
       按 V2.0 的语义让给平台——不跟它抢，等平台下限放开再接管。 */
    if (g_min_pinned[i] > 0 && g_min_pinned[i] > want) {
      static long last_pin_log;
      long nowp = mono_sec();
      if (nowp - last_pin_log >= 600) {
        last_pin_log = nowp;
        log("%s 平台下限 %ld 高于封顶 %ld，本簇交还平台（下限放开后自动接管）",
            g_pol[i].name, g_min_pinned[i], want);
      }
      continue;
    }
    /* 目标本身不可信（算出溢出/被污染）就别写：写下去会把整簇锁死 */
    if (!freq_sane(&g_pol[i], want)) {
      if (now - g_capfloor_log_at >= 600) {
        g_capfloor_log_at = now;
        log("WARN %s 封顶目标 %ld 不在可用频点区间，跳过写入", g_pol[i].name, want);
      }
      continue;
    }
    /* 学到的"平台帽"也必须在真实区间内；越界就是脏数据，直接丢弃 */
    if (g_pol[i].vcap > 0 && !freq_sane(&g_pol[i], g_pol[i].vcap)) {
      log("WARN %s 平台帽 %ld 越界，丢弃重探", g_pol[i].name, g_pol[i].vcap);
      g_pol[i].vcap = 0;
      g_pol[i].vcap_at = 0;
      g_pol[i].vcap_fails = 0;
    }
    /* 已知平台帽还在生效期：往上写只会被夹回来，这一拍直接按帽算。
       到点后必须真的再写一次；否则 cur 还是被压低的值，下面的
       “cur <= want 就跳过”会让重探永远不发生。 */
    if (g_pol[i].vcap > 0 && want > g_pol[i].vcap) {
      if (now < g_pol[i].vcap_at) {
        long eff = g_pol[i].vcap;
        if (g_pol[i].last_cap != eff && now - g_capfloor_log_at >= 300) {
          g_capfloor_log_at = now;
          log("%s 平台帽 %ld：目标 %ld 先按 %ld 生效（%ld 秒后重探）",
              g_pol[i].name, eff, want, eff, g_pol[i].vcap_at - now);
        }
        want = eff;
      } else if (cur == g_pol[i].vcap) {
        /* 到点重探只针对“还停在当初那个平台帽值”的情况；
           如果厂商已经压得更低，保留更低值，不要把它抬回去。 */
        retest = 1;
      }
    }
    /* 常态巡检：厂商把上限顶高了就压回去；平台帽到期的那一拍例外。
       但 min 已经顶到 max（min==max）时不能跳过：这一簇没有任何下降空间，
       厂商想压也压不动，必须先让下限退开。 */
    {
      char mp0[256];
      snprintf(mp0, sizeof mp0, "%s/scaling_min_freq", g_pol[i].dir);
      long f0 = read_num(mp0);
      int squeezed = (f0 > 0 && f0 >= want);
      if (!force && cur <= want && !squeezed && !(retest && cur < want)) continue;
    }
    /* force 升帽时先确认当前值就是模块上一轮写的那个。 */
    if (force && cur <= want) {
      /* 厂商在模块写完后把上限压得更低：保留厂商值，不在 force 里抢回去。 */
      if (g_pol[i].last_got > 0 && cur < g_pol[i].last_got) continue;
      if (!(g_pol[i].last_got > 0 && cur == g_pol[i].last_got &&
            want > g_pol[i].last_cap))
        continue;
    }
    /* 同一目标、同一回读值刚刚已经证明写不动：10 分钟内不再重试。 */
    if (!retest && want == g_pol[i].unreach_cap && cur == g_pol[i].unreach_got &&
        now - g_pol[i].unreach_at < 600)
      continue;
    /* 内核/平台可能把允许下限锁在 cpuinfo_min 之上（本机 1,017,600）。 */
    char mpath[224];
    snprintf(mpath, sizeof mpath, "%s/scaling_min_freq", g_pol[i].dir);
    long floor = read_num(mpath);
    /* 注意是 <=：min 恰好等于封顶时（min==max）也要让路。
       只判 < 会漏掉这种最常见的"锁死"状态——内核让 min=max，
       这一簇就完全没有下降空间，厂商想压也压不动。 */
    if (floor > 0 && want <= floor) {
      /* 下限让路：封顶是硬约束（温控/电量/用户意图），下限只是响应偏好。
         先把下限压到「封顶往下 N 档」再写封顶，顺序不能反，min > max 时
         内核会直接拒掉 max 写入（表现就是封顶写不进、CPU 一直跑在高频）。
         压得动就按新下限走；压不动（平台硬下限）才退回"按它抬封顶"。 */
      long old_floor = floor;
      long wf = window_floor(&g_pol[i], want);
      if (wf > 0 && wf < floor && !write_journaled(NODES_JOURNAL, mpath, wf)) {
        long got_min = read_num(mpath);
        if (got_min > 0 && got_min < floor) {
          floor = got_min;
          if (now - g_capfloor_log_at >= 600) {
            g_capfloor_log_at = now;
            log("%s 封顶 %ld 低于当前下限 %ld：下限让到 %ld（留 %d 档下降空间）",
                g_pol[i].name, want, old_floor, got_min, cfg.min_window);
          }
        }
      }
      if (floor > 0 && want < floor) {
        if (now - g_capfloor_log_at >= 600) {
          g_capfloor_log_at = now;
          log("%s 封顶目标 %ld 低于内核下限 %ld，按 %ld 生效", g_pol[i].name,
              want, floor, floor);
        }
        want = floor;
      }
    }
    if (cur == want) {          /* 写下去也不会变，别做无效写入 */
      g_pol[i].last_cap = want;
      g_pol[i].last_got = cur;
      g_pol[i].unreach_cap = 0;
      g_pol[i].unreach_got = 0;
      g_pol[i].unreach_at = 0;
      continue;
    }
    if (!write_journaled(NODES_JOURNAL, path, want)) {
      long got = read_num(path);
      g_pol[i].last_cap = want;
      g_pol[i].last_got = got;
      be_apply_max(&g_pol[i], want);
      if (got > 0 && got == cur && got != want) {
        /* 写下去没动：内核真实下限比读到的 min 更高，记住这对值 */
        if (force) {
          char gov[32] = {0}, gp[256];
          snprintf(gp, sizeof gp, "%s/scaling_governor", g_pol[i].dir);
          if (!read_file(gp, gov, sizeof gov)) trim(gov);
          log("  %-8s 上限 -> %ld%s%s", g_pol[i].name, got,
              got < want ? "（厂商已压更低）" : "（写入未生效）",
              (got >= want && is_vendor_gov(gov)) ? "，厂商调速器接管" : "");
        }
        else if (now - g_capfloor_log_at >= 600) {
          g_capfloor_log_at = now;
          log("%s 上限被内核夹在 %ld，按 %ld 生效", g_pol[i].name, got, got);
        }
        g_pol[i].unreach_cap = want;
        g_pol[i].unreach_got = got;
        g_pol[i].unreach_at = now;
        /* 要往上、却被压在更低处 = 平台帽。学下来，按 5/15/60/180 秒退避重探，
           不再每拍硬写（那只会刷"写入未生效"）。 */
        if (got > 0 && got < want && freq_sane(&g_pol[i], got)) {
          int f = (got != g_pol[i].vcap) ? 1 : g_pol[i].vcap_fails + 1;
          long w = vcap_backoff_sec(f);
          g_pol[i].vcap = got;
          g_pol[i].vcap_fails = f;
          g_pol[i].vcap_at = now + w;
          if (f == 1)
            log("%s 平台帽 %ld（目标 %ld 写不上去），%ld 秒后重探",
                g_pol[i].name, got, want, w);
          else
            log("%s 平台帽 %ld 仍未放开（第 %d 次），%ld 秒后再试",
                g_pol[i].name, got, f, w);
        }
      } else {
        g_pol[i].unreach_cap = 0;
        g_pol[i].unreach_got = 0;
        g_pol[i].unreach_at = 0;
        if (g_pol[i].vcap > 0 && got >= g_pol[i].vcap) {
          log("%s 平台帽 %ld 已放开（写到 %ld）", g_pol[i].name,
              g_pol[i].vcap, got);
          g_pol[i].vcap = 0;
          g_pol[i].vcap_at = 0;
          g_pol[i].vcap_fails = 0;
        }
        if (force)
          log("  %-8s 上限 -> %ld%s", g_pol[i].name, got,
              got < want ? "（厂商已压更低）" : "");
        else if (now - g_restore_log_at[i] >= 60) {
          g_restore_log_at[i] = now;
          log("RESTORE %s: %ld -> %ld（厂商顶回后已压回，60s 内同类不再刷）",
              g_pol[i].name, cur, got);
        }
      }
    } else {
      /* 内核直接拒写（只读/值越界/IO 失败）：用 unreach 状态退避。
         vcap 只表示“目标写得上去、但被平台夹在更低值”，不能拿当前
         高帽来充当平台帽，否则下一拍仍会每拍重试。 */
      g_pol[i].unreach_cap = want;
      g_pol[i].unreach_got = cur;
      g_pol[i].unreach_at = now;
    }
    apply_governor(&g_pol[i]);
  }
  walt_follow_apply();
  min_window_guard();
}

static void apply_normal(int force) {
  /* 插电暂停要在压制前判定；否则会先压 cpuset/uclamp，再下一拍还原。 */
  if (suppress_on() && cfg.ad.chg) {
    struct adapt a;
    adapt_snapshot(&a);
    if (a.chg_on && !g_sup_chg_pause) {
      g_sup_chg_pause = 1;
      sup_exit();
      log("动态封顶：充电中暂停（插电不封顶）");
    }
  }
  int changed = force || strcmp(g_state, "normal") != 0;
  if (changed) {
    /* 只在"从游戏/满血/熄屏回到常态"或首拍打一行；每拍都打会刷屏 */
    static int apply_logged;
    if (!apply_logged || strcmp(g_state, "normal") != 0) {
      log("→ 常态封顶");
      apply_logged = 1;
    }
    perms_restore(); /* 先收回游戏期交出去的写权限 */
    /* 交权时调速器被还原成出厂值；回常态要把用户选的那个再写回去。 */
    for (int i = 0; i < g_npol; i++) apply_governor(&g_pol[i]);
    /* 开关关掉时也要走一次还原：用户可能刚在页面上把它关掉。 */
    if (cfg.gpu_boost_off) boost_off_apply();
    else boost_off_restore();
    /* 后台分组常驻收口：与动态封顶无关，交权态已在 hand_back_full 还原。 */
    if (cfg.bg_light) bg_light_apply();
    else bg_light_restore();
    /* 动态封顶开启时：walt 拉频源中和 + 升频限速 + 调速器工作点参数 */
    if (suppress_on()) {
      if (!g_sup_chg_pause) {
        suppress_boost_apply();
        suppress_smooth_apply();
        suppress_uclamp_apply();
        suppress_extra_apply();
      } else {
        suppress_boost_restore();
        suppress_smooth_restore();
        suppress_gov_restore();
        suppress_uclamp_restore();
        suppress_extra_restore();
      }
    } else {
      suppress_boost_restore();
      suppress_smooth_restore();
      suppress_gov_restore();
      suppress_uclamp_restore();
      suppress_extra_restore();
    }
    /* 同值 cpuset 配置是常态亲和性，和压制开关解耦；游戏/交权不走这里。 */
    if (g_cpuset_static) cpuset_apply_level(0);
    gpu_min_to_floor();
    apply_gpu_cap(1);
  }
  caps_patrol(changed);
  if (changed) cpu_min_refresh();
  if (!g_screen_off) cpu_min_patrol();
  big_offline_apply();
  if (changed) {
    snprintf(g_state, sizeof g_state, "normal");
    snprintf(g_reason, sizeof g_reason, "-");
  }
}

/* ── 游戏 cpuset 矫正（Kin correctGameTopAppCpus）──
   厂商/场景可能把 top-app cpuset 收窄；游戏态下发现被收窄就写回全核（1s 节流）。 */
static long g_csfix_ms;
static void game_cpuset_fix(void) {
  if (!cfg.game_cpuset_fix) return;
  char online[64] = {0}, cur[64] = {0};
  if (read_file("/sys/devices/system/cpu/online", online, sizeof online)) return;
  trim(online);
  if (!online[0]) return;
  if (read_file("/dev/cpuset/top-app/cpus", cur, sizeof cur)) return;
  trim(cur);
  if (!cur[0]) return;
  if (!strcmp(cur, online)) return;
  long now = mono_ms();
  if (g_csfix_ms && now - g_csfix_ms < 1000) return;
  g_csfix_ms = now;
  cpuset_write_journaled("/dev/cpuset/cpus", online);
  cpuset_write_journaled("/dev/cpuset/top-app/cpus", online);
  cpuset_write_journaled("/dev/cpuset/foreground/cpus", online);
  log("游戏 cpuset 被收窄（%s），矫正回 %s", cur, online);
}

/* 交权态（游戏 / 满血 / 熄屏）下不能抢回节点：游戏分支只在包名变化时 */
static int reclaim_caps_allowed(void) {
  return strcmp(g_state, "game") != 0 && strcmp(g_state, "full") != 0;
}

/* 配置变了就吸收新值。返回 1 表示"这一轮要重算封顶并立刻生效"。 */
static int reload_if_changed(uint64_t seen) {
  uint64_t now = cfg_stamp();
  if (now == seen) return 0;
  char prev_gov[32];
  snprintf(prev_gov, sizeof prev_gov, "%s", cfg.governor);
  log("检测到配置变更，重新计算封顶值");
  int prev_strategy = cfg.strategy;
  int prev_big_off = cfg.big_offline;
  int prev_dnd = cfg.game_dnd;
  load_cfg();
  wifi_ps_apply();
  if (prev_dnd != cfg.game_dnd) {
    int in_game = !strcmp(g_state, "game") && !strcmp(g_reason, "game") && g_game[0];
    if (!cfg.game_dnd || !in_game) dnd_release();
    else dnd_engage();
  }
  if (cfg.strategy != prev_strategy)
    smart_on_strategy_edge(prev_strategy, cfg.strategy);
  if (cfg.big_offline != prev_big_off) {
    if (!cfg.big_offline) big_offline_restore("关闭");
    else if (!strcmp(g_state, "normal")) big_offline_apply();
  }
  screen_state_init(); /* SCREEN_STATE_PATH / 策略变了要重新挑信号 */
  detect_gpu(0);        /* GPU 百分比变了要重新挑吸附频点 */
  /* 从某个调速器改成"不干预"：不能只是停止写入，要把模块改过的名字写回 */
  if (prev_gov[0] && !cfg.governor[0]) {
    if (!access(GOV_JOURNAL, F_OK)) restore_governors();
    else log("WARN 调速器快照缺失，无法恢复原值");
  }
  return 1;
}

/* 交还系统的公共动作：只把自己的上限还原，不改节点权限。 */

static void hand_back_full(const char *why) {
  dnd_release();
  log("→ %s", why);
  /* 先放掉 PPM/msm 第二道锁，否则 sysfs 写回硬件最高也会被厂商硬限压着。 */
  be_handback();
  for (int i = 0; i < g_npol; i++) {
    char path[256];
    snprintf(path, sizeof path, "%s/scaling_max_freq", g_pol[i].dir);
    long cur = read_num(path);
    if (cur < 0) continue;   /* 簇离线：别往不存在的节点写 */
    /* 只撤模块自己写的帽：current 等于模块最近一次目标或设定帽，才写回硬件最高。 */
    long own = g_pol[i].last_cap > 0 ? g_pol[i].last_cap : g_pol[i].cap;
    if (cur > 0 && cur != own && cur != g_pol[i].cap) {
      log("  %-8s 保留厂商上限 %ld（模块帽 %ld）", g_pol[i].name, cur, own);
      continue;
    }
    long target = snap_freq(&g_pol[i], cap_base(&g_pol[i]));
    if (g_snap_miss) {
      log("  %-8s 跳过：读不到频点表，不猜目标", g_pol[i].name);
      continue;
    }
    if (!write_journaled(NODES_JOURNAL, path, target))
      log("  %-8s -> 厂商上限 %ld", g_pol[i].name, target);
  }
  if (g_gpu.ok) {
    if (g_gpu.ged) {
      /* GED 节点读回的是 OPP 序号，不能和 Hz 的 active 直接比 */
      write_gpu(g_gpu.max_hz, 1);
    } else {
      long gcur = read_num(g_gpu.max_node);
      if (g_gpu.max_is_mhz && gcur > 0) gcur *= 1000000;
      /* 同理：厂商已经把 GPU 上限压得更低时，交权不要再把它抬回硬件最高。 */
      if (gcur > 0 && g_gpu.active > 0 && gcur != g_gpu.active) {
        log("  GPU 保留厂商上限 %ldHz", gcur);
      } else {
        write_gpu(g_gpu.max_hz, 1);
      }
    }
    if (g_gpu.pwr_node[0]) write_journaled(NODES_JOURNAL, g_gpu.pwr_node, 0);
  }

  
  /* 调速器也属于"官方调度"：模块改过就还原成接管前的名字，没改过则不动。 */
  restore_governors_core(1);
  /* 超大核离线是常态省电项，进游戏必须放开：交权=官方调度，
     少一颗大核会让游戏直接掉帧，用户看到的就是"进游戏还是被限着"。 */
  big_offline_restore("游戏交权");
  /* GPU Boost 开关是常态省电项，交权态一律放回去。 */
  boost_off_restore();
  if (g_gpu.min_node[0]) boost_restore_path(g_gpu.min_node);
  /* 后台分组常驻收口也属于常态省电项，交权态还干净原值。 */
  bg_light_restore();
  /* 动态封顶带的 walt 拉频源中和与升频限速：交权给厂商干净的原值。 */
  suppress_boost_restore();
  suppress_smooth_restore();
  /* 工作点参数：交权后系统可能切换调速器，这里一并还原。 */
  suppress_gov_restore();
  suppress_uclamp_restore();
  /* uclamp.max / cpuset / 分级 hispeed 也属于动态封顶，交权时一起还。 */
  suppress_extra_restore();
  /* 动态封顶的下限与标志一并清理（天花板由上面的满频写入处理）。 */
  sup_cancel();
  /* CPU 下限是常态省电项：交权（游戏/满血/熄屏解除）时还给系统原值。 */
  cpu_min_restore();
  log("  只撤模块自己的上限，未改动节点权限");
  /* state 由调用方决定：游戏/满血应用是 game，熄屏交还是 full。 */
}

/* 游戏解锁路径的日志文案保持稳定：外部脚本按这一行判断解锁是否生效。 */
static void unlock_game(void) {
  char why[PKG_LEN + 24];
  big_offline_restore("游戏");
  snprintf(g_reason, sizeof g_reason, "game");
  snprintf(why, sizeof why, "游戏解锁并交还系统: %s", g_game);
  hand_back_full(why);
  /* hand_back_full 会先 dnd_release；必须在它之后再进免打扰，
     否则刚写入的 zen_mode 会被当场还原。 */
  dnd_engage();
  snprintf(g_state, sizeof g_state, "game");
}

/* 熄屏专属：把每簇的 scaling_min_freq 压到下限目标（用户最低或硬件最低）。 */
static void cpu_min_to_floor(void) {
  /* V2.0 不碰下限；熄屏只降封顶，下限留给系统 */
  return;
  int n = 0;
  for (int i = 0; i < g_npol; i++) {
    if (g_pol[i].hw_min <= 0) continue;
    long target = min_floor_for(&g_pol[i]);
    if (target <= 0) continue;
    char path[256];
    snprintf(path, sizeof path, "%s/scaling_min_freq", g_pol[i].dir);
    long cur = read_num(path);
    if (cur <= 0 || cur == target) continue;
    if (write_journaled(NODES_JOURNAL, path, target)) continue;
    /* 写下去回读不符：可能是内核把下限锁在更高处，也可能是用户最低 */
    long got = read_num(path);
    if (got > 0 && got != target) {
      log("熄屏：%s 下限目标 %ld，实际 %ld", g_pol[i].name, target, got);
    } else {
      n++;
    }
  }
  if (n) log("熄屏：CPU 下限已压到目标（%d 个簇）", n);
}

/* 唯一的写入口：日志/节流/复核/退避全在这里 */
static void floor_commit(int i, long target, int soft, long now) {
  if (target <= 0) return;
  /* 下限也必须是频点表里的值。百分比算出来的 645936 这种内核会向上吸附到
     748800，回读不等于目标就被当成"平台钉着"，接着退避 60 秒，静置档的下压
     就再也写不进去了。这里先向下吸附，写进去的就是真实频点。 */
  long snapped = snap_freq(&g_pol[i], target);
  if (snapped > 0) target = snapped;
  char path[256];
  snprintf(path, sizeof path, "%s/scaling_min_freq", g_pol[i].dir);
  long cur = read_num(path);
  if (cur <= 0) return;
  if (cur == target || (soft && cur > target)) {
    if (g_min_giveup[i] || g_min_pfails[i]) min_note_ok(i, cur);
    return;
  }
  if (g_min_pend_at[i]) return;                      /* 上一写还没复核 */
  if (g_min_next[i] && now < g_min_next[i]) return;  /* 平台钉着，退避中 */
  if (write_journaled(NODES_JOURNAL, path, target)) return;
  g_min_writes++;
  g_min_last = now;
  g_min_pend_val[i] = target;
  g_min_pend_soft[i] = soft;
  g_min_pend_chg[i] = g_min_chg;
  g_min_pend_at[i] = now + 1;
}

static void cpu_min_patrol(void) {
  /* ── V2.0 语义 ──
     V2.0 从头到尾不写 scaling_min_freq（只 chmod 放权限），下限完全交给
     内核/厂商。后续版本加的下限管理（锁到底、跟随、状态包络、熄屏压下限）
     会和厂商的下限、封顶互相打架：模块把 min 抬到 1152/1785，内核要求
     max >= min，厂商想压封顶就压不动——用户看到的就是"厂商压了没反应"。
     这里按 V2.0 关掉整层，只把模块以前写过的 min 还原一次。 */
  {
    static int done[MAX_POLICY];
    for (int i = 0; i < g_npol; i++) {
      if (done[i]) continue;
      char path[256];
      snprintf(path, sizeof path, "%s/scaling_min_freq", g_pol[i].dir);
      long cur = read_num(path);
      if (cur > 0 && g_pol[i].hw_min > 0 && cur > g_pol[i].hw_min &&
          journal_has(NODES_JOURNAL, path)) {
        if (!write_journaled(NODES_JOURNAL, path, g_pol[i].hw_min))
          done[i] = 1;
      } else {
        done[i] = 1;
      }
    }
  }
  return;
}
static void cpu_min_patrol_legacy(void) {
  int user_any = 0, fsm_any = 0;
  for (int i = 0; i < g_npol; i++)
    if (cfg.min_pct[g_pol[i].tier & 3] > 0) { user_any = 1; break; }
  if (cfg.strategy == 1) {
    for (int g = 0; g < 2; g++)
      if (cfg.fsm_min[g_sm.fsm][g] > 0) { fsm_any = 1; break; }
    /* FSM_BOUNDS 的下限在 fsm_min_hz 里，不走旧的 FSM_MIN_* 配置；
       默认 CPU_MIN_LOCK=0 时也要让状态包络下限有机会写入。 */
    if (!fsm_any && cfg.fsm_bounds)
      for (int i = 0; i < g_npol; i++)
        if (g_pol[i].fsm_min_hz > 0) { fsm_any = 1; break; }
  }
  /* 这条早退原本是给静置档让路的：那一档自己会调 sup_min_clamp 压下限。
     静置档删掉之后还留着，就成了"压制期间没人管 scaling_min_freq"：
     平台把 min 抬到 1152MHz 之后没人降回来，核心被夹在 1152~1363 这窄窗里
     来回跳，看起来就是锁频空转。现在下限统一由这里管。 */
  int follow_any = 0;   /* 跟随下限已删除，恒不生效 */
  static int reverted[MAX_POLICY];
  if (!cfg.cpu_min_lock && !user_any && !fsm_any && !follow_any) {
    /* 关掉下限管理后要真的把下限还回去：模块以前写过的 min 会留在 960MHz
       这类值上，重启后 g_min_target 已经清零，没人再去动它，静置也下不到
       384MHz。账本里有这条 min = 我们写过的，就还给硬件最低。 */
    for (int i = 0; i < g_npol; i++) {
      char path[256];
      snprintf(path, sizeof path, "%s/scaling_min_freq", g_pol[i].dir);
      if (g_min_target[i] > 0) {
        boost_restore_path(path);
        g_min_target[i] = 0;
      }
      if (reverted[i]) continue;
      long cur = read_num(path);
      if (cur <= 0) continue;
      if (g_pol[i].hw_min > 0 && cur > g_pol[i].hw_min &&
          journal_has(NODES_JOURNAL, path)) {
        if (!write_journaled(NODES_JOURNAL, path, g_pol[i].hw_min))
          reverted[i] = 1;
      } else {
        reverted[i] = 1;
      }
    }
    return;
  }
  /* 重新开启下限管理：清一次"已还原"标记，下一次还可以再还原 */
  memset(reverted, 0, sizeof reverted);
  long now = mono_sec();
  /* 插拔电是平台下限的主要开关：状态一变就清零重探，别把插电时的
     夹回次数记到拔电头上（issue #1 里 21:37 那两条就是这么来的）。 */
  {
    struct adapt a;
    adapt_snapshot(&a);
    int chg = a.charging ? 1 : 0;
    if (g_min_chg >= 0 && chg != g_min_chg) {
      cpu_min_reset_backoff(chg ? "插电" : "拔电");
      cap_vendor_reset(chg ? "插电" : "拔电");
    }
    g_min_chg = chg;
  }
  /* 先复核上一轮写完的簇：隔一拍再读，写成功但被平台当场夹回、和写成功
     之后被别的进程覆盖，这两种都会在这里二次定性。 */
  for (int i = 0; i < g_npol; i++) {
    if (!g_min_pend_at[i] || now < g_min_pend_at[i]) continue;
    char path[256];
    snprintf(path, sizeof path, "%s/scaling_min_freq", g_pol[i].dir);
    long got = read_num(path);
    long target = g_min_pend_val[i];
    int soft = g_min_pend_soft[i], chg = g_min_pend_chg[i];
    g_min_pend_at[i] = 0;
    if (got > 0 && (got == target || (soft && got > target)))
      min_note_ok(i, got);
    else
      min_note_clamp(i, target, got, chg);
  }
  if (g_min_last && now - g_min_last < 30) return;
  for (int i = 0; i < g_npol; i++) {
    if (g_pol[i].hw_min <= 0) continue;
    floor_req_clear(i);
    long user_target = user_min_for(&g_pol[i]);
    floor_req_set(i, FLOOR_USER, user_target);
    long cap = cap_with_cat(&g_pol[i], g_pol[i].cap);
    int grp = (g_pol[i].tier & 3) == 0 ? 0 : 1;
    long fsm_target = 0;
    if (cfg.strategy == 1) {
      if (cfg.fsm_bounds && g_pol[i].fsm_min_hz > 0 && user_target <= 0) {
        fsm_target = g_pol[i].fsm_min_hz;   /* ASB/Kin：下限也来自包络 */
      } else {
        int fm = cfg.fsm_min[g_sm.fsm][grp];
        fsm_target = fm > 0 ? g_pol[i].hw_max * fm / 100 : 0;
      }
    }
    if (fsm_target > 0) {
      if (cap > 0 && fsm_target > cap) fsm_target = cap;
      if (fsm_target < g_pol[i].hw_min) fsm_target = g_pol[i].hw_min;
      /* 状态下限同样不许贴着封顶：否则这个状态整簇钉死一点、空载也不降 */
      long wf = window_floor(&g_pol[i], cap);
      if (wf > 0 && fsm_target > wf) fsm_target = wf;
    }
    if (fsm_target <= 0 && user_target <= 0 && !cfg.cpu_min_lock) {
      if (g_min_target[i] > 0) {
        char path[256];
        snprintf(path, sizeof path, "%s/scaling_min_freq", g_pol[i].dir);
        boost_restore_path(path);
        g_min_target[i] = 0;
      }
      continue;
    }
    floor_req_set(i, FLOOR_FSM, fsm_target);
    floor_req_set(i, FLOOR_FOLLOW, 0);   /* 跟随下限已删除 */
    /* 仲裁：优先级 + 窗口守护，唯一写入口 */
    long target = floor_pick(&g_pol[i], i);
    {
      long wf = window_floor(&g_pol[i], cap);
      if (wf > 0 && target > wf) target = wf;
    }
    /* 只有“目标比上一轮高”才允许放宽回读；目标下调或首次写入时
       必须真的写低，否则用户调低最低频后下限会永远停在高位。 */
    long prev_target = g_min_target[i];
    int soft = (user_target > 0 || fsm_target > 0) &&
               prev_target > 0 && target > prev_target;
    if (target != prev_target) {
      g_min_target[i] = target;
      g_min_giveup[i] = 0;
      g_min_pfails[i] = 0;
      g_min_next[i] = 0;
      g_min_pend_at[i] = 0;
    }
    floor_commit(i, target, soft, now);
  }
}

static void cpu_min_restore(void) {
  for (int i = 0; i < g_npol; i++) {
    char path[256];
    snprintf(path, sizeof path, "%s/scaling_min_freq", g_pol[i].dir);
    long orig;
    if (!journal_value(NODES_JOURNAL, path, &orig)) continue;
    long target = orig;
    /* 账本里的"原值"可能已经是厂商瞬时 boost（本机 policy6 是 1,958,400）。 */
    if (g_pol[i].cap > 0 && g_pol[i].hw_min > 0 && orig >= g_pol[i].cap) {
      static int told[MAX_POLICY];
      target = g_pol[i].hw_min;
      if (!told[i]) {
        told[i] = 1;
        log("%s 下限原值 %ld 会顶住封顶 %ld，按硬件最低 %ld 还原",
            g_pol[i].name, orig, g_pol[i].cap, target);
      }
    }
    if (read_num(path) == target) continue;
    write_num(path, target);
  }
}

/* 进入熄屏轻巡检：只有常态封顶才需要交还；游戏/满血应用已经是交权态 */
/* 熄屏时放宽定时器松弛度，让 30/60s 的巡检唤醒与系统 Alarm/基带事件合并 */
static void set_timer_slack(unsigned long ns) {
  (void)prctl(PR_SET_TIMERSLACK, ns, 0, 0, 0);
}

static void enter_screen_off(void) {
  if (g_screen_off) return;
  if (cfg.strategy == 1) lrn_sess_commit();   /* 亮屏会话结束：按信号漂移 alpha */
  int mpct = 0, mbig = 0, mlit = 0;
  /* 熄屏白名单优先：pkg=soff 的应用在前台时，熄屏照样交还系统 */
  int have_mode = !strcmp(g_state, "normal") && g_fg[0] &&
                  mode_lookup(g_fg, &mpct, &mbig, &mlit, NULL);
  int soff_full = have_mode && mpct == MODE_SOFF;
  int global_cap = cfg.screen_policy == SCREEN_CAP && !strcmp(g_state, "normal") &&
                   !soff_full;
  int keep = global_cap || (have_mode && mpct == MODE_KEEP);
  g_screen_off = 1;
  idle_uclamp_apply();                     /* 息屏：背景 uclamp 收到 18% */
  set_timer_slack(3000000000UL);
  g_scr_check = 0;
  g_deep = 0;
  g_idle_ema = 0;
  g_idle_hold = 0;
  g_soff_th = 0;
  /* 动态封顶同步收口：保持封顶的路径把天花板交还生效封顶 */
  if (keep) sup_exit();
  else sup_cancel();
  g_soff_keep = keep;
  snprintf(g_soff_pkg, sizeof g_soff_pkg, "%s",
           keep && !global_cap ? g_fg : "");
  /* smart + 保持封顶（global cap 或分应用 keep）：收到空闲并重立基线。 */
  if (keep) smart_on_enter_screen_off(1);
  if (keep) {
    if (global_cap) {
      /* 交权态/PSI 额度不能带到熄屏；下限只在熄屏压，亮屏还原。 */
      adapt_cancel();
      cpu_min_to_floor();
    }
    /* 亮屏时 keep 不动分档；熄屏时把可能残留的应用档位收回全局，再做轻巡检。 */
    if (g_app_pct || g_app_big || g_app_little || g_app_gpu) {
      if (global_cap) assign_pct(g_pol, g_npol);
      else set_caps(0, "熄屏 keep");
      g_app_pct = 0;
      g_app_big = 0;
      g_app_little = 0;
      g_app_gpu = 0;
      apply_gpu_cap(1);
    }
    g_app[0] = 0;
    /* 充电地板在熄屏时不参与（eff_pct/gpu_target 已按 g_screen_off 跳过） */
    if (global_cap) assign_pct(g_pol, g_npol);
    caps_patrol(0);
    gpu_patrol();
    /* 熄屏保持封顶时也保留常态亲和性；交还系统（uncap）才放手。 */
    if (g_cpuset_static) cpuset_apply_level(0);
    log("进入熄屏轻巡检（%d s，保持封顶%s）", cfg.soff_interval,
        global_cap ? "，不吃充电地板" : "");
    return;
  }
  if (!strcmp(g_state, "normal")) {
    g_app[0] = 0;
    g_app_pct = 0;
    g_app_big = 0;
    g_app_little = 0;
    g_app_gpu = 0;
    hand_back_full("熄屏解除限频，交还系统");
    snprintf(g_state, sizeof g_state, "full");
    snprintf(g_reason, sizeof g_reason, "screen");
  }
  log("进入熄屏轻巡检（%d s，不查前台/不采样）", cfg.soff_interval);
}

static void leave_screen_off(void) {
  if (!g_screen_off) return;
  g_screen_off = 0;
  idle_uclamp_restore();
  set_timer_slack(50000UL);
  g_scr_check = 0;
  g_deep = 0;
  g_idle_ema = 0;
  g_idle_hold = 0;
  g_soff_keep = 0;
  g_soff_th = 0;
  /* 游戏态在熄屏期间没有交权，亮屏时不能再把普通封顶压回去；
     否则同一个游戏不会触发包名变化，整局都停留在被压的封顶。 */
  if (strcmp(g_state, "game") != 0) sup_exit();
  g_soff_pkg[0] = 0;
  log("亮屏，恢复常态巡检");
  /* 熄屏期间平台下限/上限帽可能已经变了（充电满/温控回落），亮屏直接清零重探 */
  cpu_min_reset_backoff("亮屏");
  cap_vendor_reset("亮屏");
  /* 重立占用基线；smart 且预热档打开且非游戏时，本圈 smart_tick 只升不降预热。 */
  smart_on_leave_screen_off();
  /* cap：下限还原、封顶重算（充电地板重新生效）。 */
  if (cfg.screen_policy == SCREEN_CAP && !strcmp(g_state, "normal")) {
    cpu_min_restore();
    apply_normal(1);
  }
  /* 熄屏交还的才需要压回；游戏态/keep 态保持原样，交给主循环重新判定。 */
  if (!strcmp(g_state, "full")) {
    g_app[0] = 0;
    g_app_pct = 0;
    g_app_big = 0;
    g_app_little = 0;
    g_app_gpu = 0;
    apply_normal(1);
  }
}

/* 配置解析：坏值一律回落到默认值，绝不让脏配置生效                   */

static int cfg_get(const char *key, char *out) {
  FILE *f = fopen(CFG_FILE, "r");
  if (!f) return -1;
  char line[512], k[128];
  int found = -1;
  while (fgets(line, sizeof line, f)) {
    const char *s = line;
    while (*s && isspace((unsigned char)*s)) s++;
    if (*s == '#' || !*s) continue;
    if (sscanf(s, "%127[^= \t]=%511[^\n]", k, out) == 2 && !strcmp(k, key)) {
      found = 0;
      break;
    }
  }
  fclose(f);
  return found;
}

/* cfg_get 的 %[^\n] 要求值至少一个字符，空值会被当成键不存在。 */
static int cfg_key_present(const char *key) {
  FILE *f = fopen(CFG_FILE, "r");
  if (!f) return 0;
  char line[512], k[128];
  int found = 0;
  while (fgets(line, sizeof line, f)) {
    const char *s = line;
    while (*s && isspace((unsigned char)*s)) s++;
    if (*s == '#' || !*s) continue;
    if (sscanf(s, "%127[^= \t]", k) == 1 && !strcmp(k, key)) {
      found = 1;
      break;
    }
  }
  fclose(f);
  return found;
}

static int clampi(int v, int lo, int hi, int dflt) {
  return (v < lo || v > hi) ? dflt : v;
}

static void load_cfg(void) {
  static const char *keys[4] = {"CPU_PCT_BIG", "CPU_PCT_MID2", "CPU_PCT_MID",
                                "CPU_PCT_LITTLE"};
  static const int dflt[4] = {45, 51, 51, 51};
  char v[512];
  cfg.interval = 5;
  cfg.grace = 30;
  cfg.gpu_pct = 36;
  cfg.gpu_min_lock = 0;
  cfg.gpu_mod_pct = -1;
  cfg.gmu_min_lvl = cfg.gmu_max_lvl = -1;
  cfg.gpu_boost_off = 0;   /* KTU 对齐：默认允许 GPU Boost */
  cfg.bg_light = 0;        /* KTU 对齐：默认不收后台分组 */
  cfg.big_min = 0;
  cfg.big_offline = 0;
  cfg.cpu_min_lock = 0;
  cfg.limiter = 0;
  cfg.limiter_apps = 0;
  cfg.limiter_games = 0;
  cfg.limiter_sample = 3;
  cfg.limiter_hi = 85;
  cfg.limiter_lo = 45;
  cfg.limiter_step = 5;
  cfg.limiter_floor = 60;
  cfg.limiter_dyn_min = 0;
  cfg.limiter_ratio_prime = 50;
  cfg.limiter_ratio_mid = 60;
  cfg.limiter_ratio_little = 70;
  cfg.limiter_ramp_up = 600;
  cfg.limiter_ramp_down = 300;
  cfg.limiter_margin = 0;   /* 0 = 自动 */
  cfg.limiter_smooth = 8;
  cfg.limiter_prefer = 2;
  cfg.fsm_game_hint = 1;
  cfg.log_verbose = 0;
  cfg.fsm_bounds = 1;
  cfg.fsm_alpha = 0;
  cfg.fsm_cur_heavy = 150;
  cfg.fsm_cur_mod = 120;
  cfg.fsm_learn = 1;
  cfg.fsm_learn_rate = 100;
  cfg.probe_cadence = 1;
  cfg.quiet_night = 1; cfg.quiet_night_s = 300;
  cfg.night_start = 0; cfg.night_end = 7;
  cfg.auto_batt = 1; cfg.th_protect = 0;
  cfg.charge_saver = 0; cfg.cool_perf = 1;
  cfg.sys_tune = 0; cfg.boot_trim = 0; cfg.bg_trim = 0; cfg.bg_trim_interval = 90;
  cfg.drain_high = 14; cfg.tick_s = 2;
  cfg.idle_uclamp = 18;
  cfg.app_profile = 1;
  cfg.camera_hold = 1; cfg.camera_hold_pct = 100; cfg.camera_pkgs[0] = 0;
  cfg.fsm_joint = 1;
  cfg.game_cpuset_fix = 0;
  cfg.game_dnd = 0;
  cfg.wifi_ps = 0;
  cfg.cap_backend = CAP_BE_AUTO;
  /* 熄屏策略：基准 keep（旧行为）。全新安装的 conf 写 uncap */
  cfg.screen_uncap = 0;
  /* 熄屏轻巡检（保持封顶 + 30s 轻巡检）是正收益，固定默认开；页面不再 */
  cfg.screen_policy = SCREEN_CAP;
  cfg.soff_interval = 15;
  cfg.screen_state_path[0] = 0;
  cfg.idle_current_ma = 250;
  cfg.idle_hold_cycle = 2;
  cfg.strategy = 0;
  cfg.suppress = 0;
  cfg.sup_style = 0;
  cfg.kernel_tune = 2;   /* 刷入默认：开 + 省电 */
  for (int i = 0; i < 4; i++) { cfg.kt_up[i] = 500; cfg.kt_dn[i] = 0; }
  cfg.kt_um[0] = 70; cfg.kt_um[1] = 50; cfg.kt_um[2] = 30;
  cfg.app_switch_tier = 0;   /* ASB/Kin 无此逻辑，默认关 */
  memset(cfg.fsm_cpu, 0, sizeof cfg.fsm_cpu);
  memset(cfg.fsm_min, 0, sizeof cfg.fsm_min);
  memset(cfg.fsm_gpu, 0, sizeof cfg.fsm_gpu);
  cfg.fsm_cpu_hi_in = cfg.fsm_cpu_hi_out = 0;
  cfg.fsm_cpu_mod_in = cfg.fsm_cpu_mod_out = 0;
  cfg.fsm_gpu_game_in = cfg.fsm_gpu_game_out = 0;
  cfg.fsm_gpu_hi_in = cfg.fsm_gpu_hi_out = 0;
  cfg.fsm_up_s = cfg.fsm_down_s = cfg.fsm_pair_s = 0;
  cfg.fsm_warmup_s = cfg.fsm_dwell_heavy_s = cfg.fsm_dwell_game_s = 0;
  cfg.fsm_dwell_sustain_s = cfg.fsm_thermal_hold_s = 0;
  cfg.fsm_temp_in = 54; cfg.fsm_temp_out = 48;
  cfg.fsm_psi_mod = 30; cfg.fsm_psi_hi = 50;
  cfg.fsm_skin_hi = 0; cfg.fsm_skin_lo = 0;   /* 对齐 ASB：只用 CPU 温度，皮肤温/ADPF 默认关 */
  cfg.fsm_adpf_hi = 0;
  cfg.fsm_hr_soft = 70; cfg.fsm_hr_hard = 45;
  /* 按簇给不同的升降频节奏。这组等于均衡基准，gov_rate_for() */
  cfg.gov_up_us[0] = 500; cfg.gov_down_us[0] = 0;
  cfg.gov_up_us[1] = 500; cfg.gov_down_us[1] = 0;
  cfg.gov_up_us[2] = 500; cfg.gov_down_us[2] = 0;
  cfg.gov_walt_follow = 0;   /* 默认不碰 walt 的 rtg_boost/cond 节点 */
  cfg.fg_acc = 1;            /* 有 App 写的文件就用，没有就回退原有探测 */
  cfg.idle_interval = 30;
  cfg.wake_delta_ma = 150;
  snprintf(cfg.batt_current_path, sizeof cfg.batt_current_path,
           "/sys/class/power_supply/battery/current_now");
  cfg.batt_current_ma_unit = 0;
  cfg.batt_current_auto = 1;
  cfg.boot_full_s = 60;
  /* 默认不碰调速器：部分厂商内核（荣耀/华为）切到 conservative 会硬重启。 */
  cfg.governor[0] = 0;
  /* 实时偏移的默认值。插电放宽默认开（电从充电器来，没必要压着） */
  cfg.ad.psi = 1;   cfg.ad.psi_gain = 5;   cfg.ad.psi_step = 5;
  cfg.ad.psi_hold = 30;  cfg.ad.psi_back = 15;
  cfg.ad.th = 0;    cfg.ad.th_high = 75;   cfg.ad.th_low = 68;
  cfg.ad.th_step = 5;   cfg.ad.th_max = 25;  cfg.ad.th_back = 20;
  cfg.ad.chg = 0;   cfg.ad.chg_pct = 100;   /* 充电不限制已移除：固定关闭 */
  cfg.ad.up_max = 15;    cfg.ad.down_max = 30;
  cfg.ad.batt = 0;  cfg.ad.batt_low = 20;  cfg.ad.batt_low_cut = 5;
  cfg.ad.batt_crit = 10; cfg.ad.batt_crit_cut = 10;
  for (int i = 0; i < 4; i++) cfg.pct[i] = dflt[i];
  for (int i = 0; i < 4; i++) cfg.min_pct[i] = 0;
  cfg.cap_floor_m = 0;
  cfg.min_window = 3;

  if (cfg_get("INTERVAL", v) == 0) cfg.interval = clampi(atoi(v), 2, 60, 5);
  {
    /* 旧键仍读：只给 keep 策略下那条旧的熄屏解锁分支用，不再影响策略选择。 */
    if (cfg_get("SCREEN_UNCAP", v) == 0)
      cfg.screen_uncap = (!strcmp(v, "1") || !strcasecmp(v, "true")) ? 1 : 0;
    /* 没有 SCREEN_POLICY 的手写/极老配置一律按 cap（轻巡检常开） */
    if (cfg_get("SCREEN_POLICY", v) == 0) {
      if (!strcasecmp(v, "uncap")) cfg.screen_policy = SCREEN_UNCAP;
      else if (!strcasecmp(v, "keep")) cfg.screen_policy = SCREEN_KEEP;
      else if (!strcasecmp(v, "cap") || !strcasecmp(v, "cap_off"))
        cfg.screen_policy = SCREEN_CAP;
    }
  }
  if (cfg_get("SOFF_INTERVAL", v) == 0)
    cfg.soff_interval = clampi(atoi(v), 5, 300, 15);
  if (cfg_get("SCREEN_STATE_PATH", v) == 0 && v[0] == '/') {
    char *e = v + strlen(v);
    while (e > v && isspace((unsigned char)e[-1])) *--e = 0;
    if (strlen(v) < sizeof cfg.screen_state_path)
      snprintf(cfg.screen_state_path, sizeof cfg.screen_state_path, "%s", v);
  }
  if (cfg_get("UCLAMP_TOP", v) == 0) cfg.uclamp_top = clampi(atoi(v), 0, 100, 0);
  if (cfg_get("UCLAMP_FG", v) == 0) cfg.uclamp_fg = clampi(atoi(v), 0, 100, 0);
  if (cfg_get("UCLAMP_DEX", v) == 0) cfg.uclamp_dex = clampi(atoi(v), 0, 100, 0);
  if (cfg_get("IDLE_CURRENT_MA", v) == 0) cfg.idle_current_ma = clampi(atoi(v), 20, 2000, 250);
  if (cfg_get("IDLE_HOLD_CYCLE", v) == 0) cfg.idle_hold_cycle = clampi(atoi(v), 1, 10, 2);
  if (cfg_get("IDLE_INTERVAL", v) == 0) cfg.idle_interval = clampi(atoi(v), 10, 300, 30);
  if (cfg_get("WAKE_DELTA_MA", v) == 0) cfg.wake_delta_ma = clampi(atoi(v), 20, 2000, 150);
  if (cfg_get("BATT_CURRENT_PATH", v) == 0 && v[0] == '/') {
    char *e = v + strlen(v);
    while (e > v && isspace((unsigned char)e[-1])) *--e = 0;
    if (strlen(v) < sizeof cfg.batt_current_path)
      snprintf(cfg.batt_current_path, sizeof cfg.batt_current_path, "%s", v);
  }
  if (cfg_get("BATT_CURRENT_UNIT", v) == 0) {
    if (!strcasecmp(v, "ma")) {
      cfg.batt_current_auto = 0;
      cfg.batt_current_ma_unit = 1;
    } else if (!strcasecmp(v, "ua")) {
      cfg.batt_current_auto = 0;
      cfg.batt_current_ma_unit = 0;
    } else {
      cfg.batt_current_auto = 1;
    }
  }
  if (cfg_get("STRATEGY", v) == 0)
    cfg.strategy = !strcasecmp(v, "smart") ? 1 : 0;
  /* 开机满血窗口上限 600s：再长就不是"开机提速"而是"忘了限频"了 */
  if (cfg_get("BOOT_FULL_S", v) == 0)
    cfg.boot_full_s = clampi(atoi(v), 0, 600, 60);
  if (cfg_get("GAME_GRACE_SEC", v) == 0)
    cfg.grace = clampi(atoi(v), cfg.interval, 300, 30);

  if (cfg_get("KERNEL_TUNE", v) == 0) cfg.kernel_tune = clampi(atoi(v), 0, 3, 0);
  for (int i = 0; i < 4; i++) {
    char k[16];
    snprintf(k, sizeof k, "KT_UP%d", i);
    if (cfg_get(k, v) == 0) cfg.kt_up[i] = clampi(atoi(v), 0, 20000, 500);
    snprintf(k, sizeof k, "KT_DN%d", i);
    if (cfg_get(k, v) == 0) cfg.kt_dn[i] = clampi(atoi(v), 0, 20000, 0);
  }
  for (int i = 0; i < 3; i++) {
    char k[16];
    snprintf(k, sizeof k, "KT_UM%d", i);
    if (cfg_get(k, v) == 0) cfg.kt_um[i] = clampi(atoi(v), 0, 100, cfg.kt_um[i]);
  }
  if (cfg_get("LIMITER", v) == 0)
    cfg.limiter = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("LIMITER_APPS", v) == 0)
    cfg.limiter_apps = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("LIMITER_GAMES", v) == 0)
    cfg.limiter_games = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("LIMITER_SAMPLE", v) == 0)
    cfg.limiter_sample = clampi(atoi(v), 1, 3, 1);
  if (cfg_get("LIMITER_MARGIN", v) == 0)
    cfg.limiter_margin = clampi(atoi(v), 0, 600, 0);
  if (cfg_get("LIMITER_SMOOTH", v) == 0)
    cfg.limiter_smooth = clampi(atoi(v), 1, 16, 8);
  if (cfg_get("LIMITER_PREFER", v) == 0)
    cfg.limiter_prefer = clampi(atoi(v), 1, 3, 2);
  if (cfg_get("SUP_STYLE", v) == 0)
    cfg.sup_style = !strcasecmp(v, "sav") ? 1 : (!strcasecmp(v, "lite") ? 2 : 0);
  if (cfg_get("APP_SWITCH_TIER", v) == 0)
    cfg.app_switch_tier = clampi(atoi(v), 0, 3, 2);
  {
    static const char *const st[FSM_STATES] = {
      "DEEP", "LIGHT", "MOD", "HEAVY", "SUSTAIN", "GAME"
    };
    static const char *const grp[2] = { "BIG", "OTHER" };
    char key[64];
    for (int s = 0; s < FSM_STATES; s++) {
      for (int g = 0; g < 2; g++) {
        snprintf(key, sizeof key, "FSM_CPU_%s_%s", st[s], grp[g]);
        if (cfg_get(key, v) == 0) cfg.fsm_cpu[s][g] = clampi(atoi(v), 0, 100, 0);
        snprintf(key, sizeof key, "FSM_MIN_%s_%s", st[s], grp[g]);
        if (cfg_get(key, v) == 0) cfg.fsm_min[s][g] = clampi(atoi(v), 0, 100, 0);
      }
      snprintf(key, sizeof key, "FSM_GPU_%s", st[s]);
      if (cfg_get(key, v) == 0) cfg.fsm_gpu[s] = clampi(atoi(v), 0, 100, 0);
    }
    if (cfg_get("FSM_CPU_HI_IN", v) == 0) cfg.fsm_cpu_hi_in = clampi(atoi(v), 1, 100, 0);
    if (cfg_get("FSM_CPU_HI_OUT", v) == 0) cfg.fsm_cpu_hi_out = clampi(atoi(v), 1, 100, 0);
    if (cfg_get("FSM_CPU_MOD_IN", v) == 0) cfg.fsm_cpu_mod_in = clampi(atoi(v), 1, 100, 0);
    if (cfg_get("FSM_CPU_MOD_OUT", v) == 0) cfg.fsm_cpu_mod_out = clampi(atoi(v), 1, 100, 0);
    if (cfg_get("FSM_GPU_GAME_IN", v) == 0) cfg.fsm_gpu_game_in = clampi(atoi(v), 1, 100, 0);
    if (cfg_get("FSM_GPU_GAME_OUT", v) == 0) cfg.fsm_gpu_game_out = clampi(atoi(v), 1, 100, 0);
    if (cfg_get("FSM_GPU_HI_IN", v) == 0) cfg.fsm_gpu_hi_in = clampi(atoi(v), 1, 100, 0);
    if (cfg_get("FSM_GPU_HI_OUT", v) == 0) cfg.fsm_gpu_hi_out = clampi(atoi(v), 1, 100, 0);
    if (cfg_get("FSM_UP_S", v) == 0) cfg.fsm_up_s = clampi(atoi(v), 2, 120, 0);
    if (cfg_get("FSM_DOWN_S", v) == 0) cfg.fsm_down_s = clampi(atoi(v), 2, 300, 0);
    if (cfg_get("FSM_PAIR_S", v) == 0) cfg.fsm_pair_s = clampi(atoi(v), 2, 300, 0);
    if (cfg_get("FSM_WARMUP_S", v) == 0) cfg.fsm_warmup_s = clampi(atoi(v), 0, 600, 0);
    if (cfg_get("FSM_DWELL_HEAVY_S", v) == 0) cfg.fsm_dwell_heavy_s = clampi(atoi(v), 0, 600, 0);
    if (cfg_get("FSM_DWELL_GAME_S", v) == 0) cfg.fsm_dwell_game_s = clampi(atoi(v), 0, 600, 0);
    if (cfg_get("FSM_DWELL_SUSTAIN_S", v) == 0) cfg.fsm_dwell_sustain_s = clampi(atoi(v), 0, 600, 0);
    if (cfg_get("FSM_THERMAL_HOLD_S", v) == 0) cfg.fsm_thermal_hold_s = clampi(atoi(v), 0, 1800, 0);
    if (cfg_get("FSM_TEMP_IN", v) == 0) cfg.fsm_temp_in = clampi(atoi(v), 40, 100, 0);
    if (cfg_get("FSM_TEMP_OUT", v) == 0) cfg.fsm_temp_out = clampi(atoi(v), 35, 99, 0);
    if (cfg.fsm_temp_out >= cfg.fsm_temp_in)
      cfg.fsm_temp_out = cfg.fsm_temp_in > 35 ? cfg.fsm_temp_in - 1 : 35;
    if (cfg_get("FSM_PSI_MOD", v) == 0) cfg.fsm_psi_mod = clampi(atoi(v), 0, 100, 0);
    if (cfg_get("FSM_PSI_HI", v) == 0) cfg.fsm_psi_hi = clampi(atoi(v), 0, 100, 0);
    if (cfg_get("FSM_SKIN_HI", v) == 0) cfg.fsm_skin_hi = clampi(atoi(v), 0, 120, 0);
    if (cfg_get("FSM_SKIN_LO", v) == 0) cfg.fsm_skin_lo = clampi(atoi(v), 0, 120, 0);
    if (cfg_get("FSM_ADPF_HI", v) == 0) cfg.fsm_adpf_hi = clampi(atoi(v), 0, 100, 0);
    if (cfg_get("FSM_HR_SOFT", v) == 0) cfg.fsm_hr_soft = clampi(atoi(v), 1, 100, 0);
    if (cfg_get("FSM_HR_HARD", v) == 0) cfg.fsm_hr_hard = clampi(atoi(v), 1, 100, 0);
  }
  {
    /* 分簇限速；某簇没写就回落到统一键。 */
    static const char *const upk[3] = {
      "GOV_UP_BIG", "GOV_UP_MID", "GOV_UP_LITTLE",
    };
    static const char *const dnk[3] = {
      "GOV_DOWN_BIG", "GOV_DOWN_MID", "GOV_DOWN_LITTLE",
    };
    int have_up[3] = {0, 0, 0}, have_dn[3] = {0, 0, 0};
    for (int i = 0; i < 3; i++) {
      if (cfg_get(upk[i], v) == 0) {
        cfg.gov_up_us[i] = clampi(atoi(v), 100, 50000, cfg.gov_up_us[i]);
        have_up[i] = 1;
      }
      if (cfg_get(dnk[i], v) == 0) {
        cfg.gov_down_us[i] = clampi(atoi(v), 0, 50000, cfg.gov_down_us[i]);
        have_dn[i] = 1;
      }
    }
    int old_up = -1, old_dn = -1;
    if (cfg_get("GOV_UP_US", v) == 0)
      old_up = clampi(atoi(v), 100, 50000, 1000);
    if (cfg_get("GOV_DOWN_US", v) == 0)
      old_dn = clampi(atoi(v), 0, 50000, 0);
    for (int i = 0; i < 3; i++) {
      if (!have_up[i] && old_up >= 0) cfg.gov_up_us[i] = old_up;
      if (!have_dn[i] && old_dn >= 0) cfg.gov_down_us[i] = old_dn;
    }
  }
  if (cfg_get("GOV_WALT_FOLLOW", v) == 0)
    cfg.gov_walt_follow = clampi(atoi(v), 0, 1, 0);
  if (cfg_get("FG_ACC", v) == 0)
    cfg.fg_acc = clampi(atoi(v), 0, 1, 1);
  if (cfg_get("GPU_PCT", v) == 0)
    cfg.gpu_pct = clampi(atoi(v), 1, 100, 45);
  /* GPU 下限锁定和 Boost 源中和已合并成一个开关。旧配置里可能只有 */
  int gbo_seen = 0, gml_seen = 0, gbo_val = 1, gml_val = 1;
  if (cfg_get("GPU_MOD_PCT", v) == 0) cfg.gpu_mod_pct = clampi(atoi(v), -1, 100, -1);
  if (cfg_get("GMU_MIN_PWRLVL", v) == 0) cfg.gmu_min_lvl = clampi(atoi(v), -1, 64, -1);
  if (cfg_get("GMU_MAX_PWRLVL", v) == 0) cfg.gmu_max_lvl = clampi(atoi(v), -1, 64, -1);
  if (cfg_get("GPU_BOOST_OFF", v) == 0) {
    gbo_seen = 1;
    gbo_val = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  }
  if (cfg_get("GPU_MIN_LOCK", v) == 0) {
    gml_seen = 1;
    gml_val = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  }
  cfg.gpu_boost_off = gbo_seen ? gbo_val : (gml_seen ? gml_val : 1);
  cfg.gpu_min_lock = cfg.gpu_boost_off;
  if (cfg_get("BG_LIGHT", v) == 0)
    cfg.bg_light = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("CPU_GOVERNOR", v) == 0) {
    trim(v);
    /* 只接受白名单内的名字，避免把任意字符串写进 sysfs */
    cfg.governor[0] = 0;
    if (v[0] && !strpbrk(v, "/ \t;|&$`\\()")) {
      for (char *c = v; *c; c++)
        if (!isalnum((unsigned char)*c) && *c != '_') {
          v[0] = 0;
          break;
        }
      if (v[0]) snprintf(cfg.governor, sizeof cfg.governor, "%s", v);
    }
  } else if (cfg_key_present("CPU_GOVERNOR")) {
    /* "不干预"写成空值：保留空，运行时/退出时按快照还原原调速器。 */
    cfg.governor[0] = 0;
  }
  if (cfg_get("BIG_MIN", v) == 0)
    cfg.big_min = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("BIG_OFFLINE", v) == 0)
    cfg.big_offline = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("CAMERA_HOLD", v) == 0)
    cfg.camera_hold = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("CAMERA_HOLD_PCT", v) == 0) cfg.camera_hold_pct = clampi(atoi(v), 40, 100, 80);
  if (cfg_get("CAMERA_HOLD_PKGS", v) == 0) {
    snprintf(cfg.camera_pkgs, sizeof cfg.camera_pkgs, "%s", v);
  }
  if (cfg_get("FSM_JOINT", v) == 0)
    cfg.fsm_joint = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("GAME_CPUSET_FIX", v) == 0)
    cfg.game_cpuset_fix = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("GAME_DND", v) == 0)
    cfg.game_dnd = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("WIFI_PS", v) == 0) {
    if (!strcasecmp(v, "on")) cfg.wifi_ps = 1;
    else if (!strcasecmp(v, "off")) cfg.wifi_ps = 2;
    else cfg.wifi_ps = 0;
  }
  if (cfg_get("PROBE_CADENCE", v) == 0)
    cfg.probe_cadence = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("QUIET_NIGHT", v) == 0)
    cfg.quiet_night = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("QUIET_NIGHT_S", v) == 0) cfg.quiet_night_s = clampi(atoi(v), 60, 1800, 300);
  if (cfg_get("QUIET_NIGHT_START", v) == 0) cfg.night_start = clampi(atoi(v), 0, 23, 0);
  if (cfg_get("QUIET_NIGHT_END", v) == 0)   cfg.night_end   = clampi(atoi(v), 0, 23, 7);
  if (cfg_get("AUTO_BATT", v) == 0)
    cfg.auto_batt = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("TH_PROTECT", v) == 0) cfg.th_protect = clampi(atoi(v), 0, 110, 0);
  if (cfg_get("CHARGE_SAVER", v) == 0)
    cfg.charge_saver = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("COOL_PERF", v) == 0)
    cfg.cool_perf = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("SYS_TUNE", v) == 0)
    cfg.sys_tune = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("BOOT_TRIM", v) == 0)
    cfg.boot_trim = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("BG_TRIM", v) == 0)
    cfg.bg_trim = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("BG_TRIM_INTERVAL", v) == 0) cfg.bg_trim_interval = clampi(atoi(v), 30, 600, 90);
  if (cfg_get("WARM_TEMP", v) == 0) g_lrn_warm = clampi(atoi(v), 30, 90, 45);
  if (cfg_get("COOL_TEMP", v) == 0) g_lrn_cool = clampi(atoi(v), 30, 100, 55);
  if (cfg_get("HOT_TEMP", v) == 0)  g_lrn_hot  = clampi(atoi(v), 40, 100, 70);
  if (cfg_get("VHOT_TEMP", v) == 0) g_lrn_vhot = clampi(atoi(v), 40, 110, 80);
  if (cfg_get("VETO_TEMP", v) == 0) g_lrn_veto = clampi(atoi(v), 30, 110, 60);
  if (cfg_get("DRAIN_HIGH", v) == 0) cfg.drain_high = clampi(atoi(v), 5, 40, 14);
  if (cfg_get("FSM_TICK_S", v) == 0) cfg.tick_s = clampi(atoi(v), 1, 60, 2);
  if (cfg_get("IDLE_UCLAMP", v) == 0) cfg.idle_uclamp = clampi(atoi(v), 0, 100, 18);
  if (cfg_get("APP_PROFILE", v) == 0)
    cfg.app_profile = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("FSM_LEARN", v) == 0)
    cfg.fsm_learn = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("FSM_LEARN_RATE", v) == 0) cfg.fsm_learn_rate = clampi(atoi(v), 0, 1000, 100);
  if (cfg_get("FSM_BOUNDS", v) == 0)
    cfg.fsm_bounds = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("FSM_ALPHA", v) == 0) cfg.fsm_alpha = clampi(atoi(v), 0, 1000, 0);
  if (cfg_get("FSM_CUR_HEAVY", v) == 0) cfg.fsm_cur_heavy = clampi(atoi(v), 0, 3000, 150);
  if (cfg_get("FSM_CUR_MOD", v) == 0) cfg.fsm_cur_mod = clampi(atoi(v), 0, 3000, 120);
  if (cfg_get("LOG_VERBOSE", v) == 0)
    cfg.log_verbose = (!strcmp(v, "1") || !strcasecmp(v, "true")) ? 1 : 0;
  if (cfg_get("FSM_GAME_HINT", v) == 0)
    cfg.fsm_game_hint = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("CPU_MIN_LOCK", v) == 0)
    cfg.cpu_min_lock = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("CAP_BACKEND", v) == 0) {
    trim(v);
    if (!strcasecmp(v, "sysfs")) cfg.cap_backend = CAP_BE_SYSFS;
    else if (!strcasecmp(v, "ppm")) cfg.cap_backend = CAP_BE_PPM;
    else if (!strcasecmp(v, "msm")) cfg.cap_backend = CAP_BE_MSM;
    else cfg.cap_backend = CAP_BE_AUTO;
  }
  for (int i = 0; i < 4; i++)
    if (cfg_get(keys[i], v) == 0)
      cfg.pct[i] = clampi(atoi(v), 1, 100, dflt[i]);
  {
    static const char *const mkeys[4] = {
      "CPU_MIN_PCT_BIG", "CPU_MIN_PCT_MID2",
      "CPU_MIN_PCT_MID", "CPU_MIN_PCT_LITTLE",
    };
    for (int i = 0; i < 4; i++)
      if (cfg_get(mkeys[i], v) == 0)
        cfg.min_pct[i] = clampi(atoi(v), 0, 100, 0);
  }
  if (cfg_get("CPU_FLOOR_M", v) == 0)
    cfg.cap_floor_m = clampi(atoi(v), 0, 10000000, 0);
  /* 窗口守护：下限至少比封顶低几档，0 = 关（回到旧行为：下限可以顶住封顶） */
  if (cfg_get("MIN_WINDOW_STEPS", v) == 0)
    cfg.min_window = clampi(atoi(v), 0, 8, 3);

  /* ── UI 已移除的功能：核心固定默认，不再读取 conf ── */
  for (int i = 0; i < 4; i++) cfg.min_pct[i] = 0;   /* CPU_MIN_PCT_* */
  cfg.cap_floor_m = 0;               /* 电流地板 */
  cfg.cap_backend = CAP_BE_AUTO;     /* 封顶后端 */
  cfg.fsm_cpu_hi_in = cfg.fsm_cpu_hi_out = 0;
  cfg.fsm_cpu_mod_in = cfg.fsm_cpu_mod_out = 0;
  cfg.fsm_gpu_game_in = cfg.fsm_gpu_game_out = 0;
  cfg.fsm_gpu_hi_in = cfg.fsm_gpu_hi_out = 0;
  cfg.fsm_up_s = cfg.fsm_down_s = cfg.fsm_pair_s = 0;
  cfg.fsm_warmup_s = cfg.fsm_dwell_heavy_s = cfg.fsm_dwell_game_s = 0;
  cfg.fsm_dwell_sustain_s = cfg.fsm_thermal_hold_s = 0;
  cfg.fsm_joint = 1;
  cfg.fsm_cur_heavy = 150;
  cfg.fsm_cur_mod = 120;
  cfg.fsm_skin_hi = cfg.fsm_skin_lo = 0;
  cfg.fsm_adpf_hi = 0;
  cfg.fsm_hr_soft = 70;
  cfg.fsm_hr_hard = 45;
  cfg.fsm_game_hint = 1;   /* 游戏放开固定开 */
  cfg.bg_light = 0;        /* KTU 对齐：后台分组不常驻改写 */
  cfg.suppress = 0;        /* 动态封顶已移除，旧 conf 不再生效 */

  /* 实时偏移。区间故意收窄：这些数直接决定"最坏能比设定值宽/严多少" */
  if (cfg_get("PSI_ADAPT", v) == 0)
    cfg.ad.psi = (!strcmp(v, "0") || !strcasecmp(v, "false")) ? 0 : 1;
  if (cfg_get("PSI_GAIN", v) == 0) cfg.ad.psi_gain = clampi(atoi(v), 0, 30, 5);
  if (cfg_get("PSI_STEP", v) == 0) cfg.ad.psi_step = clampi(atoi(v), 1, 10, 5);
  if (cfg_get("PSI_HOLD", v) == 0) cfg.ad.psi_hold = clampi(atoi(v), 5, 600, 30);
  if (cfg_get("PSI_BACK", v) == 0) cfg.ad.psi_back = clampi(atoi(v), 5, 600, 15);
  /* 主动温控已从产品中移除：固定关闭，交给内核热管理 */
  /* 不再读 conf：规范第二条要求"UI 删掉的入口，核心必须停用"。 */
  cfg.ad.th = 0;
  if (cfg_get("TH_HIGH", v) == 0) cfg.ad.th_high = clampi(atoi(v), 35, 110, 75);
  if (cfg_get("TH_LOW", v) == 0)  cfg.ad.th_low = clampi(atoi(v), 30, 105, 68);
  if (cfg_get("TH_STEP", v) == 0) cfg.ad.th_step = clampi(atoi(v), 1, 10, 5);
  if (cfg_get("TH_MAX", v) == 0)  cfg.ad.th_max = clampi(atoi(v), 0, 60, 25);
  if (cfg_get("TH_BACK", v) == 0) cfg.ad.th_back = clampi(atoi(v), 5, 600, 20);
  /* 充电不限制已从产品中移除：固定关闭 */
  cfg.ad.chg = 0;
  if (cfg_get("CHG_PCT", v) == 0) cfg.ad.chg_pct = clampi(atoi(v), 20, 100, 100);
  if (cfg_get("ADAPT_UP_MAX", v) == 0) cfg.ad.up_max = clampi(atoi(v), 0, 100, 15);
  if (cfg_get("ADAPT_DOWN_MAX", v) == 0) cfg.ad.down_max = clampi(atoi(v), 0, 100, 30);
  if (cfg_get("BATT_STEP", v) == 0)
    cfg.ad.batt = (!strcmp(v, "1") || !strcasecmp(v, "true")) ? 1 : 0;
  if (cfg_get("BATT_LOW", v) == 0) cfg.ad.batt_low = clampi(atoi(v), 5, 95, 20);
  if (cfg_get("BATT_LOW_CUT", v) == 0) cfg.ad.batt_low_cut = clampi(atoi(v), 0, 30, 5);
  if (cfg_get("BATT_CRIT", v) == 0) cfg.ad.batt_crit = clampi(atoi(v), 1, 95, 10);
  if (cfg_get("BATT_CRIT_CUT", v) == 0) cfg.ad.batt_crit_cut = clampi(atoi(v), 0, 30, 10);
  /* 两档必须错开，否则 10% 以下会同时叠两刀、数值不可预期。 */
  if (cfg.ad.batt_crit >= cfg.ad.batt_low) {
    cfg.ad.batt_crit = cfg.ad.batt_low - 5;
    if (cfg.ad.batt_crit < 1) cfg.ad.batt_crit = 1;
  }
  /* 恢复线必须低于触发线，否则温度在阈值附近时会逐档来回抖。 */
  if (cfg.ad.th_low >= cfg.ad.th_high) cfg.ad.th_low = cfg.ad.th_high - 5;
  if (cfg.ad.th_low < 30) cfg.ad.th_low = 30;
  /* 0 = 整条环路关。GAIN/MAX 连一个 STEP 都凑不齐时按"关"处理 */
  if (cfg.ad.psi_gain > 0 && cfg.ad.psi_gain < cfg.ad.psi_step) {
    log("WARN PSI_GAIN=%d 小于 PSI_STEP=%d，PSI 护栏停用（填 0 或至少一档）",
        cfg.ad.psi_gain, cfg.ad.psi_step);
    cfg.ad.psi_gain = 0;
  }
  if (cfg.ad.th_max > 0 && cfg.ad.th_max < cfg.ad.th_step) {
    log("WARN TH_MAX=%d 小于 TH_STEP=%d，温控收紧停用（填 0 或至少一档）",
        cfg.ad.th_max, cfg.ad.th_step);
    cfg.ad.th_max = 0;
  }
}

/* 状态发布                                                           */

static char g_status_cache[8192];
static size_t g_status_len;

/* 往固定缓冲区追加；状态很短，不需要动态分配。 */
static size_t ps_append(char *b, size_t cap, size_t n, const char *fmt, ...) {
  if (n >= cap) return n;
  va_list ap;
  va_start(ap, fmt);
  int w = vsnprintf(b + n, cap - n, fmt, ap);
  va_end(ap);
  if (w < 0) return n;
  size_t add = (size_t)w;
  if (add > cap - n - 1) add = cap - n - 1;
  return n + add;
}

static const char *policy_source(void) {
  if (!strcmp(g_state, "game")) return g_reason[0] ? g_reason : "game";
  if (g_app_pct == MODE_FULL) return "app_full";
  if (g_app_pct > 0 || g_app_big > 0 || g_app_little > 0 || g_app_gpu > 0)
    return "app";
  if (g_cat_idx >= 0) return "category";
  if (cfg.strategy == 1) return "fsm";
  if (suppress_on()) return "suppress";
  return "global";
}
static const char *gpu_policy_source(void) {
  if (g_app_gpu > 0) return "app";
  if (g_cat_gpu_cur > 0) return "category";
  if (cfg.strategy == 1) return "fsm";
  return "global";
}

/* 心跳：每分钟一行。日志断了 = 守护卡住/写不进去；日志在但 screen 不对 = 判定错。
   这两个症状之前分不清，就是因为没有它。 */
static void log_heartbeat(void) {
  static long last;
  static char prev[192];
  long now = mono_sec();
  long p0max = 0;
  if (g_npol > 0) {
    char pth[256];
    snprintf(pth, sizeof pth, "%s/scaling_max_freq", g_pol[0].dir);
    p0max = read_num(pth);
  }
  char cur[192];
  snprintf(cur, sizeof cur, "screen=%s state=%s fg=%s p0max=%ld",
           g_screen_off ? "off" : "on", g_state, g_fg[0] ? g_fg : "-", p0max);
  /* 状态没变就 10 分钟一条；变了立刻打。原来固定 60s 一条会刷屏。 */
  if (last && !strcmp(cur, prev) && now - last < 600) return;
  last = now;
  snprintf(prev, sizeof prev, "%s", cur);
  log("心跳 %s", cur);
}

static void publish_status(void) {
  log_heartbeat();
  char buf[8192];
  size_t n = 0;
  /* 生效中的应用档位。"" 表示没有专属档位，走全局百分比。 */
  char mode[16], gmode[8];
  if (g_app_pct == MODE_FULL) snprintf(mode, sizeof mode, "full");
  else if (g_app_big > 0 || g_app_little > 0)
    snprintf(mode, sizeof mode, "%d/%d", g_app_big, g_app_little);
  else if (g_app_pct > 0) snprintf(mode, sizeof mode, "%d", g_app_pct);
  else mode[0] = 0;
  /* 空 = GPU 跟随全局；和 app_mode 分开报，前端不用去拆 70:40 这种串 */
  if (g_app_gpu > 0) snprintf(gmode, sizeof gmode, "%d", g_app_gpu);
  else gmode[0] = 0;
  /* fg 是"此刻前台是谁"，game_pkg 是"命中名单的那个"。 */
  /* 这台机实际用掉几档（1..4）。api.sh 的按应用建议要拿它算"没设档位的包" */
  int ntier = 0;
  {
    int used[4] = {0, 0, 0, 0};
    for (int i = 0; i < g_npol; i++)
      if (g_pol[i].tier >= 0 && g_pol[i].tier < 4) used[g_pol[i].tier] = 1;
    for (int t = 0; t < 4; t++) ntier += used[t];
  }
  /* 有簇正被平台下限钉着（还没到重探时间）就算“退避中” */
  int cmin_paused = 0;
  {
    long t = mono_sec();
    for (int i = 0; i < g_npol; i++)
      if (g_min_giveup[i] && t < g_min_next[i]) { cmin_paused = 1; break; }
  }
  int cmin_give = 0;
  for (int i = 0; i < g_npol; i++) cmin_give += g_min_giveup[i];
  const char *cat_name = g_cat_idx >= 0 ? g_cat_names[g_cat_idx] : "-";
  int cat_cpu = g_cat_idx >= 0 ? g_cat_cpu[g_cat_idx][0] : 0;
  int cat_gpu = g_cat_idx >= 0 ? g_cat_gpu[g_cat_idx] : 0;
  n = ps_append(buf, sizeof buf, n,
             "state=%s\nscreen=%s\nsoff=%d\nsoff_keep=%d\ngame_pkg=%s\nreason=%s\n"
             "fg=%s\nfgsrc=%s\nfgtype=%d\napp_mode=%s\napp_big=%d\napp_little=%d\napp_gpu=%s\n"
             "pid=%d\nver=%s\nntier=%d\ncapbe=%s\n"
             "strat=%d\nsmart=%d\nfsm=%d\nalpha=%d\nacnf=%d\nabkt=%d\nprime=%d\nsup=%d\ntick=%ld\nfgprobe=%ld\ngminw=%ld\n"
             "cminw=%ld\ncminf=%d\ncminpaused=%d\ncming=%d\ncat=%s\ncatcpu=%d\ncatgpu=%d\n",
          g_state, g_deep ? "deep" : (g_screen_off ? "off" : "on"),
          g_deep ? cfg.idle_interval : cfg.soff_interval, g_soff_keep,
          g_game[0] ? g_game : "-", g_reason,
          g_fg[0] ? g_fg : "-", g_fg_src, fg_type_code(), mode, g_app_big, g_app_little, gmode,
          getpid(), SF_VERSION, ntier,
          g_npol > 0 ? cap_backend_name(g_pol[0].be) : "sysfs",
          cfg.strategy, g_sm.fsm, g_sm.fsm, fsm_alpha_eff(),
          ({ int _c = 0; lrn_alpha_now(NULL, &_c, NULL); _c; }),
          ({ int _b = 0; lrn_alpha_now(NULL, NULL, &_b); _b; }),
          g_prime_state,
          suppress_on() ? sup_pct() : 0,
          g_tick_n, g_fg_probe_n, g_gmin_writes,
          g_min_writes, g_min_fails, cmin_paused, cmin_give,
          cat_name, cat_cpu, cat_gpu);
  {
    char lrn[128];
    int off = 0;
    lrn_load();
    for (int i = 0; i < 12 && off < (int)sizeof lrn - 8; i++)
      off += snprintf(lrn + off, sizeof lrn - off, "%s%d", i ? "," : "", g_lrn.alpha[i]);
    n = ps_append(buf, sizeof buf, n, "lrn=%s\n", lrn);
  }
  n = ps_append(buf, sizeof buf, n, "src=%s\ngsrc=%s\nfsmrs=%s\nfsmw=%d\n",
                policy_source(), gpu_policy_source(),
                g_sm.reason[0] ? g_sm.reason : "-", g_sm.wait);
  n = ps_append(buf, sizeof buf, n,
             "lim=%d\nlmsrc=%s\nlimt0=%ld\nliml0=%d\nlimt1=%ld\nliml1=%d\nlimt2=%ld\nliml2=%d\n"
             "supup=%d\nsupfall=%d\nsupbusy=%d\nsuprel=%d\n"
             "supstuck0=%ld\nsupstuck1=%ld\nsupstuck2=%ld\nsupstuck3=%ld\n",
             cfg.limiter,
             g_lim_src == 1 ? "perf" : (g_lim_src == 3 ? "sched" : "stat"),
             MAX_POLICY > 0 ? g_lim_target[0] : 0L, MAX_POLICY > 0 ? g_lim_load[0] : 0,
             MAX_POLICY > 1 ? g_lim_target[1] : 0L, MAX_POLICY > 1 ? g_lim_load[1] : 0,
             MAX_POLICY > 2 ? g_lim_target[2] : 0L, MAX_POLICY > 2 ? g_lim_load[2] : 0,
             g_sup_up_n, g_sup_fall_n, g_sup_last_busy, g_sup_release_n,
             MAX_POLICY > 0 ? g_sup_stuck[0] : 0,
             MAX_POLICY > 1 ? g_sup_stuck[1] : 0,
             MAX_POLICY > 2 ? g_sup_stuck[2] : 0,
             MAX_POLICY > 3 ? g_sup_stuck[3] : 0);
  /* 实时偏移的三个来源一起发出去：页面上"实际比设定宽/严了多少"必须说得出是谁干的 */
  {
    struct adapt a;
    adapt_snapshot(&a);
    long cur_ma = batt_current_ma_now();
    long volt_uv = read_num("/sys/class/power_supply/battery/voltage_now");
    long pw_mw = (cur_ma > 0 && volt_uv > 0)
                   ? cur_ma * volt_uv / 1000000 : -1;
    int psiv = psi_cpu_pct();
    int hrv = 0, hrs = 0, hrh = 0;
    int hr = vendor_headroom(&hrv, &hrs, &hrh);
    n = ps_append(buf, sizeof buf, n,
               "dlt=%d\nbatt=%d\nbcut=%d\nstall=%d\npsib=%d\navg10=%d\npsiv=%d\ntemp=%d\n"
               "skin=%d\nadpf=%d\nhr=%d\nhrv=%d\nhrs=%d\nhrh=%d\n"
               "cur=%ld\npw=%ld\nchg=%d\npsi=%d\nth=%d\npsifrz=%d\n",
            effective_delta(&a), a.capacity, a.batt_cut,
            (a.have_psi && a.psi_valid) ? a.stall : -1, a.base, a.avg10x100, psiv,
            a.temp_m > 0 ? a.temp_m / 1000 : -1, skin_temp_c(), adpf_headroom(),
            hr, hrv, hrs, hrh, cur_ma, pw_mw,
            a.charging, a.psi_steps,
            cfg.strategy == 1 ? 0 : a.th_steps,
            a.base_frozen);
  }
  /* 熄屏轻巡检周期长、内容经常一模一样；一样就不落盘，省掉一次 */
  if (g_screen_off && access(STATUS_FILE, F_OK) == 0 && g_status_len &&
      n == g_status_len && !memcmp(buf, g_status_cache, n))
    return;
  char tmp[256];
  snprintf(tmp, sizeof tmp, "%s.tmp", STATUS_FILE);
  FILE *out = fopen(tmp, "w");
  if (!out) return;
  int ok = fwrite(buf, 1, n, out) == n;
  ok = (fclose(out) == 0) && ok;
  if (!ok || rename(tmp, STATUS_FILE) != 0) {
    unlink(tmp);
    return;
  }
  memcpy(g_status_cache, buf, n);
  g_status_len = n;
}

/* 清理                                                               */

static void cleanup(void) {
  str_restore_all(WIFI_PS_JOURNAL, "WiFi 省电");
  dnd_release();
  if (!g_have_lock) return;
  log("停止，恢复启动前状态");
  restore_governors();
  /* 顺序：先还原数值，再收权限。反了会写不进需要放开才能写的节点 */
  if (g_gpu.mtk) mtk_restore_row();
  /* 第二道锁先放掉；否则 sysfs 写回原值会被厂商硬限压着。 */
  be_restore_cleanup();
  journal_restore(NODES_JOURNAL);
  cpuset_restore_all();             /* 字符串账本：cpuset 原掩码 */
  suppress_uclamp_max_restore();    /* 字符串账本：uclamp.max 原值 */
  idle_uclamp_restore();            /* 熄屏 background uclamp 原值 */
  bg_light_restore();               /* 字符串账本：后台分组原值 */
  big_offline_restore("退出");       /* 先让核回在线再收权限 */
  perms_restore();
  unlink(STATE_FILE);
  unlink(STATUS_FILE);
  unlink(HEARTBEAT_FILE);
  /* 锁文件只清空、不删除：删了会让下一个实例锁到新的 inode */
  if (g_lock_fd >= 0) {
    if (!ftruncate(g_lock_fd, 0)) lseek(g_lock_fd, 0, SEEK_SET);
  }
  g_have_lock = 0;
}

static void on_signal(int sig) {
  (void)sig;
  
  g_stop = 1;
}

/* main                                                               */

/* pid 是否确实是本守护。 */
static int pid_is_daemon(long pid) {
  if (pid <= 1) return 0;
  if (kill((pid_t)pid, 0)) return 0; /* 不存在 */
  char path[64], name[32];
  snprintf(path, sizeof path, "/proc/%ld/comm", pid);
  if (read_file(path, name, sizeof name)) return 0; /* 读不到就不信 */
  trim(name);
  return !strncmp(name, "socfreqd", 8);
}

/* 守护是否真的在跑。 */
static int daemon_alive(void) {
  char b[32];
  long pid;
  if (read_file(LOCK_FILE, b, sizeof b)) return 0;
  pid = atol(b);
  if (pid <= 1) return 0;
  /* kill(pid,0) 返回 0 表示进程存在；EPERM 表示存在但无权限，同样算活着 */
  if (kill((pid_t)pid, 0)) return 0;
  return 1;
}

/* 锁文件里有没有"上次的 pid"。干净退出会把它清空，不算残留。 */
static int lock_has_pid(void) {
  char b[32];
  if (read_file(LOCK_FILE, b, sizeof b)) return 0;
  return atol(b) > 1;
}

/* 锁被别的 socfreqd 占着（旧 App 副本、旧版本残留）时接管：
 * 只杀"可执行文件不是自己"的那些，避免把刚拉起的自己人干掉。
 * 不做这一步的话，新版本永远起不来，用户看到的就是"改了没效果"。 */
static int takeover_foreign(void) {
  char self[128] = {0};
  (void)readlink("/proc/self/exe", self, sizeof self - 1);
  if (!self[0]) return 0;
  int killed = 0;
  DIR *d = opendir("/proc");
  if (!d) return 0;
  struct dirent *e;
  long me = (long)getpid();
  while ((e = readdir(d))) {
    long pid = atol(e->d_name);
    if (pid <= 1 || pid == me) continue;
    char p[64], buf[128];
    snprintf(p, sizeof p, "/proc/%ld/comm", pid);
    if (read_file(p, buf, sizeof buf)) continue;
    if (strncmp(buf, "socfreqd", 8)) continue;
    snprintf(p, sizeof p, "/proc/%ld/exe", pid);
    char ex[128] = {0};
    ssize_t m = readlink(p, ex, sizeof ex - 1);
    if (m <= 0) continue;
    if (!strcmp(ex, self)) continue;      /* 同一个二进制，交给 flock 处理 */
    /* 只接管已知的历史形态（App 私有 payload、/data/local/tmp 下的临时副本）。
       盲目按 comm 杀会误伤用户自己起的调试实例，也可能打到刚 fork 的 shell。 */
    if (!strstr(ex, "/soc_freqcap/app/modules/") && !strstr(ex, "/tmp/")) continue;
    kill((pid_t)pid, SIGTERM);
    for (int i = 0; i < 20 && !kill((pid_t)pid, 0); i++)
      nanosleep(&(struct timespec){0, 100000000}, NULL);
    if (!kill((pid_t)pid, 0)) kill((pid_t)pid, SIGKILL);
    killed++;
  }
  closedir(d);
  return killed;
}

static int acquire_lock(void) {
  
  int stale = lock_has_pid() && !daemon_alive();
  int fd = open(LOCK_FILE, O_RDWR | O_CREAT, 0644);
  if (fd < 0) return -1;
  if (flock(fd, LOCK_EX | LOCK_NB)) {
    /* 锁被别人占着：可能是旧副本。接管后重试一次。 */
    close(fd);
    int took = takeover_foreign();
    if (took) {
      log("接管：已停止 %d 个其他路径的守护实例", took);
      sleep(1);
      fd = open(LOCK_FILE, O_RDWR | O_CREAT, 0644);
      if (fd < 0) return -1;
      if (flock(fd, LOCK_EX | LOCK_NB)) { close(fd); return -1; }
    } else {
      return -1;
    }
  }
  if (!ftruncate(fd, 0)) {
    char b[32];
    int n = snprintf(b, sizeof b, "%d\n", getpid());
    ssize_t w = write(fd, b, n);
    (void)w;
    if (stale) log("清理残留锁文件（上次非正常退出）");
  }
  g_lock_fd = fd;
  g_have_lock = 1;
  /* fd 故意不关：flock 随进程退出自动释放；cleanup 只清空内容，不删文件。 */
  return 0;
}

/* 定义 SF_TEST 时不编 main，直接包含测试文件跑内部函数。 */
#ifdef SF_TEST
#include "test_real.c"
#else
/* 逐核状态。update=1 时把这一拍的增量推进 5 秒环（WebUI 每秒调 cores） */
static void dump_cores(int update) {
  core_state_lock();
  core_state_load();
  int dirty = 0;
  long st_total[MAX_CORES], st_idle[MAX_CORES];
  memset(st_total, 0, sizeof st_total);
  memset(st_idle, 0, sizeof st_idle);
  int have_stat = core_stat_read(st_total, st_idle) > 0;
  struct topo_entry topo[MAX_CORES];
  int tn = topo_load(topo, MAX_CORES, NULL);
  int cores[MAX_CORES];
  int nc = 0;
  if (tn > 0) {
    for (int i = 0; i < tn; i++) cores[nc++] = topo[i].cpu;
  } else {
    for (int c = 0; c < MAX_CORES; c++)
      if (core_exists(c)) cores[nc++] = c;
  }
  printf("ncores=%d\n", nc);
  for (int i = 0; i < nc; i++) {
    const int c = cores[i];
    int live = core_exists(c);
    const struct topo_entry *te = NULL;
    for (int k = 0; k < tn; k++)
      if (topo[k].cpu == c) { te = &topo[k]; break; }
    char b[96];
    core_path(b, sizeof b, c, "scaling_cur_freq");
    long cur = live ? read_num(b) : -1;
    if (cur <= 0 && live) {
      core_path(b, sizeof b, c, "cpuinfo_cur_freq");
      cur = read_num(b);
    }
    printf("corehz_%d=%ld\n", c, cur > 0 ? cur : 0);

    core_path(b, sizeof b, c, "cpuinfo_max_freq");
    long maxf = live ? read_num(b) : 0;
    if (maxf <= 0 && te) maxf = te->hw_max;
    printf("coremax_%d=%ld\n", c, maxf > 0 ? maxf : 0);

    core_path(b, sizeof b, c, "cpuinfo_min_freq");
    long minf = live ? read_num(b) : 0;
    if (minf <= 0 && te) minf = te->hw_min;
    printf("coremin_%d=%ld\n", c, minf > 0 ? minf : 0);

    core_path(b, sizeof b, c, "scaling_max_freq");
    long tgt = live ? read_num(b) : 0;
    if (tgt <= 0) tgt = maxf;
    printf("coretgt_%d=%ld\n", c, tgt > 0 ? tgt : 0);

    int pol = core_policy_of(c);
    if (pol < 0 && te) pol = te->pol;
    printf("corepol_%d=%d\n", c, pol);
    int online = te ? 0 : 1;
    cpu_online_path(c, b, sizeof b);
    if (!access(b, F_OK)) online = read_num(b) == 1;
    else online = live ? 1 : online;
    printf("coreonline_%d=%d\n", c, online);

    struct core_hist *h = &g_ch[c];
    int load = 0;
    if (update) {
      if (have_stat && h->have_prev)
        load = core_load_pct(st_total[c], st_idle[c], h->prev_total, h->prev_idle);
      core_hist_push(h, cur, load);
      if (have_stat) {
        h->prev_total = st_total[c];
        h->prev_idle = st_idle[c];
        h->have_prev = 1;
      }
      dirty = 1;
    } else if (h->n > 0) {
      load = (int)h->load[h->n - 1];
    }

    long lo = 0, hi = 0;
    core_hist_range(h, &lo, &hi);
    if (lo <= 0 && hi <= 0 && cur > 0) { lo = cur; hi = cur; }
    printf("coreload_%d=%d\n", c, load);
    printf("corefreqs_%d=", c);
    for (int k = 0; k < h->n; k++) printf("%ld%s", h->freq[k], k + 1 < h->n ? "," : "");
    printf("\n");
    printf("coreloads_%d=", c);
    for (int k = 0; k < h->n; k++) printf("%ld%s", h->load[k], k + 1 < h->n ? "," : "");
    printf("\n");
    printf("coreobsmin_%d=%ld\n", c, lo);
    printf("coreobsmax_%d=%ld\n", c, hi);
  }
  printf("coredet=");
  for (int i = 0; i < nc; i++) printf("%d%s", cores[i], i + 1 < nc ? "," : "");
  printf("\n");
  if (dirty) core_state_save();
  core_state_unlock();
}

int main(int argc, char **argv) {
  ovr_load();   /* 适配覆盖：只给后面"探测不到"那条路用，正常机器读不到这文件 */
  const char *cmd = argc > 1 ? argv[1] : "start";

  if (!strcmp(cmd, "version")) {
    printf("socfreqd %s\n", SF_VERSION);
    return 0;
  }
  if (!strcmp(cmd, "status")) {
    /* 状态文件有 8KB（publish_status 的 buf 大小），这里原来只读 256 字节，
       后面的键全被截掉，CLI 看到的 status 从来是不全的。 */
    char b[8192];
    read_file(STATUS_FILE, b, sizeof b);
    printf("%s", b[0] ? b : "state=unknown\n");
    return 0;
  }
  if (!strcmp(cmd, "uninstall")) {
    
    char b[32];
    long pid = 0;
    if (!read_file(LOCK_FILE, b, sizeof b)) pid = atol(b);
    if (pid_is_daemon(pid) && pid != getpid()) {
      kill((pid_t)pid, SIGTERM);
      for (int i = 0; i < 50; i++) {
        struct timespec ts = {0, 100000000};
        nanosleep(&ts, NULL);
        if (kill((pid_t)pid, 0)) break;
      }
      if (!kill((pid_t)pid, 0)) {
        kill((pid_t)pid, SIGKILL);
        nanosleep(&(struct timespec){0, 200000000}, NULL);
      }
    }
    log_open();
    log("卸载清理 pid=%d", getpid());
    g_have_lock = 1; /* 让 cleanup() 执行恢复 */
    cleanup();
    
    DIR *d = opendir(CPUFREQ);
    if (d) {
      struct dirent *e;
      while ((e = readdir(d))) {
        char path[256];
        if (strncmp(e->d_name, "policy", 6)) continue;
        /* 卸载只恢复数值；节点权限由系统/管理器维护。 */
      }
      closedir(d);
    }
    unlink(PAUSE_FILE);
    printf("cleaned\n");
    return 0;
  }
  if (!strcmp(cmd, "stop") || !strcmp(cmd, "restart")) {
    
    char b[32];
    long pid = 0;
    if (!read_file(LOCK_FILE, b, sizeof b)) pid = atol(b);
    if (pid_is_daemon(pid) && pid != getpid()) {
      kill((pid_t)pid, SIGTERM);
      printf("sent SIGTERM to pid %ld\n", pid);
    } else {
      printf("not running\n");
    }
    if (!strcmp(cmd, "stop")) {
      int pfd = open(PAUSE_FILE, O_CREAT | O_WRONLY, 0644);
      if (pfd >= 0) close(pfd);
      /* 等守护退干净（它会自己 cleanup 还原），再兜底跑一次：
         守护被 SIGKILL 过、或退出时写节点失败，节点就会停在我们的值上——
         用户看到的就是"守护没了，cpumax 还锁着"。这里补一遍还原。 */
      for (int i = 0; i < 30 && pid_is_daemon(pid); i++)
        nanosleep(&(struct timespec){0, 100000000}, NULL);
      if (!pid_is_daemon(pid)) {
        g_have_lock = 1;
        cleanup();
      }
      printf("paused and stopped\n");
      return 0;
    }
    /* restart：必须清掉 pause，否则 start 侧的守卫会静默拒绝 */
    unlink(PAUSE_FILE);
    /* restart：等旧实例退出（它退出时要把节点恢复回原值）再接手，最多 5 秒 */
    if (pid > 1) {
      for (int i = 0; i < 50; i++) {
        struct timespec ts = {0, 100000000};
        nanosleep(&ts, NULL);
        if (!pid_is_daemon(pid)) break;
      }
    }
    
    pid_t f = fork();
    if (f < 0) { perror("fork"); return 1; }
    if (f == 0) {
      setsid();
      int fd = open("/dev/null", O_RDWR);
      if (fd >= 0) {
        dup2(fd, 0); dup2(fd, 1); dup2(fd, 2);
        if (fd > 2) close(fd);
      }
      execl(SF_MODDIR "/socfreqd", "socfreqd", "start", (char *)NULL);
      _exit(127);
    }
    printf("restart issued\n");
    return 0;
  }
  if (!strcmp(cmd, "export")) {
    
    load_cfg();
    struct policy p[MAX_POLICY];
    int n = detect_policies(p);
    /* 智能模式的档位活在守护进程里，export 是独立进程：不读 status 的话 */
    {
      FILE *sf = fopen(STATUS_FILE, "r");
      if (sf) {
        char ln[128];
        while (fgets(ln, sizeof ln, sf)) {
          if (!strncmp(ln, "smart=", 6)) {
            g_sm.fsm = clampi(atoi(ln + 6), 0, SMART_STATE_COUNT - 1,
                              g_sm.fsm);
            g_sm.state = g_sm.fsm;
          } else if (!strncmp(ln, "fsm=", 4)) {
            g_sm.fsm = clampi(atoi(ln + 4), 0, SMART_STATE_COUNT - 1,
                              SMART_LIGHT_IDLE);
            g_sm.state = g_sm.fsm;
          } else if (!strncmp(ln, "prime=", 6))
            g_prime_state = clampi(atoi(ln + 6), -1, 3, -1);
        }
        fclose(sf);
      }
    }
    assign_pct(p, n); /* 让 WebUI 显示的是当前百分比算出的封顶值 */
    /* 不加载的话 npkg 恒为 0，WebUI 的"游戏名单"计数就是错的 */
    /* V2.0 语义：模块不管理下限。启动时把以前版本写过的 min 还原到硬件最低，
     否则会残留 1152/1785 这类值，内核要求 max >= min，厂商压封顶就压不动。 */
  for (int i = 0; i < g_npol; i++) {
    char mpath[256];
    snprintf(mpath, sizeof mpath, "%s/scaling_min_freq", g_pol[i].dir);
    long cur = read_num(mpath);
    if (cur > 0 && g_pol[i].hw_min > 0 && cur > g_pol[i].hw_min &&
        journal_has(NODES_JOURNAL, mpath)) {
      if (!write_journaled(NODES_JOURNAL, mpath, g_pol[i].hw_min))
        log("下限还原：%s -> %ld（V2.0 不管理 min）", g_pol[i].name, g_pol[i].hw_min);
    }
  }

  load_game_pkgs();
    load_app_modes();
    printf("ver=%s\n", SF_VERSION);
    printf("nmode=%d\n", g_nmode);
    printf("alive=%d\n", daemon_alive());
    printf("paused=%d\n", !access(PAUSE_FILE, F_OK));
    printf("interval=%d\n", cfg.interval);
    printf("grace=%d\n", cfg.grace);
    printf("pct_big=%d\n", cfg.pct[0]);
    printf("pct_mid2=%d\n", cfg.pct[1]);
    printf("pct_mid=%d\n", cfg.pct[2]);
    printf("pct_little=%d\n", cfg.pct[3]);
    printf("gpu_pct=%d\n", cfg.gpu_pct);
    printf("gpu_min_lock=%d\n", cfg.gpu_min_lock);
    printf("gpu_boost_off=%d\n", cfg.gpu_boost_off);
    printf("big_min=%d\n", cfg.big_min);
    printf("bigoffline=%d\n", cfg.big_offline);
    printf("cpu_min_lock=%d\n", cfg.cpu_min_lock);
    printf("cpu_floor_m=%d\n", cfg.cap_floor_m);
    printf("screen_uncap=%d\n", cfg.screen_uncap);
    printf("screen_policy=%s\n", cfg.screen_policy == SCREEN_UNCAP ? "uncap"
                              : cfg.screen_policy == SCREEN_CAP ? "cap" : "keep");
    printf("soff_interval=%d\n", cfg.soff_interval);
    printf("idle_interval=%d\nidle_current_ma=%d\nidle_hold=%d\nwake_delta=%d\n",
           cfg.idle_interval, cfg.idle_current_ma, cfg.idle_hold_cycle, cfg.wake_delta_ma);
    printf("batt_unit=%s\n", cfg.batt_current_ma_unit ? "ma" : "ua");
    printf("boot_full=%d\n", cfg.boot_full_s);
    /* 实时偏移：页面配置页要能显示、能改，所以和上面这些一样原样发出去 */
    printf("psi_adapt=%d\npsi_gain=%d\npsi_step=%d\n", cfg.ad.psi, cfg.ad.psi_gain, cfg.ad.psi_step);
    printf("th_cap=%d\nth_high=%d\nth_low=%d\nth_step=%d\nth_max=%d\n",
           cfg.ad.th, cfg.ad.th_high, cfg.ad.th_low, cfg.ad.th_step, cfg.ad.th_max);
    printf("chg_uncap=%d\nchg_pct=%d\n", cfg.ad.chg, cfg.ad.chg_pct);
    printf("governor=%s\n", cfg.governor[0] ? cfg.governor : "");
    printf("gov_locked=%d\n", governor_locked());
    printf("npkg=%d\n", g_npkg);
    char soc[128];
    read_soc_name(soc, sizeof soc);
    printf("soc=%s\n", soc);
    cap_backend_report(p, n);

    dump_cores(0);

    struct topo_entry topo[MAX_CORES];
    int tcn = topo_load(topo, MAX_CORES, NULL);
    for (int i = 0; i < n; i++) {
      char path[256];
      long cur;
      snprintf(path, sizeof path, "%s/scaling_max_freq", p[i].dir);
      cur = read_num(path); /* 失败返回 -1，下面单独判 */
      char vbuf[64] = "0";
      if (cur > 0) snprintf(vbuf, sizeof vbuf, "%ld", cur);
      /* cpu_N=硬件最高频，cpucur_N=当前实际封顶。 */
      printf("cpu_%s=%ld\n", p[i].name + 6, p[i].hw_max);
      printf("cpucur_%s=%s\n", p[i].name + 6, vbuf);
      printf("cpucap_%s=%ld\n", p[i].name + 6, p[i].cap);
      printf("cpupct_%s=%ld\n", p[i].name + 6, p[i].pct);
      printf("cpucfg_%s=%d\n", p[i].name + 6, cfg.pct[p[i].tier & 3]);
      /* 档位 → 配置键名。WebUI 拖滑杆时要知道自己改的是 BIG 还是 MID2 */
      static const char *tier_names[4] = {"CPU_PCT_BIG", "CPU_PCT_MID2",
                                          "CPU_PCT_MID", "CPU_PCT_LITTLE"};
      int tier = p[i].tier & 3;
      for (int k = 0; k < tcn; k++)
        if (topo[k].pol == p[i].pol_no) { tier = topo[k].tier; break; }
      printf("cpukey_%s=%s\n", p[i].name + 6, tier_names[tier & 3]);
      /* 频点表原样导出去，让前端做和守护 snap_freq 一样的吸附 */
      {
        char fb[4096], fpath[256];
        fb[0] = 0;
        snprintf(fpath, sizeof fpath, "%s/scaling_available_frequencies", p[i].dir);
        /* read_file 返回 0 才是成功；写反了就会把栈残值当频点表吐给前端。 */
        if (!read_file(fpath, fb, sizeof fb))
          printf("policyfreq_%s=%s\n", p[i].name + 6, fb);
      }
    }

    /* 每个档位具体管着哪几颗核 */
    {
      const char *keys[4] = {"CPU_PCT_BIG", "CPU_PCT_MID2",
                              "CPU_PCT_MID", "CPU_PCT_LITTLE"};
      if (tcn > 0) {
        int used[4] = {0, 0, 0, 0};
        for (int t = 0; t < 4; t++) {
          int ncpu = 0;
          printf("coretier_%s=", keys[t]);
          for (int i = 0; i < tcn; i++) {
            if (topo[i].tier != t) continue;
            printf("%s%d", ncpu ? "," : "", topo[i].cpu);
            ncpu++;
          }
          printf("\n");
          used[t] = ncpu > 0;
        }
        int nt = used[0] + used[1] + used[2] + used[3];
        printf("ntier=%d\n", nt);
      } else {
        /* 没缓存时退回实时探测。 */
        struct policy all[MAX_POLICY];
        int na = detect_policies_raw(all);
        long ladder[MAX_POLICY];
        int m = build_ladder(all, na, ladder);
        for (int t = 0; t < 4; t++) {
          int ncpu = 0;
          printf("coretier_%s=", keys[t]);
          for (int i = 0; i < na; i++) {
            if (tier_key_of(ladder, m, all[i].hw_max) != t) continue;
            for (int c = 0; c < MAX_CORES; c++) {
              if (!core_exists(c)) continue;
              if (core_policy_of(c) != all[i].pol_no) continue;
              printf("%s%d", ncpu ? "," : "", c);
              ncpu++;
            }
          }
          printf("\n");
        }
        int used[4] = {0, 0, 0, 0};
        for (int i = 0; i < na; i++) used[tier_key_of(ladder, m, all[i].hw_max)] = 1;
        int nt = used[0] + used[1] + used[2] + used[3];
        printf("ntier=%d\n", nt);
      }
    }
    /* GPU 同样要硬件最高与当前封顶，否则 45% 对用户没意义 */
    detect_gpu(1);
    
    long gcap = g_gpu.normal;
    int gpu_dlt = 0;
    {
      FILE *sf = fopen(STATUS_FILE, "r");
      if (sf) {
        char ln[128];
        int state_seen = 0, normal = 0, agpu = 0, bcut = 0, chg = 0, th = 0;
        while (fgets(ln, sizeof ln, sf)) {
          if (!strncmp(ln, "state=", 6)) {
            state_seen = 1;
            normal = !strncmp(ln + 6, "normal", 6);
          } else if (!strncmp(ln, "app_gpu=", 8)) {
            agpu = atoi(ln + 8);
          } else if (!strncmp(ln, "bcut=", 5)) {
            bcut = atoi(ln + 5);
          } else if (!strncmp(ln, "chg=", 4)) {
            chg = atoi(ln + 4);
          } else if (!strncmp(ln, "th=", 3)) {
            th = atoi(ln + 3);
          }
        }
        fclose(sf);
        /* 草稿预览要按同一个偏移算，否则滑杆显示 50%→600、保存后却变成 */
        int gdlt = -(th * cfg.ad.th_step) - bcut;
        if (agpu > 0) gdlt += bcut;
        gpu_dlt = gdlt;
        if (state_seen && !normal) gcap = g_gpu.max_hz;
        else if (state_seen) {
          /* 应用 GPU 档不吃电量阶梯/充电地板，和 CPU 专属档同一个口径。 */
          int baseg = agpu > 0 ? agpu : cfg.gpu_pct;
          if (agpu <= 0 && chg == 1 && cfg.ad.chg && cfg.ad.chg_pct > baseg &&
              gdlt >= 0)
            baseg = cfg.ad.chg_pct;
          gcap = gpu_target_for(baseg, gdlt);
        }
      }
    }
    printf("gpu_max=%ld\n", g_gpu.max_hz);
    printf("gpu_cap=%ld\n", gcap);
    printf("gpu_dlt=%d\n", gpu_dlt);
    if (g_gpu.ok && g_gpu.ntbl > 0) {
      printf("gpufreq=");
      for (int i = 0; i < g_gpu.ntbl; i++)
        printf("%ld%s", g_gpu.tbl[i], i + 1 < g_gpu.ntbl ? " " : "");
      printf("\n");
    }
    printf("gpu_ok=%d\n", g_gpu.ok);
    /* max_hz / normal 恒为 Hz：detect_gpu 里 MHz 频点表已经 ×1e6 归一。 */
    printf("gpu_unit=Hz\n");
    printf("gpu_kind=%s\n", g_gpu.mtk ? "MTK"
                              : strstr(g_gpu.max_node, "kgsl") ? "KGSL"
                              : strstr(g_gpu.max_node, "mali") ? "Mali" : "");
    return 0;
  }
  if (!strcmp(cmd, "cores")) {
    /* WebUI 每秒调一次：只读逐核频率/分布，不重新解析配置和温控。 */
    dump_cores(1);
    return 0;
  }
  if (!strcmp(cmd, "icon")) {
    /* 从 APK 取图标，输出 data URI。取不到就什么都不输出， */
    if (argc > 2) { icon_from_apk(argv[2], argc > 3 ? argv[3] : NULL); return 0; }
    return 0;
  }
  if (!strcmp(cmd, "iconpath")) {
    /* manifest 的 android:icon 声明的那张位图在 zip 里的路径。 */
    char path[200];
    path[0] = 0;
    if (argc > 2) appinfo_iconpath(argv[2], path, sizeof path);
    printf("%s\n", path);
    return 0;
  }
  if (!strcmp(cmd, "label")) {
    char name[128];
    name[0] = 0;
    if (argc > 2) appinfo_label(argv[2], name, sizeof name);
    printf("%s\n", name);
    return 0;
  }
  if (!strcmp(cmd, "labels")) {
    /* 批量：stdin 每行 "包名<TAB>APK 路径"，stdout 每行 "包名<TAB>应用名"。 */
    return appinfo_labels_stdin();
  }
  if (!strcmp(cmd, "score")) {
    /* 纯函数式子命令：读 stdin、写 stdout、不碰任何节点、不需要 root。 */
    return icon_score_stdin();
  }
  if (!strcmp(cmd, "probe")) {
    /* 只读探测：把将要施加的封顶打印出来，不写任何节点 */
    load_cfg();
    struct policy p[MAX_POLICY];
    int n = detect_policies(p);
    printf("=== cpufreq policy ===\n");
    for (int i = 0; i < n; i++) {
      char path[224];
      snprintf(path, sizeof path, "%s/scaling_max_freq", p[i].dir);
      printf("  %-8s hw=%-9ld vendor=%-9ld cur=%-9ld\n", p[i].name, p[i].hw_max,
             p[i].vendor_max, read_num(path));
    }
    assign_pct(p, n);
    printf("=== 计算封顶 ===\n");
    for (int i = 0; i < n; i++)
      printf("  %-8s cap=%-9ld (%ld%%)\n", p[i].name, p[i].cap, p[i].pct);
    printf("cpu_floor_m=%d\n", cfg.cap_floor_m);
    printf("=== cap backend ===\n");
    cap_backend_report(p, n);
    printf("=== GPU ===\n");
    detect_gpu(1);
    printf("  node=%s 最高=%ldHz 封顶=%ldHz\n", g_gpu.max_node[0] ? g_gpu.max_node : "无",
           g_gpu.max_hz, g_gpu.normal);
    return 0;
  }
  if (!strcmp(cmd, "probe_min")) {
    /* 下限探测：写一次 cpuinfo_min、立刻读回、再写回原值。 */
    load_cfg();
    struct policy p[MAX_POLICY];
    int n = detect_policies(p);
    printf("=== CPU 下限（写一次立刻还原）===\n");
    for (int i = 0; i < n; i++) {
      char path[256];
      snprintf(path, sizeof path, "%s/scaling_min_freq", p[i].dir);
      long cur = read_num(path);
      long want = p[i].hw_min;
      if (want <= 0 || cur <= 0) {
        printf("  %-8s 读不到当前值/硬件最低，跳过\n", p[i].name);
        continue;
      }
      if (cur <= want) {
        printf("  %-8s 已在硬件最低 %ld\n", p[i].name, cur);
        continue;
      }
      if (write_num(path, want)) {
        printf("  %-8s %ld -> %ld 写入失败（内核拒收）\n", p[i].name, cur, want);
        continue;
      }
      long got = read_num(path);
      write_num(path, cur);
      long back = read_num(path);
      printf("  %-8s %ld -> %ld %s（已还原 %ld）\n", p[i].name, cur, got,
             got == want ? "可写" : "被夹到别的值", back);
    }
    return 0;
  }
  if (!access(PAUSE_FILE, F_OK)) {
    printf("paused\n");
    return 0;
  }

  /* 数据目录不在解包范围内（模块升级会重建模块目录） */
  mkdir_p(SF_DATADIR);
  mkdir_p(RUN_DIR);
  tmp_runtime_init();
  /* musl 没有 /etc/localtime，不设 TZ 时 localtime_r 按 UTC 走：
     日志时间会比本地时间差整整一个时区（CST 差 8 小时），看起来像"日志停在几小时前"。
     先读系统的 persist.sys.timezone，读不到才退回上海。 */
  /* 进程从 App（不是 service.sh）拉起时没有 TZ，bionic 会退回 UTC，
     日志时间比本地差一整个时区。这里补一次，bionic 自带 zoneinfo，能解析名字。 */
  if (!getenv("TZ")) {
    char tzb[64] = {0};
    if (!read_file("/data/property/persist.sys.timezone", tzb, sizeof tzb) && tzb[0]) {
      setenv("TZ", tzb, 1);
      tzset();
    }
  }
  log_open();
  log("===== socfreqd %s 启动 pid=%d =====", SF_VERSION, getpid());

  if (acquire_lock()) {
    log("已有实例在运行，本次退出");
    return 0;
  }
  g_stop = 0;
  signal(SIGINT, on_signal);
  signal(SIGTERM, on_signal);
  signal(SIGHUP, SIG_IGN);

  load_cfg();
  /* 先按账本把上次留下的离线大核拉回来，再探测 policy；否则 topology
     只剩小核，小核会被顶成 BIG。 */
  big_offline_restore_boot();
  g_npol = detect_policies(g_pol);
  g_nraw = detect_policies_raw(g_polraw);
  if (!g_nraw) {
    memcpy(g_polraw, g_pol, sizeof g_pol);
    g_nraw = g_npol;
  }
  for (int i = 0; i < g_npol; i++) { g_pol[i].last_cap = 0; g_pol[i].last_got = 0; }
  if (!g_npol) {
    log("WARN 未探测到 cpufreq policy，本模块不工作");
    return 1;
  }
  topology_save();
  cap_backend_init();
  wifi_ps_apply();
  assign_pct(g_pol, g_npol);
  detect_gpu(0);
  suppress_gov_load();   /* adapt/<soc>.conf 的 gov_ 行：有数据才调节工作点 */
  cpuset_build_dynamic(); /* 按 policy 档位生成所有芯片通用的常态亲和性 */

  
  journal_restore(NODES_JOURNAL);
  cpuset_restore_all();             /* 上次被 kill -9 时留下的 cpuset 原掩码 */
  suppress_uclamp_max_restore();    /* 上次被 kill -9 时留下的 uclamp.max 原值 */
  idle_uclamp_restore();            /* 上次熄屏时留下的 background uclamp 原值 */
  bg_light_restore();               /* 上次被 kill -9 时留下的后台分组原值 */
  perms_restore();
  /* 有账本 → 先还原（失败就留着，下次再试）；没账本 → 才新建快照。
     原来的判断是反的：账本存在时反而调用会先 unlink 的快照函数，
     等于把厂商原值直接抹掉，重启后会把模块写过的值当成原值。 */
  if (access(GOV_JOURNAL, F_OK) == 0) {
    if (restore_governors_core(0) < 0)
      log("WARN 调速器快照未还原，保留到下次启动重试");
  } else {
    snapshot_governors();
  }

  load_game_pkgs();
  load_app_modes();
  /* 传感器路径的钩子在这里读一次环境变量，之后每轮直接按路径取 */
  adapt_init();
  screen_state_init();
  log("调度策略=%s", cfg.strategy ? "智能（状态机）" : "限频（固定百分比）");
  int active_iv = cfg.strategy == 1 ? kSmartTickSec : cfg.interval;
  log("巡检 日常%d s%s / 游戏%d s / 熄屏%d s，退出宽限 %d s，熄屏策略=%s",
      active_iv, cfg.strategy == 1 ? "（智能）" : "", cfg.interval * 2,
      cfg.soff_interval, cfg.grace,
      cfg.screen_policy == SCREEN_UNCAP ? "交还系统"
      : cfg.screen_policy == SCREEN_CAP ? "保持封顶（轻巡检）" : "保持封顶");
  apply_normal(1);
  heartbeat();

  long missing_since = 0; /* 前台丢失的起始秒，0 = 未丢失 */
  /* 前台在高 oom_score_adj 的游戏进程与管理器之间来回跳时，单拍命中不能
     当成"游戏回来了"，否则宽限计时被反复清零，状态永远退不出去。 */
  static int game_seen_n;
  long ad_last = 0;       /* 上一次算实时偏移的时刻，用来量真实的巡检间隔 */
  uint64_t seen = cfg_stamp();
  for (; !g_stop;) {
    /* 每轮开头复位：这一轮只要偏移动过，后面几处 apply_normal 就得 force 写 */
    int adapt_changed = 0;
    /* pause 自查：手工 touch pause 与 WebUI 的"暂停"都在一个巡检周期内生效。 */
    if (!access(PAUSE_FILE, F_OK)) {
      log("检测到 pause，恢复并退出");
      break;
    }
    /* 管理器里停用/卸载只会写标记文件，不会通知已经在跑的守护。 */
    if (!access(SF_MODDIR "/disable", F_OK) ||
        !access(SF_MODDIR "/remove", F_OK)) {
      log("检测到模块停用/卸载标记，恢复并退出");
      break;
    }
    heartbeat();
    int cfg_changed = reload_if_changed(seen);
    seen = cfg_stamp();
    /* 熄屏轻巡检：SCREEN_OFF 下只读一个亮屏信号，不 popen dumpsys */
    if (cfg.screen_policy != SCREEN_KEEP) {
      if (g_screen_off) {
        int woke = screen_wake_seen();
        /* keep 态也要允许进入深度空闲：否则 SCREEN_POLICY=cap（默认）会
           永远按 soff_interval=30s 轮询，idle_interval=60s 根本用不上。 */
        if (!woke) {
          long raw = 0;
          int valid = read_signed(cfg.batt_current_path, &raw);
          long ma = valid ? batt_current_ma(raw, cfg.batt_current_ma_unit) : 0;
          int r = idle_step(&g_idle_ema, &g_idle_hold, ma, valid,
                            cfg.idle_current_ma, cfg.idle_hold_cycle,
                            cfg.wake_delta_ma);
          if (r == 2) {
            /* 电流突增只当"可能亮屏"的提示，必须再用 dumpsys 确认 */
            if (screen_awake()) woke = 1;
            else g_deep = 0;
          } else if (r == 1 && !g_deep) {
            g_deep = 1;
            set_timer_slack(5000000000UL);
            log("进入深度空闲（%d s 轻巡检，电流 %ldmA）", cfg.idle_interval, ma);
          } else if (g_deep && (!valid || ma >= cfg.idle_current_ma)) {
            g_deep = 0;
            set_timer_slack(3000000000UL);
            log("电流回升，回到熄屏巡检");
          }
        }
        if (!woke) {
          if (g_soff_keep) {
            /* keep 应用：不交还，只把被厂商顶高的上限压回去。 */
            caps_patrol(0);
            gpu_patrol();
            /* cap 策略：温控每 4 拍（≈60s）才采一次，只在温度越过阈值时重算封顶 */
            if (cfg.strategy != 1 && cfg.screen_policy == SCREEN_CAP && ++g_soff_th >= 4) {
              g_soff_th = 0;
              if (adapt_screen_off_tick(&cfg.ad, cfg.soff_interval * 4)) {
                /* 温控只改了 adapt 快照；cap 还是进熄屏时算的旧值。 */
                assign_pct(g_pol, g_npol);
                apply_normal(1);
              }
            }
          }
          publish_status();
          long nap = g_deep ? cfg.idle_interval : cfg.soff_interval;
          /* 夜间静默：学到的夜间窗口里息屏，把巡检拉长（Kin quiet_night） */
          if (cfg.quiet_night && night_active((long)time(NULL)) &&
              cfg.quiet_night_s > nap)
            nap = cfg.quiet_night_s;
          sleep(nap);
          continue;
        }
        leave_screen_off();
        missing_since = 0;
      }
      /* ACTIVE：先看 sysfs 信号，熄屏后就不必再跑一次 dumpsys window。 */
      int verify = (++g_scr_check >= 60);
      if (verify) g_scr_check = 0;
      if (screen_is_off_now(verify)) {
        enter_screen_off();
        missing_since = 0;
        publish_status();
        sleep(cfg.soff_interval);
        continue;
      }
    } else if (g_screen_off) {
      /* 策略被改回 keep：退出轻巡检，让下面的常态路径重新压回。 */
      g_screen_off = 0;
      set_timer_slack(50000UL);
      g_deep = 0;
      g_soff_keep = 0;
      g_soff_pkg[0] = 0;
      g_idle_ema = 0;
      g_idle_hold = 0;
      if (!strcmp(g_state, "full")) apply_normal(1);
    }
    /* 灯亮才算一拍：熄屏轻巡检直接 continue，tick 不涨 */
    g_tick_n++;
    sys_tune_tick();
    boot_trim_tick();
    bg_trim_tick((long)time(NULL));
    /* 实时偏移：每轮读一次 PSI / 最热温度传感器 / 充电态。 */
    {
      long anow = mono_sec();
      int adt = ad_last ? (int)(anow - ad_last) : cfg.interval;
      if (adt < 1) adt = 1;
      if (adt > 120) adt = 120;          /* 被暂停/长眠隔久了：按上限算，别把整段当成一轮 */
      ad_last = anow;
      /* PSI 基线只在常态更新；温度停在迟滞带时也继续更新，避免基线卡住。 */
      int base_ok = !strcmp(g_state, "normal");
      int adv = base_ok && !g_screen_off;
      /* 智能模式整条冻结 PSI：它已经按逐簇负载给了目标，PSI 再借额度 */
      struct adapt_cfg ac = cfg.ad;
      if (cfg.strategy == 1) { ac.psi = 0; ac.th = 0; }
      {
        struct adapt ac_now;
        adapt_snapshot(&ac_now);
        g_chg_cache = ac_now.charging;
        g_temp_c_cache = ac_now.temp_m / 1000;
        g_batt_cache = ac_now.capacity;
      }
      if (adapt_tick_ex(&ac, adt, base_ok, adv)) {
        struct adapt a;
        adapt_snapshot(&a);
        adapt_changed = 1;
        log("  实时偏移 %+d 个百分点（PSI %d 档 / 温控 %d 档 / %s）",
            effective_delta(&a), a.psi_steps,
            cfg.strategy == 1 ? 0 : a.th_steps,
            a.chg_on ? "插电放宽" : "未插电");
      }
    }
    /* 先探前台：智能模式要用"这一拍是否换人"做首拍预热 */
    char fg[PKG_LEN] = {0};
    load_game_pkgs();
    load_app_modes();
    int fg_rc = foreground_pkg_throttled(fg);
    /* 游戏态下 top-app PID 集合可能没变（小窗和游戏同进程组） */
    if (fg_rc == 0 && !strcmp(g_state, "game") && !is_game(fg)) {
      /* 只有到点才扫描多窗口；没扫就沿用上一拍的游戏判断，别把游戏态误退掉 */
      int ttl = multi_window_ttl_s();
      int force = ttl == 0 || g_fg_probed_at == 0 ||
                  mono_sec() - g_fg_probed_at >= ttl;
      if (force) {
        fg_rc = foreground_pkg_throttled_ex(fg, 1);
      } else if (g_game[0]) {
        snprintf(fg, PKG_LEN, "%s", g_game);
        fg_rc = 0;
      }
    }
    int game = fg_rc == 0 && g_npkg && is_game(fg);
    if (game) {
      /* 前台探测会被 top-app 里的后台游戏带偏，焦点是"用户正在看的窗口"，
         它明确指向别的应用时就按非游戏处理（进游戏仍走原来的判定，不受影响）。 */
      char fk[PKG_LEN] = {0};
      if (focus_pkg_now(fk) == 0 && fk[0] && !focus_aux(fk) &&
          !is_game_overlay(fk) && !is_game(fk))
        game = 0;
    }
    uint64_t cat_stamp0 = g_cat_stamp;
    load_app_categories();
    int cat_prev = g_cat_idx;
    category_apply(fg);
    int cat_changed = (g_cat_idx != cat_prev) || (g_cat_stamp != cat_stamp0);
    if (cat_changed)
      log("前台: %s → 画像档[%s]", fg[0] ? fg : "-",
          g_cat_idx >= 0 ? g_cat_names[g_cat_idx] : "-");
    /* 前台包名无条件记下来（命中名单与否都要）。 */
    int fg_changed = fg[0] && strcmp(fg, g_fg) != 0;
    if (fg[0]) snprintf(g_fg, sizeof g_fg, "%s", fg);
    else g_fg[0] = 0;

    /* 配置和偏移都看过之后，统一在这里重算生效封顶。 */
    /* 智能模式：每拍推进一次状态机。档位变了就走和"配置变了"同一条 */
    int smart_changed = 0;
    if (cfg.strategy == 1) {
      /* FSM_TICK_S：智能模式决策周期；前台变化/游戏态强制立即决策 */
      long st_now = (long)time(NULL);
      int force = fg_changed || game;
      if (cfg.tick_s > 1 && !force && g_last_smart_tick > 0 &&
          st_now - g_last_smart_tick < cfg.tick_s) {
        /* 未到周期，保持上一拍结果 */
      } else {
        g_last_smart_tick = st_now;
        smart_changed = smart_tick(fg_changed && !game, game && cfg.fsm_game_hint);
      }
    }
    if (smart_changed) cpu_min_refresh();
    /* Kin 的日志契约：前台/类型/状态变化，以及亮屏 60s 心跳，都是同一行 */
    int cam_changed = fg[0] ? camera_hold_update(fg) : 0;
    if (cfg.strategy == 1) {
      long nowms = mono_ms();
      int hb = !g_screen_off && g_smart_fg_log_ms > 0 &&
               nowms - g_smart_fg_log_ms >= 60000;
      if (fg_changed || cat_changed || smart_changed || hb) smart_log_fg();
    }
    if (cfg_changed || adapt_changed || smart_changed || cam_changed) {
      assign_pct(g_pol, g_npol);
      /* 配置变更时压制收口一次：天花板/下限回到新封顶，压制随后 */
      if (cfg_changed) {
        if (reclaim_caps_allowed()) {
          sup_exit();
          /* 进阶最低频改了：先按账本还原旧下限，再让巡逻按新目标写一次 */
          cpu_min_restore_user();
        } else {
          /* 已经交权给游戏/后端：只更新内部状态，节点留给交权方 */
          sup_exit_soft();
          log("配置已更新，当前处于交权态，暂不写节点");
        }
        cpu_min_refresh();
      }
      /* 全局分档刚被重算，生效中的应用专属档位要盖回去 */
      if (g_app_pct > 0 || g_app_big > 0 || g_app_little > 0)
        set_caps_tiers(g_app_pct, g_app_big, g_app_little,
                       g_app[0] ? g_app : "应用专属");
      if (reclaim_caps_allowed()) apply_normal(1);
    }

    /* 切应用/冷启动时系统会重新写 input_boost_ms 和抬高 GPU 底频 */
    if (fg_changed && suppress_on() && !g_sup_chg_pause && !game) {
      suppress_boost_apply();
      suppress_uclamp_apply();
      suppress_extra_apply();
      boost_off_apply();
    }
    /* 切应用时厂商可能顺手重写 cgroup 参数；后台收口随前台变化补一次 */
    if (fg_changed && cfg.bg_light && !game) bg_light_apply();

    /* 满血窗口：开机后前 N 秒、或（可选）熄屏期间。 */
    int boost = 0;
    const char *bwhy = "-";
    if (cfg.boot_full_s > 0 && boot_boost_active()) { boost = 1; bwhy = "boot"; }
    else if (cfg.screen_policy == SCREEN_KEEP && cfg.screen_uncap &&
             !screen_awake())                        { boost = 1; bwhy = "screen"; }

    if (game) {
      /* 连续两拍命中才认为游戏真的在前台 */
      if (++game_seen_n >= 2) missing_since = 0;
      adapt_cancel();   /* 交权态不攒 PSI/温控档位 */
      category_clear();
      /* 换到另一个游戏要重交；同一游戏只在真正连续命中时才补交一次，
         否则前台抖动会每 5 秒重跑一次 unlock_game。 */
      if (strcmp(g_game, fg) && (game_seen_n >= 2 || !g_game[0])) {
        snprintf(g_game, sizeof g_game, "%s", fg);
        unlock_game();
      }
      game_cpuset_fix();
      publish_status();
      sleep(cfg.interval * 2);
      continue;
    }

    if (boost) {
      missing_since = 0;
      adapt_cancel();
      category_clear();
      if (strcmp(g_state, "game") || strcmp(g_reason, bwhy)) {
        snprintf(g_reason, sizeof g_reason, "%s", bwhy);
        if (!strcmp(bwhy, "boot")) big_offline_restore("开机满血");
        hand_back_full(strcmp(bwhy, "boot") ? "熄屏解除限频，交还系统"
                                            : "开机满血窗口，暂不封顶");
        snprintf(g_state, sizeof g_state, "game");
      }
      publish_status();
      sleep(cfg.interval);
      continue;
    }

    /* 分应用档位。优先级 游戏名单 > 满血窗口 > 应用专属 > 全局百分比 */
    int mpct = 0, mbig = 0, mlit = 0, mgpu = 0;
    int has_mode = (!game && !boost && fg[0])
                     ? mode_lookup(fg, &mpct, &mbig, &mlit, &mgpu) : 0;
    int is_full = has_mode && mpct == MODE_FULL;
    /* keep 只影响熄屏：亮屏时按没有专属档位处理，继续走全局分档/学习。 */
    if (has_mode && (mpct == MODE_KEEP || mpct == MODE_SOFF)) has_mode = 0;
    int want_pct = (has_mode && !is_full && mpct > 0) ? mpct : 0;
    int want_big = (has_mode && !is_full) ? mbig : 0;
    int want_little = (has_mode && !is_full) ? mlit : 0;
    int want_gpu = (has_mode && !is_full) ? mgpu : 0;

    if (is_full) {
      missing_since = 0;
      adapt_cancel();
      category_clear();
      snprintf(g_fg, sizeof g_fg, "%s", fg);
      /* full 两者都交还；把生效值标成 full/0，离开时才会按全局重新算。 */
      g_app_pct = MODE_FULL;
      g_app_big = 0;
      g_app_little = 0;
      g_app_gpu = 0;
      if (strcmp(g_app, fg) || strcmp(g_state, "game") || strcmp(g_reason, "app")) {
        snprintf(g_app, sizeof g_app, "%s", fg);
        snprintf(g_reason, sizeof g_reason, "app");
        big_offline_restore("满血应用");
        hand_back_full("应用设为满血，交还系统");
        snprintf(g_state, sizeof g_state, "game");
      }
      publish_status();
      sleep(cfg.interval);
      continue;
    }

    /* 封顶档位要不要换：只在数值变了时重算。 */
    int caps_changed = (want_pct != g_app_pct) ||
                       (want_big != g_app_big) ||
                       (want_little != g_app_little);
    int gpu_changed = (want_gpu != g_app_gpu);
    if (caps_changed) {
      set_caps_tiers(want_pct, want_big, want_little,
                     (want_pct || want_big || want_little) ? fg : "全局分档");
      g_app_pct = want_pct;
      g_app_big = want_big;
      g_app_little = want_little;
    }
    g_app_gpu = want_gpu;
    snprintf(g_app, sizeof g_app, "%s", has_mode ? fg : "");
    /* GPU 只换了应用档位、CPU 没换时也要立刻写，巡检只往回压、不会主动升 */
    if (gpu_changed) {
      if (want_gpu > 0) log("  封顶重算（%s 专属 GPU %d%%）", fg, want_gpu);
      else log("  GPU 回到全局 %d%%", cfg.gpu_pct);
      apply_gpu_cap(1);
    }
    if (has_mode) {
      missing_since = 0;
      int had_cat = g_cat_idx >= 0;
      category_clear();
      if (had_cat) cat_changed = 1;
      apply_normal(caps_changed || adapt_changed || cat_changed || smart_changed);
      gpu_patrol();     /* 这一支提前 continue，不巡检的话 Boost 会把 40% 顶回去 */
      publish_status();
      sleep(cfg.strategy == 1 ? kSmartTickSec : cfg.interval);
      continue;
    }

    /* 熄屏 / 开机窗口结束：直接压回，不吃"退出宽限"。 */
    if (!strcmp(g_state, "game") && strcmp(g_reason, "game")) {
      /* 这一支同时兜"满血窗口到期"和"离开满血应用"两种 */
      log("%s，压回常态封顶", !strcmp(g_reason, "app") ? "离开满血应用"
                                                       : "满血窗口结束");
      g_game[0] = 0;
      g_app[0] = 0;
      apply_normal(1);
    }

    if (!strcmp(g_state, "game")) {
      game_seen_n = 0;   /* 这一拍没命中：连续计数归零，宽限计时继续走 */
      /* 迟滞：切后台/弹窗造成的短暂丢失不立刻收回 */
      if (!missing_since) {
        missing_since = mono_sec();
        log("  游戏离开前台，%d s 内仍保持解锁", cfg.grace);
      } else if (mono_sec() - missing_since >= cfg.grace) {
        g_game[0] = 0;
        log("游戏已离开前台，复位到常态封顶");
        apply_normal(1);
      }
    } else {
      missing_since = 0;
      
      /* force 带上 caps_changed：封顶档位这一轮刚换过（离开专属应用回到全局） */
      apply_normal(caps_changed || adapt_changed || cat_changed);
      if (cat_changed) apply_gpu_cap(1);
      gpu_patrol();
      /* 工作点参数周期性补应用：系统会动态切 walt↔scx，切走的窗口里 */
      suppress_gov_apply();
    }
    publish_status();
    /* 动态封顶：亮屏常态把长睡切成 1s 快拍（快拍里只做压制与压回） */
    {
      struct adapt a;
      adapt_snapshot(&a);
      static int lim_was_on;
      if (cfg.limiter && !a.chg_on) {
        lim_was_on = 1;
        for (int k = 0; k < cfg.interval && !g_stop; k++) {
          limiter_tick();
          sleep(1);
        }
      } else if (lim_was_on) {
        /* 关总开关或插电：这一支原来直接跳过 tick，limiter 压过的 max/min
           和 limt* 历史值就留在原地。这里补一次交还。 */
        lim_was_on = 0;
        limiter_release_nodes();
      } else if (suppress_on() && !a.chg_on) {
        if (g_sup_chg_pause) {
          g_sup_chg_pause = 0;
          log("动态封顶：拔电恢复");
          /* 充电期间交还过 boost/uclamp；拔电立刻补回，不能等下一次状态变化 */
          suppress_boost_apply();
          suppress_smooth_apply();
          suppress_uclamp_apply();
          suppress_extra_apply();
          g_sup_reapply_at = mono_sec();
        }
        for (int k = 0; k < cfg.interval && !g_stop; k++) {
          suppress_tick();
          sleep(1);
        }
      } else {
        if (suppress_on() && !g_sup_chg_pause) {
          sup_exit();
          g_sup_chg_pause = 1;
          log("动态封顶：充电中暂停（插电不封顶）");
        } else if (cfg.strategy == 1) {
          g_sup_chg_pause = 0;
          sleep(kSmartTickSec);
        } else {
          sleep(cfg.interval);
        }
      }
    }
  }

  cleanup();
  return 0;
}
#endif /* !SF_TEST */