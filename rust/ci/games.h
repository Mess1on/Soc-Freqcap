/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
/* No heap allocation or locks on lookups. The signal handler only sets g_stop. */
struct sf_games { uint16_t slots[2048]; };
static struct sf_games sf_games;
static int sf_index_rows = -1;
_Static_assert(MAX_PKG==512 && PKG_LEN==256 && sizeof(struct sf_games)==4096,"Rust game index layout");
extern int rs_game_add(struct sf_games *,const char (*)[PKG_LEN],int,const char *);
extern int rs_is_game(const struct sf_games *,const char (*)[PKG_LEN],const char *);
static void load_game_pkgs(void) {
  uint64_t stamp=file_stamp(GAME_LIST);
  if(!stamp || stamp==g_pkg_stamp) return;
  FILE *f=fopen(GAME_LIST,"r");
  if(!f) return;
  /* A failed read or atomic replacement must not erase the last good whitelist. */
  static char next[MAX_PKG][PKG_LEN];
  struct sf_games ix={0};
  int n=0, fail=0;
  char line[PKG_LEN];
  while(n<MAX_PKG && fgets(line,sizeof line,f)) {
    trim(line);
    if(!line[0] || line[0]=='#' || !strchr(line,'.'))continue;
    int take=rs_game_add(&ix,next,n,line);
    if(take<0){fail=1;break;}
    if(take>0) {memcpy(next[n],line,strlen(line)+1);++n;}
  }
  if(ferror(f))fail=1;
  if(fclose(f) || fail || stamp!=file_stamp(GAME_LIST))return;
  memcpy(g_pkgs,next,(size_t)n*PKG_LEN);
  sf_games=ix;
  g_npkg=sf_index_rows=n;
  g_pkg_stamp=stamp;
  log("游戏名单已加载: %d 个包名",g_npkg);
}
