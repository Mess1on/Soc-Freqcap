#ifndef FAS_WINDOW_H
#define FAS_WINDOW_H
#include <string.h>

/* 仅保存默认屏、主用户的一份身份；不借用转储缓冲区。 */
struct fas_focus {
  char pkg[256], cls[512], win[17], act[17], task[11];
  int fullscreen;
};
#define FW_DIG "0123456789"
#define FW_HEX FW_DIG "abcdefABCDEF"
#define FW_NAME FW_DIG "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_."
#define FW_START(s, lit) (!strncmp((s), (lit), sizeof(lit) - 1))

static int fw_end(char c) { return !c || strchr(" \t\r\n", c) != NULL; }
static char *fw_line(char *p, const char *prefix) {
  while (p) {
    p += strspn(p, " \t");
    if (!strncmp(p, prefix, strlen(prefix))) return p;
    p = strchr(p, '\n');
    if (p) ++p;
  }
  return NULL;
}
/* 缺字段与字段冲突分开，后者连可选项也不能放行。 */
static const char *fw_key(const char *s, const char *key) {
  const char *p = s, *hit = NULL;
  while ((p = strstr(p, key))) {
    if (p == s || fw_end(p[-1])) {
      if (hit) return "";
      hit = p + strlen(key);
    }
    p += strlen(key);
  }
  return hit;
}
static int fw_is(const char *s, const char *key, const char *value, int optional) {
  const char *p = fw_key(s, key);
  size_t n = strlen(value);
  return !p ? optional : !strncmp(p, value, n) && fw_end(p[n]);
}
static const char *fw_component(const char *p, const char *pkg, char *cls) {
  size_t n = strlen(pkg);
  if (strncmp(p, pkg, n) || p[n] != '/') return NULL;
  p += n + 1;
  size_t m = strspn(p, FW_NAME "$");
  if (*p != '.') n = 0;
  if (!m || n + m >= 512 || p[m-1] == '.') return NULL;
  for (size_t i = 1; i < m; ++i) if (p[i-1] == '.' && p[i] == '.') return NULL;
  memcpy(cls, pkg, n);
  memcpy(cls+n, p, m);
  cls[n+m] = 0;
  return p+m;
}
static const char *fw_record(const char *s, const char *pkg, char *cls, char *id, char *task) {
  const char *prefix = task ? "ActivityRecord{" : "Window{";
  if (!s || strncmp(s, prefix, strlen(prefix))) return NULL;
  s += strlen(prefix);
  size_t n = strspn(s, FW_HEX);
  if (!n || n > 16 || !FW_START(s+n, " u0 ")) return NULL;
  memcpy(id, s, n); id[n] = 0;
  s = fw_component(s+n+4, pkg, cls);
  if (!s) return NULL;
  if (task) {
    if (!FW_START(s, " t")) return NULL;
    s += 2; n = strspn(s, FW_DIG);
    if (!n || n > 10) return NULL;
    memcpy(task, s, n); task[n] = 0;
    s += n;
  }
  return *s == '}' ? s+1 : NULL;
}
static int fw_matches(const char *s, const struct fas_focus *f, int app, char suffix) {
  char cls[512], id[17], task[11];
  const char *p = fw_record(s, f->pkg, cls, id, app ? task : NULL);
  return p && (suffix ? *p == suffix : fw_end(*p)) && !strcmp(cls, f->cls) &&
         !strcmp(id, app ? f->act : f->win) && (!app || !strcmp(task, f->task));
}
static int fas_same_focus(const struct fas_focus *a, const struct fas_focus *b) {
  return a && b && *a->win && a->fullscreen == b->fullscreen && !strcmp(a->pkg,b->pkg) &&
         !strcmp(a->cls,b->cls) && !strcmp(a->win,b->win) && !strcmp(a->act,b->act) && !strcmp(a->task,b->task);
}
static int fas_window(char *displays, const char *pkg, struct fas_focus *out) {
  if (!out) return 0;
  *out = (struct fas_focus){0};
  if (!displays || !pkg || !*pkg || strlen(pkg) >= sizeof(out->pkg) || pkg[strspn(pkg, FW_NAME)] ||
      !fw_is(displays, "mTopFocusedDisplayId=", "0", 1) || !strchr(pkg,'.')) return 0;
  if (strchr(FW_DIG "_.", *pkg)) return 0;
  for (const char *p = pkg; *p; ++p) if (*p == '.' && strchr(FW_DIG "_.", p[1])) return 0;
  char *d = NULL, *next = NULL, cls[512];
  for (char *p = fw_line(displays, "Display:"); p; p = fw_line(p+8, "Display:")) {
    const char *h = p+8; h += strspn(h, " \t");
    if (d && !next) next = p;
    if (!FW_START(h, "mDisplayId=0") || !fw_end(h[12])) continue;
    if (d) return 0;
    d = p;
  }
  if (!d) return 0;
  if (next) *next = 0;
  if (!fw_is(d,"mAwake=","true",0) || !fw_is(d,"mScreenOnFully=","true",0) ||
      !fw_is(d,"mScreenOnEarly=","true",1) || !fw_is(d,"mShowingDream=","false",1) ||
      !fw_is(d,"mDreamingLockscreen=","false",1) || !fw_is(d,"mKeyguardShowing=","false",1) ||
      !fw_is(d,"isKeyguardShowing=","false",fw_key(d,"mKeyguardShowing=") != NULL) ||
      !fw_is(d,"mFixedRotationLaunchingApp=","null",1)) return 0;
  struct fas_focus f = {0};
  strcpy(f.pkg, pkg);
  const char *w = fw_record(fw_key(d,"mCurrentFocus="),pkg,f.cls,f.win,NULL);
  const char *a = fw_record(fw_key(d,"mFocusedApp="),pkg,cls,f.act,f.task);
  if (!w || !fw_end(*w) || !a || !fw_end(*a) || strcmp(f.cls,cls)) return 0;
  const char *top = fw_key(d,"mTopFullscreenOpaqueWindowState=");
  const char *obs = fw_key(d,"mObscuringWindow=");
  if (obs && !fw_is(d,"mObscuringWindow=","null",0) && !fw_matches(obs,&f,0,0)) return 0;
  /* 没有明确的全屏策略窗时只能观察，null 遮挡项本身不能证明全屏。 */
  f.fullscreen = fw_matches(top,&f,0,0);
  if (top && !f.fullscreen && !fw_is(d,"mTopFullscreenOpaqueWindowState=","null",0)) return 0;
  *out = f;
  return 1;
}

/* 数字只认完整十进制，避免截断、溢出或把非法值当成屏幕 0。 */
static int fw_num(const char **s) {
  const char *p = *s;
  size_t n = p ? strspn(p, FW_DIG) : 0;
  if (!n || n > 10 || (n > 1 && *p == '0')) return -1;
  int v = 0;
  while (n--) {
    int d = *p++ - '0';
    if (v > (2147483647-d)/10) return -1;
    v = 10*v + d;
  }
  *s = p;
  return v;
}
static int fw_owner(const char *s, int pid, unsigned uid) {
  const char *u = fw_key(s,"mOwnerUid="), *p = fw_key(s,"mSession=");
  if (fw_num(&u) != (int)uid || !fw_end(*u) || !p || !FW_START(p,"Session{")) return 0;
  p += 8;
  size_t n = strspn(p, FW_HEX);
  if (!n || n > 16 || p[n] != ' ') return 0;
  p += n+1;
  if (fw_num(&p) != pid || *p++ != ':') return 0;
  int app = FW_START(p,"u0a");
  if (app) p += 3;
  int v = fw_num(&p);  /* 有的版本在 u0a 后输出完整 appId，有的减去 10000。 */
  return (v == (int)uid || (app && v == (int)uid-10000)) && *p == '}' && fw_end(p[1]);
}
static int fw_full(char *s) {
  char *frames = fw_line(s,"Frames:");
  if (!frames || fw_line(frames+7,"Frames:")) return 0;
  char *end = strchr(frames,'\n');
  if (end) *end = 0;
  const char *a = fw_key(frames,"frame=");
  if (!a || !FW_START(a,"[0,0][")) return 0;
  const char *p = a+6;
  if (fw_num(&p) <= 0 || *p++ != ',' || fw_num(&p) <= 0 || *p != ']' || !fw_end(p[1])) return 0;
  char rect[32];
  memcpy(rect,a,p-a+1); rect[p-a+1] = 0;
  return fw_is(frames,"display=",rect,0) && fw_is(frames,"parent=",rect,0);
}
static int fas_visible(char *visible, const struct fas_focus *focus, int pid, unsigned uid) {
  if (!visible || !focus || !focus->fullscreen || pid <= 0 || uid < 10000 || uid >= 20000) return 0;
  const char *w = fw_key(visible,"mCurrentFocus="), *a = fw_key(visible,"mFocusedApp=");
  if ((w && !fw_matches(w,focus,0,0)) || (a && !fw_matches(a,focus,1,0))) return 0;
  int seen = 0;
  /* visible 按从上至下排列；上方有未知窗即退让，不猜透明度或浮条厂商。 */
  for (char *p = fw_line(visible,"Window #"), *next; p; p = next) {
    char *s = strchr(p,'\n');
    if (!s) return 0;
    *s++ = 0;
    next = fw_line(s,"Window #");
    if (next == s) return 0;
    if (next) next[-1] = 0;
    const char *h = p+8, *d = fw_key(s,"mDisplayId=");
    int screen = fw_num(&d);
    if (fw_num(&h) < 0 || !FW_START(h," Window{") || screen < 0 || !fw_end(*d)) return 0;
    if (!fw_matches(h+1,focus,0,':')) {
      if (!seen && !screen && !(fw_is(s,"isVisible=","false",0) && fw_is(s,"isOnScreen=","false",0))) return 0;
      continue;
    }
    if (seen || screen || !fw_owner(s,pid,uid) || !fw_is(s,"package=",focus->pkg,0) ||
        !fw_matches(fw_key(s,"mActivityRecord="),focus,1,0) ||
        !(fw_is(s,"ty=","BASE_APPLICATION",0) || fw_is(s,"ty=","APPLICATION",0)) ||
        !fw_is(s,"isVisible=","true",0) || !fw_is(s,"isOnScreen=","true",0) ||
        !fw_is(s,"mObscured=","false",0) || !fw_is(s,"mViewVisibility=","0x0",1) ||
        !fw_is(s,"mHaveFrame=","true",1) || !fw_is(s,"mHasSurface=","true",1) ||
        !fw_is(s,"mInMultiWindowMode=","false",1) || !fw_full(s)) return 0;
    seen = 1;
  }
  return seen;
}

static const char *fw_name(const char *s, const struct fas_focus *f) {
  char cls[512];
  const char *p = fw_component(s,f->pkg,cls);
  return p && !strcmp(cls,f->cls) ? p : NULL;
}
static const char *fw_surface(const char *s, const struct fas_focus *f, size_t *prefix) {
  const char *start = s;
  size_t n = strspn(s,FW_HEX);
  if (n && n <= 16 && s[n] == ' ') s += n+1;
  int bracket = FW_START(s,"SurfaceView[");
  if (!bracket && !FW_START(s,"SurfaceView - ")) return NULL;
  s += bracket ? 12 : 14;
  *prefix = (size_t)(s-start);
  s = fw_name(s,f);
  if (!s || (bracket && *s++ != ']')) return NULL;
  return s;
}
/* 每次只找一个精确编号，最多六遍，不给整棵树分配空间。 */
#define FW_REQ "RequestedLayerState{"
static const char *fw_node(char *list, char *end, int *id, int *relative) {
  const char *name = NULL;
  int parent = -1;
  for (char *p = list; p < end; p += strlen(p)+1) {
    if (!FW_START(p,FW_REQ)) continue;
    const char *mark = strrchr(p,'#');
    if (!mark) continue;
    const char *q = mark+1;
    if (fw_num(&q) != *id) continue;
    if (name || mark != strchr(p,'#') || !FW_START(q," parentId=")) return NULL;
    name = p + sizeof(FW_REQ)-1;
    q += 10;
    parent = fw_num(&q);
    if (parent < 0 || parent == *id) return NULL;
    if (FW_START(q," relativeParentId=")) {
      q += sizeof(" relativeParentId=")-1;
      if (!relative || (*relative = fw_num(&q)) < 0) return NULL;
    }
    if (FW_START(q," z=")) {
      q += 3;
      if (*q == '-') ++q;
      size_t n = strspn(q,FW_DIG);
      if (!n || n > 10) return NULL;
      q += n;
    }
    if (strcmp(q,"}")) return NULL;
  }
  *id = parent;
  return name;
}
static int fw_chain(char *list, char *end, const struct fas_focus *f, int id,
                    const char *leaf, const char *container) {
  int relative = -1;
  if (!container || fw_node(list,end,&id,NULL) != leaf || fw_node(list,end,&id,&relative) != container) return 0;
  const char *s = fw_node(list,end,&id,NULL);
  if (!s || !FW_START(s,"Bounds for - ") || !(s = fw_name(s+13,f)) || *s != '#') return 0;
  if (relative >= 0 && relative != id) return 0;
  s = fw_node(list,end,&id,NULL);
  if (!s || !FW_START(s,"VRI-") || !(s = fw_name(s+4,f)) || *s != '#') return 0;
  s = fw_node(list,end,&id,NULL);
  size_t n = strlen(f->win);
  if (!s || strncmp(s,f->win,n) || s[n] != ' ' || !(s = fw_name(s+n+1,f)) || *s != '#') return 0;
  return fw_matches(fw_node(list,end,&id,NULL),f,1,'#');
}
static int fas_layer(char *list, const struct fas_focus *focus, char *out, size_t cap) {
  if (!out || !cap) return 0;
  *out = 0;
  if (!list || !focus || !*focus->win) return 0;
  char *end = list + strlen(list), *best = NULL;
  const char *base = NULL, *container = NULL;
  size_t len = 0;
  int wrap = 0, blast = 0, id = -1;
  for (char *p = list; p < end; ++p)
    if (*p == '\n' || (*p == '\r' && p[1] == '\n')) *p = 0;
  for (char *p = list; p < end; p += strlen(p)+1) {
    int req = FW_START(p,FW_REQ);
    const char *s = req ? p+sizeof(FW_REQ)-1 : p;
    size_t n = 0;
    const char *q = fw_surface(s,focus,&n);
    if (!q) continue;
    /* 同名容器和它的 BLAST 是一对；不同前缀或同类重复均不猜。 */
    if (base && (wrap != req || len != n || memcmp(base,s,n))) return 0;
    base = s; len = n; wrap = req;
    if (FW_START(q," (BLAST)")) ++q;
    int child = FW_START(q,"(BLAST)");
    if (child) q += 7;
    int num = -1;
    if (*q == '#') {
      ++q;
      if ((num = fw_num(&q)) < 0) return 0;
    }
    if (req ? num < 0 : *q != 0) return 0;
    if (child) {
      if (blast) return 0;
      blast = 1; best = p; id = num;
    } else {
      if (container) return 0;
      container = s;
      if (!best) best = p;
    }
  }
  if (!best || (wrap && (!blast || !fw_chain(list,end,focus,id,best+sizeof(FW_REQ)-1,container)))) return 0;
  if (strlen(best) >= cap) return 0;
  strcpy(out,best);  /* 保留包装、空格及编号，调用方仅作为单个参数使用。 */
  return 1;
}
#undef FW_REQ
#undef FW_START
#undef FW_NAME
#undef FW_HEX
#undef FW_DIG
#endif
