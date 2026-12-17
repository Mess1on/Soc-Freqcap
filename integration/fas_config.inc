static int cfg_lookup(const char *text, const char *key, char *out) {
  size_t len = strlen(key);
  int auth = !strcmp(key,"FAS_ENABLED") || !strcmp(key,"FAS_TARGET_FPS") || !strcmp(key,"THREAD_ALLOC") ||
             !strcmp(key,"THREAD_ALLOC_GAME") || !strcmp(key,"FAS_OBSERVE") || !strcmp(key,"STRATEGY");
  int found = 0;
  for (const char *p=text; p && *p;) {
    const char *end = strchr(p, '\n');
    if (!end) end = p + strlen(p);
    const char *k = p;
    p = *end ? end+1 : end;
    while (k<end && isspace((unsigned char)*k)) k++;
    if ((size_t)(end-k) <= len || memcmp(k,key,len)) continue;
    if (k[len]!='=') {
      /* 仅观察不能因为等号前误加了空格就被当作缺省的控制模式。 */
      if ((!strcmp(key,"FAS_OBSERVE") || !strcmp(key,"FAS_TARGET_FPS")) &&
          isspace((unsigned char)k[len])) return out ? -1 : 0;
      continue;
    }
    if (!out) return 0;
    const char *v=k+len+1;
    if (auth && found) return -1;
    if (v==end && !auth) continue;
    if (end-v >= 512) return -1;
    memcpy(out,v,end-v); out[end-v]=0;
    if (!auth) return 0;
    found=1;
  }
  return found ? 0 : -1;
}
/* 只接受规范的十进制整数，配置文件被手工写坏时按项使用推荐值。 */
static int tune_option(const char *p,int lo,int hi,int fallback) {
  if(!*p || strlen(p)>3) return fallback;
  int neg=*p=='-'; if(neg) p++;
  if(!*p || (*p=='0' && (neg || p[1]))) return fallback;
  int value=0;
  for(;*p;p++) {
    if(*p<'0' || *p>'9') return fallback;
    value=value*10+(*p-'0');
  }
  return clampi(neg?-value:value,lo,hi,fallback);
}
/* 一次快照同时核对开关、策略与高级项。旧版固定 FPS 偏移和可调冷却不作新参数。 */
static int fas_read_config(struct fas_tuning *tune) {
  char *text = cfg_snapshot(), v[512];
  *tune = fas_defaults;
  if (!text) return 0;
  int ok = !cfg_lookup(text,"FAS_ENABLED",v) && !strcmp(v,"1") &&
           !cfg_lookup(text,"STRATEGY",v) && !strcmp(v,"cap");
  struct {const char *name; int lo,hi,*value;} spec[]={
    {"FAS_MARGIN_60_X10",0,30,&tune->margin_x10}, {"FAS_TARGET_PM",-50,10,&tune->trim_pm},
    {"FAS_CORRECT",0,1,&tune->correct}, {"FAS_LOW_FPS",0,240,&tune->low_fps},
    {"FAS_OBSERVE",0,1,&tune->observe}
  };
  for (size_t i=0; i<sizeof spec/sizeof *spec; i++) {
    if (!cfg_lookup(text,spec[i].name,v))
      *spec[i].value=tune_option(v,spec[i].lo,spec[i].hi,*spec[i].value);
  }
  if (tune->low_fps<5) tune->low_fps=0;
  /* 旧配置缺项表示自动。显式目标损坏或重复时不能静默改用其他档位。 */
  if (!cfg_lookup(text,"FAS_TARGET_FPS",NULL)) {
    int fps=cfg_lookup(text,"FAS_TARGET_FPS",v) ? -1 : tune_option(v,0,240,-1);
    if (fps && fps<24) ok=0;
    else tune->target_fps=fps;
  }
  /* 仅观察是禁写承诺：重复或损坏的显式值不能退回控制模式。 */
  if (!cfg_lookup(text,"FAS_OBSERVE",NULL) && (cfg_lookup(text,"FAS_OBSERVE",v) ||
      (strcmp(v,"0") && strcmp(v,"1")))) ok=0;
  free(text);
  return ok;
}
