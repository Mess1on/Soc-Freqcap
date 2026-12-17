    if (game) {
      daily_refresh = 1; /* configuration may have changed while writers were frozen */
      missing_since = 0;
      adapt_cancel();
      category_clear();
      snprintf(g_fg, sizeof g_fg, "%s", fg);
      if (!held_game || strcmp(g_game, fg)) {
        snprintf(g_game, sizeof g_game, "%s", fg);
        unlock_game();
      } else if (game_release_pending()) retry_game_release();
      /* 默认交权不变。仅参与 FAS 的游戏暂停线程策略，被排除的游戏走原路径。 */
      int sampling=fas_begin(seen);
      if (game_release_pending()) ta_release("handback");
      else if (!fas_reserved) ta_tick(fg_rc == 0);
      if (!sampling) {
        publish_status();
        daily_wait(g_cap_records_n ? 1000 : cfg.interval * 1000);
      } else {
        /* 快速节拍只用于参与的游戏。每批都独立复核前台、总开关与单游戏排除。 */
        long report=0;
        while (!g_stop) {
          long begin=mono_ms(); int held=fas.held;
          if (!fas_poll()) {publish_status();break;}
          if (held!=fas.held || begin>=report) { publish_status();report=begin+700; }
          if (g_stop || !fas_fresh()) {fas_leave("config");break;}
          heartbeat();
          /* 165 Hz 及以上预留帧环余量，避免跨 128 条后丢失上一批锚点。 */
          long rest=begin+(fas.ring.period<=6200000?300:410)-mono_ms();
          if (daily_wait(rest<60?60:(int)rest)) {fas_leave("config");break;}
          /* 先等到下一采样点再复核线程，避免观察模式重入时立刻重复消费上一帧。 */
          if (!fas_reserved && cfg.thread_alloc_game && mono_ms()-fas.thread_check>=3000) break;
        }
      }
      continue;
    }
