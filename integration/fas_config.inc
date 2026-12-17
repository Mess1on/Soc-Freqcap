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
  /* 仅观察是禁写承诺：重复或损坏的显式值不能退回控制模式。 */
  if (!cfg_lookup(text,"FAS_OBSERVE",NULL) && (cfg_lookup(text,"FAS_OBSERVE",v) ||
      (strcmp(v,"0") && strcmp(v,"1")))) ok=0;
  free(text);
  return ok;
}
