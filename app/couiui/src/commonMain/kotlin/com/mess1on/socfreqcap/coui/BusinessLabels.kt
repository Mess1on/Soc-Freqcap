// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap.coui

import androidx.compose.runtime.Composable
import com.mess1on.socfreqcap.coui.resources.*
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource

/**
 * Display-only bridge for the original business UI. Pass known UI fields, never user input,
 * app names, documents or server prose: a String alone carries no origin information.
 * Keep original IDs, indices and values for selection, editing, persistence and callbacks.
 * No trimming, token substitution, numeric parsing or translation cache.
 */
@Composable
internal fun localized(text: String): String {
    if (text.isEmpty() || text.length > 76) return text
    // Bounded dispatch keeps the exact-match functions small. Buckets are not identifiers.
    val upstream = when (text) {
        "学习参数、智能策略、应用分类和性能配置" -> Res.string.kin_merge_summary
        "当前配置参数" -> Res.string.kin_merge_params
        "性能配置" -> Res.string.kin_merge_profile
        "运行模式" -> Res.string.kin_merge_mode
        "已保存，未确认生效" -> Res.string.kin_merge_stored
        "每次一个目标" -> Res.string.kin_merge_one
        "本地预览" -> Res.string.kin_merge_offline
        "不联网" -> Res.string.kin_merge_local
        "单应用调节" -> Res.string.kin_merge_oneapp
        "调节单个应用" -> Res.string.kin_merge_entry
        "AI 调节此应用" -> Res.string.kin_merge_app
        "调节此分类" -> Res.string.kin_merge_category
        "选择应用" -> Res.string.kin_merge_choose
        "读取本机配置" -> Res.string.kin_merge_loading
        "读取调节基线" -> Res.string.kin_merge_read
        "刷新调节基线" -> Res.string.kin_merge_refresh
        "读取本机参数并预览建议" -> Res.string.kin_merge_policy
        "开始问答" -> Res.string.kin_merge_start
        "继续问答" -> Res.string.kin_merge_next
        "刷新配置与授权" -> Res.string.kin_merge_auth
        "固定模式 · 整机调节" -> Res.string.kin_merge_charge
        "本地流畅方案" -> Res.string.kin_merge_relax
        "本地省电方案" -> Res.string.kin_merge_save
        "按已核实的 CPU / GPU 频域预览" -> Res.string.kin_merge_fields
        "只读取你选择的应用，不发送应用列表" -> Res.string.kin_merge_privacy
        "首页" -> Res.string.r3_home
        "功能" -> Res.string.r3_features
        "应用策略" -> Res.string.r3_app_rules
        "主题设置" -> Res.string.r3_appearance
        "设备监测" -> Res.string.r3_monitor
        "设备调优" -> Res.string.r3_tuning
        "应用设置" -> Res.string.r3_app_settings
        "版本" -> Res.string.r3_version
        "项目与支持" -> Res.string.r3_project
        "常规与权限" -> Res.string.r3_permissions
        "常规偏好与权限" -> Res.string.r3_settings_hint
        "配色、壁纸与动效" -> Res.string.r3_theme_hint
        "CPU 系统读数" -> Res.string.r3_cpu_reads
        "Max 只降 · MHz" -> Res.string.r3_down_mhz
        "只读 · MHz" -> Res.string.r3_readonly_mhz
        "频率簇" -> Res.string.r3_cluster
        "设置 CPU Max" -> Res.string.r3_set_cpu
        "设置 GPU 上限" -> Res.string.r3_set_gpu
        "FAS 帧率观察" -> Res.string.r3_fps
        "仅观察帧率" -> Res.string.r3_fps_only
        "只观察，不接管调频" -> Res.string.r3_hint_fps
        "按簇选择频点或百分比" -> Res.string.r3_hint_cpu
        "预览建议，确认后手动应用" -> Res.string.r3_hint_ai
        "游戏、满血与应用场景" -> Res.string.r3_hint_apps
        "六态与温控 · 只读" -> Res.string.r3_hint_smart
        "GPU 六态与温控" -> Res.string.r3_hint_gpu
        "选择频点或百分比" -> Res.string.r3_hint_clock
        "频率、负载与温度" -> Res.string.r3_hint_track
        "亮屏与待机耗电" -> Res.string.r3_hint_energy
        "核对目标与实际读回" -> Res.string.r3_hint_read
        "频率上限、熄屏与交权" -> Res.string.r3_hint_cap
        "额外限制 GPU 上限" -> Res.string.r3_hint_profile
        "按应用类别设置" -> Res.string.r3_hint_category
        "低电与夜间设置" -> Res.string.r3_hint_low
        "深睡设置与白名单" -> Res.string.r3_hint_sleep
        "当前：固定限频" -> Res.string.r3_mode_cap
        "当前：智能调度" -> Res.string.r3_mode_smart
        "固定限频或智能调度" -> Res.string.r3_mode
        "CPU 交权待确认" -> Res.string.r3_handover
        "CPU 控制待确认" -> Res.string.r3_inactive
        "固定策略 · 只降" -> Res.string.r3_lower
        "智能策略 · 只降" -> Res.string.r3_lower_smart
        "CPU 由系统调度，旧调频与线程设置保留但不生效。" -> Res.string.r3_system
        else -> null
    }
    if (upstream != null) return stringResource(upstream)
    val resource = when ((text.first().code + text.length) and 31) {
        0 -> label00(text)
        1 -> label01(text)
        2 -> label02(text)
        3 -> label03(text)
        4 -> label04(text)
        5 -> label05(text)
        6 -> label06(text)
        7 -> label07(text)
        8 -> label08(text)
        9 -> label09(text)
        10 -> label10(text)
        11 -> label11(text)
        12 -> label12(text)
        13 -> label13(text)
        14 -> label14(text)
        15 -> label15(text)
        16 -> label16(text)
        17 -> label17(text)
        18 -> label18(text)
        19 -> label19(text)
        20 -> label20(text)
        21 -> label21(text)
        22 -> label22(text)
        23 -> label23(text)
        24 -> label24(text)
        25 -> label25(text)
        26 -> label26(text)
        27 -> label27(text)
        28 -> label28(text)
        29 -> label29(text)
        30 -> label30(text)
        31 -> label31(text)
        else -> null
    } ?: return text
    return stringResource(resource)
}

private fun label00(text: String): StringResource? = when (text) {
    "0 自动，或 5–240 FPS" -> Res.string.biz_policy_fas_0_for_auto_or_5_240_fps
    "GPU 不支持调节或未报告基线，已从本次请求移除。" -> Res.string.biz_kin_studio_gpu_tuning_is_unsupported_or_the_baseline
    "临近闹钟或提醒，暂缓进入" -> Res.string.biz_apps_book_alarm_or_reminder_due_soon_delaying_deep
    "主守护巡检" -> Res.string.biz_apps_book_main_daemon_checks
    "今日额度已用完，北京时间 00:00 重置。" -> Res.string.biz_studio_advice_daily_quota_exhausted_resets_at_00_00
    "保存只更新均衡，不切换日用画像。请先处理手动选择，再切换或请求 AI。" -> Res.string.biz_composite_saving_updates_only_balanced_not_the_daily
    "保存只更新快速，不切换日用画像。请先处理手动选择，再切换或请求 AI。" -> Res.string.biz_composite_saving_updates_only_fast_not_the_daily
    "保存只更新性能，不切换日用画像。请先处理手动选择，再切换或请求 AI。" -> Res.string.biz_composite_saving_updates_only_performance_not_the_daily
    "保存只更新省电，不切换日用画像。请先处理手动选择，再切换或请求 AI。" -> Res.string.biz_composite_saving_updates_only_power_saver_not_the
    "保存只更新社交，不切换日用画像。请先处理手动选择，再切换或请求 AI。" -> Res.string.biz_composite_saving_updates_only_social_not_the_daily
    "保存只更新视频，不切换日用画像。请先处理手动选择，再切换或请求 AI。" -> Res.string.biz_composite_saving_updates_only_video_not_the_daily
    "保存只更新阅读，不切换日用画像。请先处理手动选择，再切换或请求 AI。" -> Res.string.biz_composite_saving_updates_only_reading_not_the_daily
    "保存只更新音乐，不切换日用画像。请先处理手动选择，再切换或请求 AI。" -> Res.string.biz_composite_saving_updates_only_music_not_the_daily
    "免登录接口暂不可用，仍可使用本机问答。" -> Res.string.biz_guest_quota_guest_service_unavailable_the_local_questionnaire_still
    "固定省电偏向" -> Res.string.biz_policy_smart_fixed_power_saving_bias
    "图形" -> Res.string.biz_policy_smart_graphics
    "基础保护路径" -> Res.string.biz_monitor_basic_protection
    "夜间安静" -> Res.string.biz_policy_global_quiet_nights
    "夜间开始" -> Res.string.biz_policy_global_start_hour
    "夜间结束" -> Res.string.biz_policy_global_end_hour
    "导入配置" -> Res.string.biz_preferences_import_configuration
    "导出日志" -> Res.string.biz_preferences_export_logs_1008
    "导出配置" -> Res.string.biz_preferences_export_configuration
    "当前为手动，拖动后开始联动" -> Res.string.biz_policy_cap_manual_mode_drag_to_adjust_all_clusters
    "当前没有可确认的画像上限。" -> Res.string.biz_profile_rules_no_profile_caps_can_be_verified_right
    "持续轻载且频率偏高时试降一档；游戏、相机、智能模式和充电时暂停" -> Res.string.biz_policy_global_try_one_step_lower_under_sustained_light
    "搜索应用" -> Res.string.biz_account_panel_search_apps
    "放弃" -> Res.string.biz_background_editor_discard
    "整机、单应用的可用次数以本页为准。智能目标及画像采用 Kin 接口，额度以对应回执为准。按本机安装时生成的随机标识计次，不需要账号，也不读取硬件序列号。" ->
        Res.string.biz_guest_quota_this_page_shows_remaining_device_wide_and
    "智能模式暂停" -> Res.string.biz_dynamic_status_paused_in_smart_mode
    "本游戏已排除。保存规则不会让它恢复参与。" -> Res.string.biz_policy_rule_pages_this_game_is_excluded_saving_rules_will
    "核对并重试原请求" -> Res.string.biz_kin_studio_review_and_retry_original_request
    "模块已安装到待生效目录。请按管理器提示重启后，回来点重新检查。" ->
        Res.string.biz_module_backend_module_installed_and_pending_activation_reboot_as
    "游戏不能直接覆盖" -> Res.string.biz_app_cap_rules_game_profiles_cannot_be_overridden_directly
    "游戏或关闭时还原" -> Res.string.biz_policy_cap_restore_defaults_while_gaming_or_when_disabled
    "相机使用期间暂停" -> Res.string.biz_policy_game_status_paused_while_the_camera_is_in_use
    "社交" -> Res.string.biz_apps_book_social
    "移除白名单" -> Res.string.biz_apps_book_remove_from_allowlist
    "窗口和进程组不一致" -> Res.string.biz_policy_game_status_window_and_process_group_do_not_match
    "系统维护中" -> Res.string.biz_apps_book_system_maintenance_in_progress
    "设备" -> Res.string.biz_dashboard_device
    "设置" -> Res.string.biz_liquid_dock_settings
    "请先读取当前配置。" -> Res.string.biz_studio_load_current_settings_first
    "连接" -> Res.string.biz_dashboard_connect
    "闹钟信息待确认" -> Res.string.biz_apps_book_waiting_for_alarm_details
    "高 GPU 负载" -> Res.string.biz_monitor_high_gpu_load
    else -> null
}

private fun label01(text: String): StringResource? = when (text) {
    "0 自动，或 24–240 FPS" -> Res.string.biz_policy_fas_0_for_auto_or_24_240_fps
    "上限节点只读，请核对其他调度器；本应用不会抢锁" -> Res.string.biz_kin_hardware_cap_node_is_read_only_check_other
    "使用" -> Res.string.biz_studio_prompts_use
    "保存位置" -> Res.string.biz_preferences_save_location
    "保存分类" -> Res.string.biz_policy_apps_save_category
    "保存更改" -> Res.string.biz_apps_book_save_changes
    "保存设置" -> Res.string.biz_main_activity_save_settings
    "保持不变" -> Res.string.biz_kin_studio_no_change
    "保持现状" -> Res.string.biz_studio_prompts_keep_current_setting
    "八组独立预设 · 真实频点与 AI 方向建议" -> Res.string.biz_studio_eight_independent_presets_hardware_steps_and_ai
    "其余 CPU 额外上限" -> Res.string.biz_studio_data_additional_cap_for_other_cpu_cores
    "写入并核对保存值" -> Res.string.biz_kin_advice_write_and_verify_saved_values
    "刷新失败，请重新连接" -> Res.string.biz_main_activity_refresh_failed_reconnect_to_the_module
    "只更新均衡。它是当前日用画像，守护重载后可能影响运行上限。\n保持原调度模式，实际运行仍受原上限与系统保护约束。" ->
        Res.string.biz_composite_only_balanced_will_change_it_is_the_1478
    "只更新快速。它是当前日用画像，守护重载后可能影响运行上限。\n保持原调度模式，实际运行仍受原上限与系统保护约束。" ->
        Res.string.biz_composite_only_fast_will_change_it_is_the_1529
    "只更新性能。它是当前日用画像，守护重载后可能影响运行上限。\n保持原调度模式，实际运行仍受原上限与系统保护约束。" ->
        Res.string.biz_composite_only_performance_will_change_it_is_the_1495
    "只更新省电。它是当前日用画像，守护重载后可能影响运行上限。\n保持原调度模式，实际运行仍受原上限与系统保护约束。" ->
        Res.string.biz_composite_only_power_saver_will_change_it_is_1512
    "只更新社交。它是当前日用画像，守护重载后可能影响运行上限。\n保持原调度模式，实际运行仍受原上限与系统保护约束。" ->
        Res.string.biz_composite_only_social_will_change_it_is_the_1563
    "只更新视频。它是当前日用画像，守护重载后可能影响运行上限。\n保持原调度模式，实际运行仍受原上限与系统保护约束。" ->
        Res.string.biz_composite_only_video_will_change_it_is_the_1546
    "只更新阅读。它是当前日用画像，守护重载后可能影响运行上限。\n保持原调度模式，实际运行仍受原上限与系统保护约束。" ->
        Res.string.biz_composite_only_reading_will_change_it_is_the_1580
    "只更新音乐。它是当前日用画像，守护重载后可能影响运行上限。\n保持原调度模式，实际运行仍受原上限与系统保护约束。" ->
        Res.string.biz_composite_only_music_will_change_it_is_the_1597
    "场景与核心控制" -> Res.string.biz_policy_cap_scenarios_and_core_controls
    "导出日志？" -> Res.string.biz_preferences_export_logs
    "应用偏好无法核验，暂停分配" -> Res.string.biz_policy_game_status_cannot_verify_app_preferences_allocation_paused
    "应用档位重复，请先核对场景" -> Res.string.biz_app_cap_rules_duplicate_app_profiles_check_the_app_scenario
    "归属记录暂时无法核验，暂停分配" -> Res.string.biz_policy_game_status_cannot_verify_ownership_records_allocation_paused
    "当前不处于可调的非游戏状态。" -> Res.string.biz_kin_strategy_no_adjustable_non_game_state_is_active
    "当前模块不支持新闻或音频分类" -> Res.string.biz_apps_book_this_module_does_not_support_the_news
    "当前模块未声明专属限频接口。" -> Res.string.biz_apps_book_this_module_does_not_provide_a_per
    "批量设置同一场景" -> Res.string.biz_apps_book_apply_one_scenario_to_multiple_apps
    "按实际呈现帧档选择，非屏幕刷新率。未匹配时不试降" -> Res.string.biz_policy_fas_choose_the_actual_presented_frame_rate_not
    "智能模式下暂停" -> Res.string.biz_policy_game_status_paused_in_smart_mode
    "曾调频" -> Res.string.biz_policy_fas_tuning_was_active
    "松石绿" -> Res.string.biz_preferences_green
    "深度空闲至持续高载 · 不含游戏" -> Res.string.biz_kin_studio_deep_idle_to_sustained_high_load_excludes
    "游戏 · 图形提交" -> Res.string.biz_policy_rule_pages_gaming_graphics_submission
    "游戏 · 系统调度" -> Res.string.biz_snapshot_game_system_scheduling
    "游戏 · 轻量作业" -> Res.string.biz_policy_rule_pages_gaming_light_workers
    "画像自动匹配" -> Res.string.biz_apps_book_match_profiles_automatically
    "百分比" -> Res.string.biz_frequency_page_percentage
    "相机 · 系统调度" -> Res.string.biz_snapshot_camera_system_scheduling
    "策略已切换，请刷新配置" -> Res.string.biz_beta6_game_rules_policy_changed_refresh_the_configuration
    "能耗统计" -> Res.string.biz_dashboard_energy_usage
    "覆盖所有参与游戏，不写 CPU 上限，也不暂停游戏线程" -> Res.string.biz_policy_fas_monitor_all_participating_games_without_setting_cpu
    "请刷新应用列表后重试" -> Res.string.biz_apps_book_refresh_the_app_list_and_try_again
    "请通过系统选择器选图" -> Res.string.biz_paper_store_choose_an_image_with_the_system_photo
    "读取专属设置" -> Res.string.biz_policy_rule_pages_load_custom_settings
    "读取内核能力" -> Res.string.biz_policy_widgets_load_kernel_capabilities
    "读取分类上限" -> Res.string.biz_policy_apps_load_category_caps
    "读取完整频点" -> Res.string.biz_kin_advice_load_all_frequency_steps
    "读取应用列表" -> Res.string.biz_account_panel_load_app_list
    "读取当前配置" -> Res.string.biz_studio_load_current_settings
    "读取模块信息" -> Res.string.biz_preferences_load_module_information
    "读取模块能力" -> Res.string.biz_kin_studio_load_module_capabilities
    "读取芯片预设" -> Res.string.biz_policy_cap_load_chipset_presets
    "读取设备负载" -> Res.string.biz_studio_advice_read_device_load
    "轻柔的移动距离最短，均衡适合日常切换，灵动的滑行更明显。液态玻璃可单独关闭。" ->
        Res.string.biz_preferences_gentle_has_the_shortest_travel_balanced_suits
    "非亮屏" -> Res.string.biz_policy_cap_screen_off
    "顺畅，想更省电" -> Res.string.biz_studio_prompts_already_smooth_save_more_power
    else -> null
}

private fun label02(text: String): StringResource? = when (text) {
    " 时" -> Res.string.biz_policy_global_h
    " 格" -> Res.string.biz_policy_fas_steps
    " 秒" -> Res.string.biz_apps_book_s
    "0–20000 µs，-1 跟随预设" -> Res.string.biz_composite_0_20000_s_or_1_to_use
    "一半" -> Res.string.biz_studio_prompts_half
    "上限不是实时频率。温控和系统策略都可能影响读回。" -> Res.string.biz_monitor_caps_are_not_live_frequencies_thermal_controls
    "仅动态模式可用。本局均帧目标在 Low 与专属均帧之间调整" -> Res.string.biz_policy_rule_pages_dynamic_mode_only_adjust_the_session_average
    "保存在本机" -> Res.string.biz_studio_prompts_saved_on_this_device
    "保存更改？" -> Res.string.biz_policy_save_changes
    "其他工具正在控制空闲状态" -> Res.string.biz_apps_book_another_tool_is_managing_idle_mode
    "删除" -> Res.string.biz_studio_prompts_delete
    "刷新：确认连接本机模块" -> Res.string.biz_main_activity_refresh_confirm_local_module_connection
    "加入" -> Res.string.biz_apps_book_add
    "回收间隔" -> Res.string.biz_policy_global_reclaim_interval
    "回读失败" -> Res.string.biz_app_cap_rules_readback_failed
    "图片为空" -> Res.string.biz_background_editor_empty_image
    "夜间巡检间隔" -> Res.string.biz_policy_global_nighttime_check_interval
    "实时修正" -> Res.string.biz_policy_fas_real_time_correction
    "实时监控" -> Res.string.biz_dashboard_live_monitor
    "实际未知" -> Res.string.biz_frequency_actual_value_unknown
    "导出完整日志" -> Res.string.biz_preferences_export_full_logs
    "应用偏好已变化，正在重新核验" -> Res.string.biz_policy_game_status_app_preferences_changed_verifying_again
    "开始" -> Res.string.biz_studio_advice_start
    "当前场景的两类线程均已交给系统" -> Res.string.biz_policy_game_status_the_system_manages_both_thread_roles_in
    "排除、恢复、专属双目标和动态换挡" -> Res.string.biz_policy_fas_exclusions_re_enabling_dual_targets_and_adaptive
    "搜索参与游戏" -> Res.string.biz_composite_search_participating_games
    "放弃建议" -> Res.string.biz_profile_page_discard_suggestions
    "放弃请求" -> Res.string.biz_kin_advice_discard_request
    "放弃预览" -> Res.string.biz_kin_advice_discard_preview
    "显示更多" -> Res.string.biz_account_panel_show_more
    "显示模式" -> Res.string.biz_preferences_display_mode
    "添加深睡白名单" -> Res.string.biz_apps_book_add_to_deep_sleep_allowlist
    "游戏或满血时拉回在线" -> Res.string.biz_policy_cap_bring_cores_online_for_games_or_full
    "游戏窗口或身份未确认" -> Res.string.biz_policy_game_status_game_window_or_identity_unconfirmed
    "状态、应用分类与性能画像" -> Res.string.biz_policy_smart_load_states_app_categories_and_performance_profiles
    "百分比档" -> Res.string.biz_policy_smart_percentage_mode
    "社交分类" -> Res.string.biz_composite_social_category
    "系统已关闭动画" -> Res.string.biz_preferences_system_animations_are_off
    "系统无障碍设置" -> Res.string.biz_preferences_system_accessibility_settings
    "缺少前台负载样本" -> Res.string.biz_studio_data_missing_foreground_load_sample
    "自动允许中高算力；只有一个峰值核时，峰值区不分配" -> Res.string.biz_policy_cap_auto_allows_mid_and_high_capacity_cores
    "请先启用应用分类策略。" -> Res.string.biz_kin_strategy_enable_app_category_policies_first
    "请在本页下方保存更改。" -> Res.string.biz_policy_cap_save_your_changes_at_the_bottom_of
    "请等待守护重新加载配置" -> Res.string.biz_studio_data_wait_for_the_daemon_to_reload_settings
    "读取已安装应用" -> Res.string.biz_apps_book_load_installed_apps
    "选择目标后读取本机基线。每项建议都需要预览和确认。" -> Res.string.biz_kin_studio_select_a_target_to_load_the_local
    "通知白名单已准备" -> Res.string.biz_apps_book_notification_allowlist_ready
    "需要 ta_tune_api=1 和完整、有效的六项参数。当前只读。" -> Res.string.biz_policy_cap_requires_ta_tune_api_1_and_all
    "非峰值区" -> Res.string.biz_policy_rule_pages_non_peak_cores
    "频率域已变化，请刷新模块状态后再试" -> Res.string.biz_apps_book_frequency_domains_changed_refresh_module_status_and
    "额度待确认" -> Res.string.biz_client_rules_quota_unconfirmed
    else -> null
}

private fun label03(text: String): StringResource? = when (text) {
    "传感器" -> Res.string.biz_monitor_sensors
    "保存专属设置" -> Res.string.biz_policy_rule_pages_save_custom_settings
    "保存当前目标" -> Res.string.biz_studio_prompts_save_current_goal
    "保持原档复测" -> Res.string.biz_policy_game_status_retesting_at_the_original_tier
    "保留系统限制" -> Res.string.biz_dynamic_status_keeping_system_limits
    "修改项将固定为百分比，不再跟随原动态基线。" -> Res.string.biz_kin_advice_modified_values_will_use_fixed_percentages_instead
    "关闭后使用各档的 CPU 百分比" -> Res.string.biz_policy_smart_when_off_use_cpu_percentages_for_each
    "回执不匹配" -> Res.string.biz_app_cap_rules_response_does_not_match
    "回执无效。" -> Res.string.biz_profile_page_invalid_response
    "回读不一致" -> Res.string.biz_app_cap_rules_readback_mismatch
    "固定 · 可写快照" -> Res.string.biz_composite_fixed_writable_snapshot
    "固定限频尚未就绪。" -> Res.string.biz_kin_hardware_fixed_caps_are_not_ready_yet
    "场景变化，重新采样" -> Res.string.biz_policy_game_status_scenario_changed_resampling
    "底栏滑行、内容过渡与面板动画" -> Res.string.biz_preferences_navigation_content_transitions_and_panel_animations
    "当前由其他策略接管，暂不可提交。" -> Res.string.biz_kin_hardware_another_policy_is_in_control_cannot_submit
    "按真实频点核对 CPU 和 GPU 上限，预览后提交" -> Res.string.biz_policy_smart_check_cpu_and_gpu_caps_against_hardware
    "搜索按应用偏好" -> Res.string.biz_composite_search_per_app_preferences
    "智能 · 可写快照" -> Res.string.biz_composite_smart_writable_snapshot
    "智能策略尚未就绪。" -> Res.string.biz_kin_hardware_smart_scheduling_is_not_ready_yet
    "样本不完整，请重新采样。" -> Res.string.biz_guest_quota_incomplete_sample_sample_again
    "核心布局变化，重新采样" -> Res.string.biz_policy_game_status_core_layout_changed_resampling
    "根据当前调度模式调整" -> Res.string.biz_account_panel_tune_for_the_current_scheduling_mode
    "满血" -> Res.string.biz_apps_book_full_power
    "省电" -> Res.string.biz_policy_cap_power_saver
    "线程分配" -> Res.string.biz_policy_thread_allocation
    "线程角色" -> Res.string.biz_policy_cap_thread_roles
    "请先保存或撤销本页更改。" -> Res.string.biz_policy_smart_save_or_discard_changes_on_this_page
    "请手动打开系统无障碍设置" -> Res.string.biz_preferences_open_system_accessibility_settings_manually
    "请返回应用列表重新读取。" -> Res.string.biz_apps_book_go_back_to_the_app_list_and
    "读取本机内核能力" -> Res.string.biz_policy_cap_load_kernel_capabilities
    "负载升高" -> Res.string.biz_dynamic_status_load_increasing
    "负载状态" -> Res.string.biz_kin_studio_load_state
    "跟随内置" -> Res.string.biz_kin_strategy_use_built_in_value
    "跟随模式" -> Res.string.biz_studio_data_follow_mode
    "跟随系统" -> Res.string.biz_preferences_follow_system
    "跟随预设" -> Res.string.biz_policy_use_preset
    "进入 AI 调节" -> Res.string.biz_guest_quota_open_ai_tuning
    "驱动拒绝了上次请求，未取得上限控制权" -> Res.string.biz_kin_hardware_the_driver_rejected_the_last_request_cap
    "高于均帧保护线时不试降" -> Res.string.biz_policy_fas_do_not_lower_frequency_if_this_exceeds
    "默认关闭，使用原厂设置" -> Res.string.biz_policy_global_off_by_default_uses_factory_settings
    else -> null
}

private fun label04(text: String): StringResource? = when (text) {
    "GPU 节点被锁或拒写。可以保存目标，但不代表硬件已限频。" -> Res.string.biz_frequency_page_the_gpu_node_is_locked_or_rejected
    "低负载时抑制抬频，游戏、满血和熄屏时交还系统" -> Res.string.biz_policy_cap_suppress_boosts_at_light_load_return_control
    "保存并恢复全局" -> Res.string.biz_policy_rule_pages_save_and_restore_global_settings
    "功能已关闭" -> Res.string.biz_policy_game_status_feature_off
    "加载更多" -> Res.string.biz_apps_book_load_more
    "北京时间 00:00 重置" -> Res.string.biz_guest_quota_resets_at_00_00_beijing_time
    "参与" -> Res.string.biz_policy_rule_pages_participating
    "只恢复列出的手动参数，不恢复已被清理的 AI 覆盖。" -> Res.string.biz_preferences_only_the_listed_manual_settings_will_be
    "图片不透明度" -> Res.string.biz_wallpaper_page_image_opacity
    "图片副本过大" -> Res.string.biz_paper_store_image_copy_too_large
    "实时最高频率" -> Res.string.biz_monitor_live_peak_frequency
    "已发起提交，结果未确认前请重新读取。" -> Res.string.biz_kin_advice_submission_started_reload_to_check_the_result
    "建议与可调频率域不符" -> Res.string.biz_studio_data_suggested_changes_do_not_match_adjustable_frequency
    "建议与本机参数不匹配" -> Res.string.biz_studio_data_suggestion_does_not_match_local_settings
    "开始压频" -> Res.string.biz_policy_smart_throttling_temperature
    "开机精简" -> Res.string.biz_policy_global_streamline_startup
    "当前场景未开启分配，线程由系统调度" -> Res.string.biz_policy_game_status_allocation_is_off_for_this_scenario_the
    "恢复" -> Res.string.biz_policy_rule_pages_restore
    "放弃手动选择" -> Res.string.biz_profile_page_discard_manual_selection
    "放弃本次请求" -> Res.string.biz_studio_advice_discard_this_request
    "暂停" -> Res.string.biz_studio_prompts_pause
    "最忙单核" -> Res.string.biz_policy_global_busiest_core
    "最近记录" -> Res.string.biz_preferences_recent_entries
    "最近识别" -> Res.string.biz_preferences_last_detection
    "未配置的温度以参考值显示，不改动则继续沿用内置阈值。" -> Res.string.biz_policy_smart_unset_temperatures_show_reference_values_built_in
    "根据负载与温度自动换档" -> Res.string.biz_policy_automatically_adjust_to_load_and_temperature
    "概览" -> Res.string.biz_liquid_dock_overview
    "次大核" -> Res.string.biz_app_cap_rules_big_cores
    "游戏前台时只允许优先通知" -> Res.string.biz_apps_book_allow_only_priority_notifications_while_gaming
    "熄屏放电后等待系统空闲。重要提醒可能延迟，请先用非关键闹钟验证。" -> Res.string.biz_apps_book_the_device_waits_for_system_idle_with
    "相机前台时按独立上限运行" -> Res.string.biz_apps_book_use_a_separate_cap_while_the_camera
    "示例数据，不写入设备" -> Res.string.biz_main_activity_demo_data_no_changes_to_your_device
    "策略或模块能力已改变，请刷新" -> Res.string.biz_policy_rule_pages_policy_or_module_capabilities_changed_refresh_to
    "系统未允许调整线程" -> Res.string.biz_policy_game_status_system_denied_thread_adjustments
    "系统未开启深层空闲" -> Res.string.biz_apps_book_system_deep_idle_is_off
    "系统表示不干预此类" -> Res.string.biz_policy_cap_system_leaves_this_role_unmanaged
    "设置应用分类" -> Res.string.biz_policy_apps_set_app_categories
    "设置应用场景" -> Res.string.biz_apps_book_set_app_scenario
    "请求频率过高，请稍后重试。" -> Res.string.biz_guest_quota_too_many_requests_try_again_later
    "请缩短调节目标并重新采样。" -> Res.string.biz_guest_quota_shorten_your_tuning_goal_and_sample_again
    "跟随原策略" -> Res.string.biz_app_cap_rules_use_original_policy
    "退出多选" -> Res.string.biz_apps_book_exit_selection_mode
    "适中" -> Res.string.biz_studio_prompts_moderate
    else -> null
}

private fun label05(text: String): StringResource? = when (text) {
    "主进程占整机 CPU" -> Res.string.biz_studio_data_main_process_share_of_total_cpu
    "分类向下选档。保存会一并设置这三个上限，不改中间簇和应用名单。" -> Res.string.biz_policy_apps_category_caps_round_down_to_available_steps
    "删除预设？" -> Res.string.biz_studio_prompts_delete_preset
    "加入白名单" -> Res.string.biz_apps_book_add_to_allowlist
    "图片尺寸不支持" -> Res.string.biz_background_editor_unsupported_image_dimensions
    "将替换对应参数，可能改变调度模式和已授权策略。建议先导出备份。" -> Res.string.biz_preferences_matching_settings_will_be_replaced_scheduling_mode
    "尚未核对模块写入能力。" -> Res.string.biz_kin_studio_module_write_access_not_yet_verified
    "已复查保存值，实际生效以守护读回为准。" -> Res.string.biz_profile_page_saved_values_verified_check_daemon_readback_for
    "已核对保存值，实际生效以守护回读为准。" -> Res.string.biz_studio_advice_saved_values_verified_check_daemon_readback_for
    "持续高载" -> Res.string.biz_policy_smart_sustained_high_load
    "按已保存的分簇上限调度，同时恢复已开启的游戏和线程策略。" -> Res.string.biz_policy_use_saved_per_cluster_caps_and_resume
    "按短窗 PID 反馈试降或撤回；关闭后使用长窗验证双目标" -> Res.string.biz_policy_rule_pages_use_short_window_pid_feedback_to_lower
    "无有效样本" -> Res.string.biz_policy_fas_no_valid_samples
    "无障碍服务" -> Res.string.biz_preferences_accessibility_service
    "未读取到 Kin v3 能力，旧版模块仅展示本机频表。" -> Res.string.biz_kin_hardware_kin_v3_capabilities_not_found_older_modules
    "检查连接中" -> Res.string.biz_dashboard_checking_connection
    "模块位置" -> Res.string.biz_preferences_module_location
    "模块信息" -> Res.string.biz_preferences_module_information
    "模块状态" -> Res.string.biz_monitor_module_status
    "模式未知" -> Res.string.biz_profile_page_unknown_mode
    "模糊程度" -> Res.string.biz_wallpaper_page_blur_strength
    "没有频点" -> Res.string.biz_kin_studio_no_frequency_steps
    "流畅优先" -> Res.string.biz_studio_prompts_prioritize_smoothness
    "游戏或外部接管状态未确认。" -> Res.string.biz_kin_strategy_cannot_verify_game_or_external_control_status
    "独立包不注册第二套游戏识别服务，不影响原版的授权。" -> Res.string.biz_preferences_the_standalone_package_does_not_register_a
    "生成模糊预览" -> Res.string.biz_background_editor_generating_blur_preview
    "画像保存回执不匹配。" -> Res.string.biz_profile_rules_profile_save_response_mismatch
    "目标与实际读回不同，不能视为已按指定频率生效。" -> Res.string.biz_monitor_readback_differs_from_the_target_the_requested
    "目标配置或动态基线不完整，请刷新并核对原策略。" -> Res.string.biz_kin_hardware_incomplete_target_settings_or_dynamic_baseline_refresh
    "省电优先" -> Res.string.biz_studio_prompts_prioritize_battery_life
    "省电倾向" -> Res.string.biz_monitor_power_saving_bias
    "社交 · 上限" -> Res.string.biz_composite_social_caps
    "社交 · 日用" -> Res.string.biz_composite_social_daily
    "线程高级调节" -> Res.string.biz_policy_cap_advanced_thread_settings
    "设置专属双目标" -> Res.string.biz_policy_rule_pages_set_custom_dual_targets
    "请求未保留，请返回重新采样。" -> Res.string.biz_kin_advice_request_not_retained_go_back_and_sample
    "读回值 / 硬件峰值" -> Res.string.biz_dashboard_readback_hardware_peak
    "跟随智能曲线" -> Res.string.biz_policy_smart_follow_the_smart_curve
    "连接本机模块？" -> Res.string.biz_main_activity_connect_to_the_local_module
    "鸢尾紫" -> Res.string.biz_preferences_purple
    "默认撤回日常限频，保留温控" -> Res.string.biz_policy_cap_release_everyday_caps_by_default_while_keeping
    else -> null
}

private fun label06(text: String): StringResource? = when (text) {
    "AI 调节" -> Res.string.biz_guest_quota_ai_tuning
    "一次一个目标" -> Res.string.biz_kin_studio_one_target_at_a_time
    "保存到公共下载目录" -> Res.string.biz_preferences_save_to_the_public_downloads_folder
    "保存并核对应用档位" -> Res.string.biz_apps_book_save_and_verify_app_profile
    "参与游戏" -> Res.string.biz_policy_fas_participating_games
    "参数无效" -> Res.string.biz_main_activity_invalid_parameter
    "参数预览" -> Res.string.biz_studio_settings_preview
    "垂直取景" -> Res.string.biz_wallpaper_page_vertical_position
    "安全条件未满足，请核对温电保护、六态包络、学习和分类开关。" -> Res.string.biz_kin_hardware_safety_checks_failed_check_thermal_and_battery
    "定期释放页缓存，不杀进程" -> Res.string.biz_policy_global_periodically_free_the_page_cache_without_killing
    "导入配置 · 已提交" -> Res.string.biz_composite_import_configuration_submitted
    "当前处于游戏、外部接管或无可调频率域。" -> Res.string.biz_profile_rules_a_game_or_external_controller_is_active
    "恢复全局" -> Res.string.biz_policy_rule_pages_restore_global_settings
    "恢复守护" -> Res.string.biz_preferences_resume_daemon
    "恢复温度" -> Res.string.biz_policy_smart_recovery_temperature
    "恢复跟随" -> Res.string.biz_apps_book_restore_original_policy
    "恢复默认" -> Res.string.biz_preferences_restore_defaults
    "持续高负载" -> Res.string.biz_monitor_sustained_high_load
    "无安全相邻档" -> Res.string.biz_kin_studio_no_safe_adjacent_step
    "暂不调频" -> Res.string.biz_policy_game_status_tuning_on_hold
    "暂停学习" -> Res.string.biz_studio_data_pause_learning
    "暂停守护" -> Res.string.biz_preferences_pause_daemon
    "暂无样本" -> Res.string.biz_monitor_no_samples_yet
    "本机问答不占次数。连接模块后才能读取真实配置并调节。" -> Res.string.biz_guest_quota_the_local_questionnaire_uses_no_quota_connect
    "极低电收紧" -> Res.string.biz_policy_global_extra_reduction_at_critical_battery
    "极低电阈值" -> Res.string.biz_policy_global_critical_battery_threshold
    "检测到 powerd_freqcap 正在运行，请检查是否同时接管 GPU。" -> Res.string.biz_monitor_powerd_freqcap_is_running_check_whether_it
    "模块保存值" -> Res.string.biz_composite_saved_in_module
    "模块已停用" -> Res.string.biz_main_activity_module_disabled
    "模块未连接" -> Res.string.biz_apps_book_module_not_connected
    "次大核上限" -> Res.string.biz_composite_big_core_cap
    "游戏由系统调度，不参与调节。" -> Res.string.biz_kin_hardware_games_use_system_scheduling_and_are_excluded
    "滚动时折射底栏下方的内容" -> Res.string.biz_preferences_refract_content_beneath_the_navigation_bar_when
    "移除白名单 · 已提交" -> Res.string.biz_composite_remove_from_allowlist_submitted
    "系统上限更低，等待复核" -> Res.string.biz_monitor_lower_system_cap_detected_awaiting_verification
    "缺少有效频表，可用百分比" -> Res.string.biz_frequency_page_no_valid_frequency_table_use_a_percentage
    "节点读回" -> Res.string.biz_frequency_page_node_readback
    "设置变更或不可用" -> Res.string.biz_policy_game_status_settings_changed_or_unavailable
    "请输入 0 或 5 至 240" -> Res.string.biz_policy_fas_enter_0_or_a_value_from_5
    "请返回并读取当前智能调度配置。" -> Res.string.biz_studio_prompts_go_back_and_load_the_current_smart
    "读取均衡 · 真实频点" -> Res.string.biz_composite_load_balanced_hardware_steps
    "读取失败，请刷新模块。" -> Res.string.biz_kin_advice_could_not_read_data_refresh_the_module
    "读取快速 · 真实频点" -> Res.string.biz_composite_load_fast_hardware_steps
    "读取性能 · 真实频点" -> Res.string.biz_composite_load_performance_hardware_steps
    "读取省电 · 真实频点" -> Res.string.biz_composite_load_power_saver_hardware_steps
    "读取社交 · 真实频点" -> Res.string.biz_composite_load_social_hardware_steps
    "读取视频 · 真实频点" -> Res.string.biz_composite_load_video_hardware_steps
    "读取阅读 · 真实频点" -> Res.string.biz_composite_load_reading_hardware_steps
    "读取音乐 · 真实频点" -> Res.string.biz_composite_load_music_hardware_steps
    "读回不一致，请重新读取" -> Res.string.biz_studio_advice_readback_mismatch_reload_the_data
    "调频中" -> Res.string.biz_monitor_tuning_active
    "退出安全模式" -> Res.string.biz_preferences_exit_safe_mode
    "闹钟明细不完整，仅维护名单" -> Res.string.biz_apps_book_incomplete_alarm_details_maintaining_the_allowlist_only
    else -> null
}

private fun label07(text: String): StringResource? = when (text) {
    "WiFi / 网络 / 内存调优" -> Res.string.biz_policy_global_wi_fi_network_and_memory_tuning
    "主用户已安装并启用的应用" -> Res.string.biz_policy_rule_pages_apps_installed_and_enabled_for_the_primary
    "仅观察只采集呈现帧。FAS 获得调频授权后，才暂停该游戏的线程分配。" ->
        Res.string.biz_policy_fas_observe_only_samples_presented_frames_thread_allocation
    "保存分类 · 已提交" -> Res.string.biz_composite_save_category_submitted
    "保存后核对配置，再用右上角刷新查看守护读回。具体档位受实际频表、下限和其它策略影响。" ->
        Res.string.biz_frequency_page_verify_the_saved_settings_then_tap_refresh
    "保存设置 · 已提交" -> Res.string.biz_composite_save_settings_submitted
    "全局已交还系统的角色，应用不能重新授权。全选继承会删除此包规则；扫描间隔仍用全局值。启用场景后才尝试分配，FAS 接管时暂停。" ->
        Res.string.biz_policy_rule_pages_apps_cannot_override_roles_assigned_to_system
    "内置" -> Res.string.biz_policy_smart_built_in
    "卡片不透明度" -> Res.string.biz_wallpaper_page_card_opacity
    "只新增模块内置名单中的已安装应用，不会删除或覆盖人工配置。" -> Res.string.biz_apps_book_only_installed_apps_on_the_built_in
    "只更新均衡。它是当前日用画像，守护重载后可能影响运行上限。" -> Res.string.biz_composite_only_balanced_will_change_it_is_the
    "只更新快速。它是当前日用画像，守护重载后可能影响运行上限。" -> Res.string.biz_composite_only_fast_will_change_it_is_the
    "只更新性能。它是当前日用画像，守护重载后可能影响运行上限。" -> Res.string.biz_composite_only_performance_will_change_it_is_the
    "只更新省电。它是当前日用画像，守护重载后可能影响运行上限。" -> Res.string.biz_composite_only_power_saver_will_change_it_is
    "只更新社交。它是当前日用画像，守护重载后可能影响运行上限。" -> Res.string.biz_composite_only_social_will_change_it_is_the
    "只更新视频。它是当前日用画像，守护重载后可能影响运行上限。" -> Res.string.biz_composite_only_video_will_change_it_is_the
    "只更新阅读。它是当前日用画像，守护重载后可能影响运行上限。" -> Res.string.biz_composite_only_reading_will_change_it_is_the
    "只更新音乐。它是当前日用画像，守护重载后可能影响运行上限。" -> Res.string.biz_composite_only_music_will_change_it_is_the
    "名单游戏的图形提交和轻量工作线程；FAS 接管时暂停" -> Res.string.biz_policy_cap_manage_graphics_submission_and_light_worker_threads
    "实测帧档与目标不符" -> Res.string.biz_policy_game_status_measured_frame_rate_tier_differs_from_the
    "将申请 Root，读取已安装模块的状态与配置。不会启动或重启守护。" -> Res.string.biz_main_activity_this_requests_root_access_to_read_module
    "工具" -> Res.string.biz_preferences_tools
    "当前只读，连接已安装的模块后可选择频点。" -> Res.string.biz_frequency_page_read_only_connect_to_the_installed_module
    "恢复全局？" -> Res.string.biz_policy_rule_pages_restore_global_settings_908
    "恢复守护？" -> Res.string.biz_composite_resume_daemon
    "恢复推荐值" -> Res.string.biz_policy_cap_restore_recommended_values
    "控制台不包含守护。模块安装、升级、停用和卸载均由模块管理器完成。" -> Res.string.biz_preferences_the_control_app_does_not_include_the
    "放弃未应用的背景？" -> Res.string.biz_background_editor_discard_the_unapplied_background
    "无效的应用上限" -> Res.string.biz_studio_data_invalid_app_cap
    "无效的采样目标" -> Res.string.biz_main_activity_invalid_sampling_target
    "暂停守护？" -> Res.string.biz_composite_pause_daemon
    "模块响应过长" -> Res.string.biz_studio_data_module_response_too_long
    "模块等待重启" -> Res.string.biz_module_backend_reboot_required
    "次高频簇上限" -> Res.string.biz_studio_data_second_fastest_cluster_cap
    "正在交互" -> Res.string.biz_dynamic_status_user_interaction_in_progress
    "正在保存" -> Res.string.biz_background_editor_saving
    "正在停止" -> Res.string.biz_snapshot_stopping
    "正在恢复" -> Res.string.biz_background_editor_restoring
    "没有匹配线程" -> Res.string.biz_policy_game_status_no_matching_threads
    "没有可用选项" -> Res.string.biz_sheets_no_options_available
    "没有可选应用" -> Res.string.biz_main_activity_no_apps_available
    "浅色" -> Res.string.biz_preferences_light
    "清除" -> Res.string.biz_wallpaper_page_clear
    "点游戏名设置专属目标。关闭右侧开关即排除，重新打开恢复参与；不改游戏名单、专属规则或总开关。" ->
        Res.string.biz_policy_rule_pages_tap_a_game_to_set_custom_targets
    "特殊或异常档位，请先核对场景" -> Res.string.biz_app_cap_rules_special_or_invalid_profile_check_the_app
    "省电倾向偏移" -> Res.string.biz_policy_smart_power_saving_bias_offset
    "管理游戏名单" -> Res.string.biz_policy_rule_pages_manage_game_list
    "补录" -> Res.string.biz_apps_book_add_missing_entries
    "设备采样协议不匹配" -> Res.string.biz_studio_data_device_sampling_protocol_mismatch
    "请填写 -1 至 100 的整数" -> Res.string.biz_composite_enter_an_integer_from_1_to_100
    "请输入 0 或 24 至 240" -> Res.string.biz_policy_fas_enter_0_or_a_value_from_24
    "读取 · 分类 · 新闻" -> Res.string.biz_composite_load_category_news
    "读取 · 分类 · 社交" -> Res.string.biz_composite_load_category_social
    "读取 · 分类 · 视频" -> Res.string.biz_composite_load_category_video
    "读取 · 分类 · 阅读" -> Res.string.biz_composite_load_category_reading
    "读取 · 分类 · 音频" -> Res.string.biz_composite_load_category_audio
    "调优档位" -> Res.string.biz_policy_cap_tuning_preset
    "调度模式" -> Res.string.biz_policy_scheduling_mode
    "调度状态" -> Res.string.biz_monitor_scheduling_status
    "调度策略" -> Res.string.biz_dashboard_scheduling_policy
    "调控记录" -> Res.string.biz_monitor_control_events
    "调节偏好" -> Res.string.biz_kin_studio_tuning_preference
    "调节目标" -> Res.string.biz_kin_studio_tuning_target
    "调节范围" -> Res.string.biz_studio_tuning_scope
    "调节需求" -> Res.string.biz_profile_page_tuning_requirements
    "调节预览" -> Res.string.biz_kin_advice_tuning_preview
    "调频生效" -> Res.string.biz_policy_game_status_tuning_active
    "载入后可联动调节各簇" -> Res.string.biz_policy_cap_load_to_adjust_all_clusters_together
    "退出安全模式？" -> Res.string.biz_composite_exit_safe_mode
    "配置、代次、保护条件或频表已变化，请重新读取并预览。" ->
        Res.string.biz_kin_strategy_configuration_generation_protection_or_frequency_table_changed
    "阅读" -> Res.string.biz_apps_book_reading
    "驱动读回高于目标或读回失败，请检查其他控制器" -> Res.string.biz_kin_hardware_driver_readback_failed_or_exceeded_the_target
    else -> null
}

private fun label08(text: String): StringResource? = when (text) {
    "AI 方向建议" -> Res.string.biz_profile_page_ai_tuning_suggestions
    "AI 调节额度" -> Res.string.biz_preferences_ai_tuning_quota
    "−1 自动，0 忽略历史，1000 完全采用" -> Res.string.biz_policy_smart_1_auto_0_ignore_history_1000_use
    "也可只调节一个应用" -> Res.string.biz_studio_you_can_also_tune_a_single_app
    "交权核对" -> Res.string.biz_monitor_verifying_handoff
    "仅观察" -> Res.string.biz_policy_fas_observe_only
    "分类" -> Res.string.biz_monitor_category
    "参数没有变化" -> Res.string.biz_studio_prompts_no_settings_changed
    "处理中…" -> Res.string.biz_wallpaper_page_processing
    "存在重复、未知或格式不符的配置项" -> Res.string.biz_preferences_duplicate_unknown_or_malformed_configuration_entries
    "当前值、频表或安全条件不允许恢复上次原值。" -> Res.string.biz_profile_page_current_values_frequency_table_or_safety_conditions
    "待保存" -> Res.string.biz_policy_unsaved
    "待恢复" -> Res.string.biz_monitor_restore_pending
    "待确认" -> Res.string.biz_monitor_pending_confirmation
    "恢复默认背景" -> Res.string.biz_wallpaper_page_restore_default_background
    "恢复默认配置" -> Res.string.biz_preferences_restore_default_settings
    "持续使用时发热" -> Res.string.biz_studio_prompts_heat_during_extended_use
    "按负载和温度调节。游戏调频、线程分配和内核调优暂停，设置保留。" -> Res.string.biz_policy_adjust_to_load_and_temperature_game_tuning
    "撤销更改" -> Res.string.biz_apps_book_discard_changes
    "放弃本页未保存的更改" -> Res.string.biz_policy_rule_pages_discard_unsaved_changes_on_this_page
    "无法核实线程驻留" -> Res.string.biz_policy_game_status_cannot_verify_thread_residency
    "无法核实设备能力" -> Res.string.biz_studio_data_cannot_verify_device_capabilities
    "无法核实进程身份" -> Res.string.biz_policy_game_status_cannot_verify_process_identity
    "无法确认游戏设置" -> Res.string.biz_policy_game_status_cannot_verify_game_settings
    "无法读取这张图片" -> Res.string.biz_paper_store_cannot_read_this_image
    "暂无有效样本" -> Res.string.biz_monitor_no_valid_samples_yet
    "暂无有效记录" -> Res.string.biz_preferences_no_valid_records_yet
    "暂无白名单项" -> Res.string.biz_apps_book_allowlist_is_empty
    "暂无识别结果" -> Res.string.biz_monitor_not_detected_yet
    "最多 160 字" -> Res.string.biz_kin_studio_up_to_160_characters
    "档位未变更" -> Res.string.biz_app_cap_rules_profile_unchanged
    "模块回读不完整" -> Res.string.biz_main_activity_incomplete_module_readback
    "模块安装不完整" -> Res.string.biz_module_backend_incomplete_module_installation
    "模块检查未完成" -> Res.string.biz_module_backend_module_check_incomplete
    "正在刷新…" -> Res.string.biz_main_activity_refreshing
    "正在查询…" -> Res.string.biz_client_rules_checking
    "正在核验…" -> Res.string.biz_policy_rule_pages_verifying
    "正在读取…" -> Res.string.biz_apps_book_loading
    "没有匹配的应用" -> Res.string.biz_apps_book_no_apps_found
    "没有读取到图片" -> Res.string.biz_background_editor_no_image_found
    "满血或开机保护" -> Res.string.biz_policy_game_status_full_power_or_startup_protection
    "熄屏巡检" -> Res.string.biz_apps_book_screen_off_check_interval
    "熄屏释放" -> Res.string.biz_apps_book_release_on_screen_off
    "省电 · 上限" -> Res.string.biz_composite_power_saver_caps
    "省电 · 日用" -> Res.string.biz_composite_power_saver_daily
    "视频" -> Res.string.biz_apps_book_video
    "请先撤销原百分比草稿，或关闭包络。" -> Res.string.biz_policy_smart_discard_the_percentage_draft_or_turn_off
    "读不到这张图片，请重新选择" -> Res.string.biz_background_editor_cannot_read_the_image_select_it_again
    "读取 · 状态 · 高负载" -> Res.string.biz_composite_load_state_high_load
    "读取失败，点击刷新重新连接" -> Res.string.biz_main_activity_read_failed_tap_refresh_to_reconnect
    "调节高负载" -> Res.string.biz_composite_tune_high_load
    "调速器参数" -> Res.string.biz_policy_cap_governor_settings
    "调频域峰频" -> Res.string.biz_policy_cap_peak_frequency_by_domain
    "负载较高，暂停分配" -> Res.string.biz_policy_game_status_high_load_allocation_paused
    "超大核" -> Res.string.biz_app_cap_rules_prime_cores
    "预览只读" -> Res.string.biz_apps_book_read_only_preview
    "预设名称" -> Res.string.biz_studio_prompts_preset_name
    else -> null
}

private fun label09(text: String): StringResource? = when (text) {
    "%/小时" -> Res.string.biz_policy_smart_h
    "1% Low 不能高于均帧目标，请调整后再保存。" -> Res.string.biz_policy_rule_pages_the_1_low_target_cannot_exceed_the
    "30 省电 · 60 均衡 · 100 峰值" -> Res.string.biz_policy_cap_30_power_saver_60_balanced_100_peak
    "CPU 上限" -> Res.string.biz_policy_smart_cpu_cap
    "CPU 下限" -> Res.string.biz_policy_cap_cpu_minimum
    "CPU 占用" -> Res.string.biz_monitor_cpu_usage
    "CPU 曲线" -> Res.string.biz_policy_smart_cpu_curve
    "CPU 自动" -> Res.string.biz_policy_smart_cpu_auto
    "主用户已启用且列为游戏的应用" -> Res.string.biz_policy_rule_pages_enabled_apps_listed_as_games_for_the
    "交权待确认" -> Res.string.biz_snapshot_handoff_pending_confirmation
    "充电保护" -> Res.string.biz_policy_game_status_charging_protection
    "内核能力" -> Res.string.biz_policy_cap_kernel_capabilities
    "内置目标" -> Res.string.biz_studio_prompts_built_in_goals
    "切换" -> Res.string.biz_policy_switch
    "包名无效" -> Res.string.biz_app_cap_rules_invalid_package_name
    "均衡" -> Res.string.biz_motion_balanced
    "将修改" -> Res.string.biz_kin_advice_will_change
    "建议未通过校验，没有写入设备。" -> Res.string.biz_guest_quota_the_suggestion_failed_validation_no_changes_were
    "当前模块不支持该目标或接口，请更新配套模块。" -> Res.string.biz_kin_hardware_unsupported_target_or_interface_update_the_companion
    "待机耗电" -> Res.string.biz_monitor_standby_drain
    "性能" -> Res.string.biz_policy_cap_performance
    "恢复默认背景？" -> Res.string.biz_wallpaper_page_restore_default_background_1354
    "恢复默认配置？" -> Res.string.biz_preferences_restore_default_settings_1084
    "新闻、音频需要配套模块支持，不会借用其他分类写入。" -> Res.string.biz_kin_studio_news_and_audio_require_module_support_settings
    "日常偏好" -> Res.string.biz_studio_prompts_everyday_preference
    "日常场景" -> Res.string.biz_policy_cap_everyday_use
    "日常均衡" -> Res.string.biz_studio_prompts_everyday_balance
    "日常应用" -> Res.string.biz_policy_cap_everyday_apps
    "日志来源" -> Res.string.biz_preferences_log_source
    "日用选择" -> Res.string.biz_profile_page_daily_profile_selection
    "权限状态未知" -> Res.string.biz_preferences_permission_status_unknown
    "根据亮屏会话更新偏向，不清除历史" -> Res.string.biz_policy_smart_update_bias_from_screen_on_sessions_without
    "检查并重试同一请求" -> Res.string.biz_studio_check_and_retry_the_same_request
    "模块不支持该选项" -> Res.string.biz_main_activity_option_unsupported_by_module
    "模块已确认落盘，但暂未复查到一致的画像。请等待守护重载后重新读取，不要重复提交。" -> Res.string.biz_profile_page_the_module_confirmed_the_save_but_the
    "次大核 · 上限" -> Res.string.biz_composite_big_cores_cap
    "正在交还系统" -> Res.string.biz_snapshot_returning_control_to_the_system
    "正在扫描游戏" -> Res.string.biz_policy_rule_pages_scanning_games
    "正在识别帧档" -> Res.string.biz_policy_game_status_detecting_frame_rate_tier
    "正在读取图片" -> Res.string.biz_background_editor_loading_image
    "正在读取应用" -> Res.string.biz_main_activity_loading_apps
    "没有可添加的应用" -> Res.string.biz_apps_book_no_apps_to_add
    "游戏不能直接覆盖，请先改为其他场景" -> Res.string.biz_app_cap_rules_switch_the_game_to_another_scenario_before
    "熄屏封顶中" -> Res.string.biz_snapshot_screen_off_caps_active
    "画像快照已过期，请重新读取。" -> Res.string.biz_profile_page_profile_snapshot_expired_reload_it
    "竖版图片更适合整页，横版更适合首页主卡" -> Res.string.biz_wallpaper_page_portrait_images_suit_full_pages_landscape_images
    "系统或受保护应用，不分配线程" -> Res.string.biz_policy_game_status_no_thread_allocation_for_system_or_protected
    "继承" -> Res.string.biz_policy_rule_pages_inherit
    "继续" -> Res.string.biz_apps_book_continue
    "补充需求" -> Res.string.biz_kin_studio_additional_requirements
    "设备忙碌或媒体状态不明" -> Res.string.biz_apps_book_device_busy_or_media_status_unknown
    "设置已经改变，无法撤销" -> Res.string.biz_preferences_settings_changed_cannot_undo
    "请填写 -1 至 20000 的整数" -> Res.string.biz_composite_enter_an_integer_from_1_to_20000
    "读取 · 状态 · 中度负载" -> Res.string.biz_composite_load_state_moderate_load
    "读取 · 状态 · 持续高载" -> Res.string.biz_composite_load_state_sustained_high_load
    "读取 · 状态 · 深度空闲" -> Res.string.biz_composite_load_state_deep_idle
    "读取 · 状态 · 轻度使用" -> Res.string.biz_composite_load_state_light_use
    "调节中度负载" -> Res.string.biz_composite_tune_moderate_load
    "调节持续高载" -> Res.string.biz_composite_tune_sustained_high_load
    "调节深度空闲" -> Res.string.biz_composite_tune_deep_idle
    "调节轻度使用" -> Res.string.biz_composite_tune_light_use
    "调频域未确认" -> Res.string.biz_policy_game_status_frequency_domain_unconfirmed
    "辅助调速" -> Res.string.biz_monitor_auxiliary_governor
    "阅读分类" -> Res.string.biz_composite_reading_category
    "预设不可用" -> Res.string.biz_policy_cap_preset_unavailable
    else -> null
}

private fun label10(text: String): StringResource? = when (text) {
    "Boost 读回" -> Res.string.biz_policy_cap_boost_readback
    "COUI 风格" -> Res.string.biz_style_spec_coui_style
    "仅真实频点" -> Res.string.biz_profile_page_hardware_steps_only
    "仅首页主卡" -> Res.string.biz_paper_rules_overview_card_only
    "保存或撤销后再回来选择频点" -> Res.string.biz_frequency_page_save_or_discard_changes_then_return_to
    "充电放宽中" -> Res.string.biz_dynamic_status_caps_relaxed_while_charging
    "全局目标：自动。没有专属规则时，跟随全局帧档、余量、微调和 Low。" -> Res.string.biz_composite_global_target_auto_without_custom_rules_the
    "全部" -> Res.string.biz_preferences_all
    "关闭 CPU 频阶包络后，可编辑此档的百分比。" -> Res.string.biz_policy_smart_turn_off_the_cpu_frequency_envelope_to
    "分簇上限" -> Res.string.biz_policy_cap_cluster_caps
    "分类上限" -> Res.string.biz_policy_category_caps
    "分配偏好" -> Res.string.biz_policy_cap_allocation_preferences
    "分配时机" -> Res.string.biz_policy_cap_allocation_timing
    "动态" -> Res.string.biz_policy_game_status_dynamic
    "历史权重" -> Res.string.biz_policy_smart_history_weight
    "叠加收紧，受总闸限制" -> Res.string.biz_policy_global_applied_in_addition_to_existing_reductions_subject
    "只保存角色和前台延迟，不改变日常或游戏开关、游戏名单和扫描间隔。" -> Res.string.biz_policy_rule_pages_only_thread_roles_and_foreground_delay_are
    "名单游戏仍交还系统调度。六态中的游戏档不等于接管名单游戏。" -> Res.string.biz_policy_smart_listed_games_still_use_system_scheduling_the
    "回读不完整，操作结果未知" -> Res.string.biz_main_activity_incomplete_readback_result_unknown
    "图片不可用，请换一张重试" -> Res.string.biz_background_editor_image_unavailable_choose_another_one
    "学习参数" -> Res.string.biz_policy_smart_learning_settings
    "学习速度" -> Res.string.biz_policy_smart_learning_rate
    "守护" -> Res.string.biz_preferences_daemon
    "接口不可用" -> Res.string.biz_policy_game_status_interface_unavailable
    "撤销上次配置" -> Res.string.biz_preferences_undo_last_configuration_change
    "无法确认系统空闲状态" -> Res.string.biz_apps_book_cannot_verify_system_idle_status
    "来源未确认" -> Res.string.biz_monitor_source_unconfirmed
    "模块响应有重复字段" -> Res.string.biz_studio_data_duplicate_fields_in_module_response
    "模块已停用，请刷新" -> Res.string.biz_main_activity_module_disabled_refresh_to_continue
    "模块未开放此频率域" -> Res.string.biz_profile_page_frequency_domain_unavailable_in_this_module
    "模式已改变，请刷新" -> Res.string.biz_studio_advice_mode_changed_refresh_to_continue
    "正在读取模块…" -> Res.string.biz_main_activity_loading_module
    "此设置不可用" -> Res.string.biz_policy_setting_unavailable
    "没有可用的预设信息" -> Res.string.biz_policy_widgets_no_preset_data_available
    "没有可用的频率域。" -> Res.string.biz_kin_strategy_no_available_frequency_domains
    "没有可编辑的频率域" -> Res.string.biz_cap_math_no_editable_frequency_domains
    "没有合适的目标频点" -> Res.string.biz_dynamic_status_no_suitable_frequency_step
    "没有安全的核心组合" -> Res.string.biz_policy_game_status_no_safe_core_combination
    "没有待提交的建议。" -> Res.string.biz_kin_advice_no_pending_suggestions
    "没有符合条件的应用" -> Res.string.biz_account_panel_no_matching_apps
    "消息" -> Res.string.biz_apps_book_messaging
    "熄屏保持封顶" -> Res.string.biz_policy_cap_keep_caps_with_the_screen_off
    "画像、配置指纹或安全信息无效。" -> Res.string.biz_profile_rules_invalid_profile_configuration_fingerprint_or_safety_data
    "省电偏向、学习速度" -> Res.string.biz_policy_smart_power_saving_bias_and_learning_rate
    "补录白名单" -> Res.string.biz_apps_book_complete_allowlist
    "规则数量异常" -> Res.string.biz_beta6_game_rules_unexpected_rule_count
    "视频分类" -> Res.string.biz_composite_video_category
    "设置应用场景 · 已提交" -> Res.string.biz_composite_set_app_scenario_submitted
    "详细日志" -> Res.string.biz_preferences_verbose_logging
    "请先在原策略页保存或撤销该目标的草稿。" -> Res.string.biz_kin_studio_save_or_discard_the_draft_for_this
    "请先确认限频守护正在运行，并保持亮屏。" -> Res.string.biz_studio_make_sure_the_frequency_daemon_is_running
    "调度信息不可用" -> Res.string.biz_policy_game_status_scheduling_data_unavailable
    "调节值超出范围" -> Res.string.biz_policy_cap_tuning_value_out_of_range
    "超大核上限" -> Res.string.biz_composite_prime_core_cap
    "超大核离线" -> Res.string.biz_policy_cap_take_prime_cores_offline
    "辅助调速器" -> Res.string.biz_policy_global_auxiliary_governor
    "采样中" -> Res.string.biz_policy_game_status_sampling
    "需开启六态包络和学习" -> Res.string.biz_studio_data_enable_the_six_state_envelope_and_learning
    "预览本机更改" -> Res.string.biz_kin_studio_preview_local_changes
    "预览版未启用" -> Res.string.biz_preferences_not_enabled_in_preview
    "预览问答结果" -> Res.string.biz_studio_prompts_preview_questionnaire_results
    else -> null
}

private fun label11(text: String): StringResource? = when (text) {
    "BIG · 超大核" -> Res.string.biz_studio_data_big_prime_cores
    "CPU 频阶包络" -> Res.string.biz_policy_smart_cpu_frequency_envelope
    "今日 3 次免登录建议已用完。明天可继续使用，本机问答不消耗额度。" -> Res.string.biz_studio_all_3_guest_suggestions_for_today_are
    "保存回执不匹配，请重新读取。" -> Res.string.biz_kin_strategy_save_response_mismatch_reload_the_data
    "停调试与遥测服务，减少后台扫描" -> Res.string.biz_policy_global_stop_debugging_and_telemetry_services_to_reduce
    "充电时也省电" -> Res.string.biz_policy_smart_save_power_while_charging
    "内容无法解析" -> Res.string.biz_main_activity_cannot_parse_content
    "内核参数调优" -> Res.string.biz_policy_kernel_tuning
    "切换深睡" -> Res.string.biz_apps_book_toggle_deep_sleep
    "加入白名单 · 已提交" -> Res.string.biz_composite_add_to_allowlist_submitted
    "参与 · 专属设置" -> Res.string.biz_composite_participating_custom_settings
    "均帧目标" -> Res.string.biz_policy_rule_pages_average_fps_target
    "大核上限" -> Res.string.biz_studio_data_prime_core_cap
    "学习置信度" -> Res.string.biz_monitor_learning_confidence
    "安装" -> Res.string.biz_preferences_installation
    "安静时按各簇余量试降，触屏通知即撤回。视频最多中档，辅助调速器优先。" -> Res.string.biz_policy_cap_when_idle_try_lowering_caps_based_on
    "帧率余量" -> Res.string.biz_policy_fas_frame_rate_margin
    "建议格式或可调轴不匹配，没有写入。" -> Res.string.biz_kin_advice_invalid_suggestion_format_or_mismatched_tuning_axes
    "性能强度" -> Res.string.biz_policy_cap_performance_level
    "性能画像" -> Res.string.biz_frequency_page_performance_profiles
    "执行超时" -> Res.string.biz_root_shell_operation_timed_out
    "指令无效" -> Res.string.biz_main_activity_invalid_command
    "撤销上次设置？" -> Res.string.biz_preferences_undo_last_settings_change
    "无法打开系统图片选择器" -> Res.string.biz_background_editor_cannot_open_the_system_photo_picker
    "日用额外上限" -> Res.string.biz_profile_page_additional_daily_caps
    "最近已确认系统深度空闲" -> Res.string.biz_apps_book_system_deep_idle_recently_confirmed
    "查看参数预览" -> Res.string.biz_studio_preview_settings
    "查看状态原文" -> Res.string.biz_monitor_view_raw_status
    "查看示例界面" -> Res.string.biz_dashboard_view_demo
    "查看调节预览" -> Res.string.biz_kin_studio_view_tuning_preview
    "正在核对专属设置" -> Res.string.biz_policy_game_status_checking_game_specific_settings
    "正在评估前台需求" -> Res.string.biz_monitor_assessing_foreground_demand
    "正在请求调节建议" -> Res.string.biz_main_activity_requesting_tuning_suggestions
    "正在读取应用偏好" -> Res.string.biz_policy_rule_pages_loading_app_preferences
    "正在读取应用场景" -> Res.string.biz_composite_loading_app_scenarios
    "正在读取深睡状态" -> Res.string.biz_composite_loading_deep_sleep_status
    "没有可安全降低的频率" -> Res.string.biz_policy_game_status_no_safe_lower_frequency
    "清除背景副本" -> Res.string.biz_wallpaper_page_clear_background_copy
    "温度" -> Res.string.biz_studio_data_temperature
    "继承全局" -> Res.string.biz_policy_rule_pages_use_global_settings
    "补录内置名单" -> Res.string.biz_apps_book_add_missing_built_in_entries
    "设置读回不一致，请刷新核对" -> Res.string.biz_main_activity_settings_readback_mismatch_refresh_to_verify
    "负载上限、学习、温度阈值" -> Res.string.biz_policy_load_based_caps_learning_and_temperature_thresholds
    "负载或压力不满足分配条件" -> Res.string.biz_policy_game_status_load_or_pressure_unsuitable_for_allocation
    "超大核最低频" -> Res.string.biz_policy_cap_prime_cores_at_minimum_frequency
    "辅助前台识别" -> Res.string.biz_preferences_assist_foreground_detection
    "采样方式" -> Res.string.biz_policy_global_sampling_method
    "采样超时" -> Res.string.biz_policy_game_status_sampling_timed_out
    "需要配套的 AI 模块" -> Res.string.biz_studio_data_companion_ai_module_required
    else -> null
}

private fun label12(text: String): StringResource? = when (text) {
    "GPU上限" -> Res.string.biz_composite_gpu_cap
    "仅发送当前目标" -> Res.string.biz_kin_advice_send_only_the_current_target
    "使用当前策略对应的分类基线" -> Res.string.biz_policy_apps_use_category_baselines_for_the_current_policy
    "全局上限" -> Res.string.biz_frequency_page_global_caps
    "全局帧档" -> Res.string.biz_policy_fas_global_frame_rate
    "全局配置" -> Res.string.biz_policy_global_settings
    "全部应用" -> Res.string.biz_apps_book_all_apps
    "动态封顶" -> Res.string.biz_monitor_dynamic_caps
    "动态调频" -> Res.string.biz_policy_rule_pages_dynamic_frequency_tuning
    "动效强度" -> Res.string.biz_preferences_animation_intensity
    "历史经验占比" -> Res.string.biz_studio_prompts_history_weight
    "发送至 Kin 策略接口：学习偏好、整机负载与当前目标值。另附安装随机标识计额，不发包名和配置指纹。建议不会自动写入。" ->
        Res.string.biz_kin_advice_learning_preferences_device_load_and_current_target
    "只读" -> Res.string.biz_apps_book_read_only
    "回执或读回不一致，请重新读取" -> Res.string.biz_beta6_game_rules_response_or_readback_mismatch_reload_the_data
    "图片太大，请换一张较小的图片" -> Res.string.biz_background_editor_image_too_large_choose_a_smaller_one
    "守护回读" -> Res.string.biz_policy_cap_daemon_readback
    "守护管理" -> Res.string.biz_dashboard_daemon_management
    "帧档待确认" -> Res.string.biz_policy_game_status_frame_rate_tier_unconfirmed
    "帧率不稳定" -> Res.string.biz_policy_game_status_unstable_frame_rate
    "当前保存值或频表与上次提交不一致，请核对后再操作。" -> Res.string.biz_profile_page_saved_values_or_frequency_table_differ_from
    "恢复守护 · 已提交" -> Res.string.biz_composite_resume_daemon_submitted
    "恢复默认 · 已提交" -> Res.string.biz_composite_restore_defaults_submitted
    "效果预览" -> Res.string.biz_wallpaper_page_preview
    "无法核实前台 CPU 组" -> Res.string.biz_policy_game_status_cannot_verify_the_foreground_cpu_group
    "暂停守护 · 已提交" -> Res.string.biz_composite_pause_daemon_submitted
    "有些热" -> Res.string.biz_studio_prompts_slightly_warm
    "未知" -> Res.string.biz_apps_book_unknown
    "未读取到应用，请在系统设置中检查本应用获取应用列表的权限，然后刷新。" -> Res.string.biz_apps_book_no_apps_found_check_app_list_access
    "查看待发送数据" -> Res.string.biz_kin_studio_review_data_to_send
    "模块已停用，未调用后端" -> Res.string.biz_preferences_module_disabled_backend_not_called
    "模式尚未载入，请刷新。" -> Res.string.biz_frequency_page_mode_not_loaded_yet_refresh_to_continue
    "正值收紧，负值放宽" -> Res.string.biz_policy_fas_positive_values_tighten_the_target_negative_values
    "正在检查模块连接…" -> Res.string.biz_dashboard_checking_module_connection
    "正在读取已安装应用" -> Res.string.biz_apps_book_loading_installed_apps
    "正在读取桌面应用…" -> Res.string.biz_apps_book_loading_launcher_apps
    "缺少游戏？在应用页设置游戏场景后重扫" -> Res.string.biz_policy_rule_pages_missing_a_game_set_its_scenario_to
    "自动" -> Res.string.biz_policy_fas_auto
    "辅助调速器优先" -> Res.string.biz_dynamic_status_auxiliary_governor_takes_priority
    "退出安全模式 · 已提交" -> Res.string.biz_composite_exit_safe_mode_submitted
    "部分生效" -> Res.string.biz_policy_game_status_partially_applied
    "阅读 · 上限" -> Res.string.biz_composite_reading_caps
    "阅读 · 日用" -> Res.string.biz_composite_reading_daily
    else -> null
}

private fun label13(text: String): StringResource? = when (text) {
    "CPU 实时最高频率" -> Res.string.biz_dashboard_peak_cpu_frequency
    "CPU 排队压力较高" -> Res.string.biz_dynamic_status_high_cpu_queue_pressure
    "FAS 待复核" -> Res.string.biz_monitor_fas_pending_verification
    "FAS 调频中" -> Res.string.biz_monitor_fas_tuning_active
    "GPU 上限" -> Res.string.biz_policy_smart_gpu_cap
    "GPU 占用" -> Res.string.biz_monitor_gpu_usage
    "两种状态各需至少 10 分钟有效放电。网络和后台负载不同，差值不代表模块净节电量。" -> Res.string.biz_monitor_each_state_requires_at_least_10_minutes
    "仅排查问题时开启" -> Res.string.biz_preferences_enable_only_for_troubleshooting
    "仅更新此分类，其他分类和应用名单不变。实际运行上限仍受温控、供电与系统策略限制。" ->
        Res.string.biz_composite_only_this_category_will_change_other_categories
    "允许守护使用本机窗口提示" -> Res.string.biz_preferences_allow_the_daemon_to_use_local_window
    "全局：系统" -> Res.string.biz_composite_global_system
    "全局：自动" -> Res.string.biz_composite_global_auto
    "内核参数动态调优" -> Res.string.biz_policy_cap_dynamic_kernel_tuning
    "分类 · 新闻" -> Res.string.biz_composite_category_news
    "分类 · 社交" -> Res.string.biz_composite_category_social
    "分类 · 视频" -> Res.string.biz_composite_category_video
    "分类 · 阅读" -> Res.string.biz_composite_category_reading
    "分类 · 音频" -> Res.string.biz_composite_category_audio
    "动态待复核" -> Res.string.biz_monitor_dynamic_caps_pending_verification
    "大核额外上限" -> Res.string.biz_studio_data_additional_prime_core_cap
    "守护与配置" -> Res.string.biz_preferences_daemon_and_configuration
    "守护未运行" -> Res.string.biz_monitor_daemon_not_running
    "安全模式" -> Res.string.biz_snapshot_safe_mode
    "实际可用上限，不是瞬时运行频率" -> Res.string.biz_frequency_page_effective_ceiling_not_the_instantaneous_clock_speed
    "对已选应用一次写入，最多分批 300 个" -> Res.string.biz_apps_book_apply_to_the_selected_apps_in_batches
    "当前模块未提供完整的按应用偏好接口，请更新配套模块。" -> Res.string.biz_policy_rule_pages_incomplete_per_app_preference_support_update_the
    "必须低于低电阈值" -> Res.string.biz_policy_global_must_be_lower_than_the_low_battery
    "快速" -> Res.string.biz_profile_rules_fast
    "恢复均衡原值 · 预览" -> Res.string.biz_composite_restore_balanced_preview
    "恢复快速原值 · 预览" -> Res.string.biz_composite_restore_fast_preview
    "恢复性能原值 · 预览" -> Res.string.biz_composite_restore_performance_preview
    "恢复省电原值 · 预览" -> Res.string.biz_composite_restore_power_saver_preview
    "恢复社交原值 · 预览" -> Res.string.biz_composite_restore_social_preview
    "恢复视频原值 · 预览" -> Res.string.biz_composite_restore_video_preview
    "恢复阅读原值 · 预览" -> Res.string.biz_composite_restore_reading_preview
    "恢复音乐原值 · 预览" -> Res.string.biz_composite_restore_music_preview
    "手动" -> Res.string.biz_policy_cap_manual
    "按百分比" -> Res.string.biz_policy_smart_by_percentage
    "按簇试降" -> Res.string.biz_monitor_per_cluster_reduction_trials
    "按需读取" -> Res.string.biz_apps_book_load_on_demand
    "无需登录 · 整机与单应用" -> Res.string.biz_preferences_no_sign_in_required_device_wide_and
    "服务未接受 v3 策略，请核对服务版本和调节目标。仍可本机调节。" -> Res.string.biz_guest_quota_the_service_rejected_the_v3_policy_check
    "未开启" -> Res.string.biz_dynamic_status_not_enabled
    "未授权" -> Res.string.biz_preferences_not_authorized
    "未提供" -> Res.string.biz_policy_fas_unavailable
    "未映射" -> Res.string.biz_kin_hardware_unmapped
    "未生效" -> Res.string.biz_monitor_inactive
    "未确认" -> Res.string.biz_frequency_unconfirmed
    "未设置" -> Res.string.biz_apps_book_not_set
    "未读取" -> Res.string.biz_policy_cap_not_loaded
    "未调频" -> Res.string.biz_policy_fas_no_tuning_applied
    "未运行" -> Res.string.biz_frequency_not_running
    "未连接" -> Res.string.biz_main_activity_not_connected
    "查看待发送的数据" -> Res.string.biz_studio_view_pending_request_data
    "查看本机内核回读" -> Res.string.biz_policy_cap_view_kernel_readback
    "模块配置 · 松手后写入" -> Res.string.biz_apps_book_module_settings_release_to_save
    "正在处理背景，请稍候" -> Res.string.biz_background_editor_processing_background_please_wait
    "没有匹配项，请清除筛选。" -> Res.string.biz_policy_rule_pages_no_matches_clear_the_filter
    "温控保护" -> Res.string.biz_policy_game_status_thermal_protection
    "状态与分类需智能模式，固定上限请用下方整机调节" -> Res.string.biz_studio_states_and_categories_require_smart_mode_for
    "禁止 GPU Boost" -> Res.string.biz_policy_cap_disable_gpu_boost
    "等待确认" -> Res.string.biz_policy_game_status_awaiting_confirmation
    "等待读回" -> Res.string.biz_frequency_awaiting_readback
    "等比铺满" -> Res.string.biz_wallpaper_page_fill_without_stretching
    "簇 0 升频" -> Res.string.biz_composite_cluster_0_ramp_up_delay
    "簇 0 降频" -> Res.string.biz_composite_cluster_0_ramp_down_delay
    "簇 1 升频" -> Res.string.biz_composite_cluster_1_ramp_up_delay
    "簇 1 降频" -> Res.string.biz_composite_cluster_1_ramp_down_delay
    "簇 2 升频" -> Res.string.biz_composite_cluster_2_ramp_up_delay
    "簇 2 降频" -> Res.string.biz_composite_cluster_2_ramp_down_delay
    "簇 3 升频" -> Res.string.biz_composite_cluster_3_ramp_up_delay
    "簇 3 降频" -> Res.string.biz_composite_cluster_3_ramp_down_delay
    "自定义" -> Res.string.biz_apps_book_custom
    "视频 · 上限" -> Res.string.biz_composite_video_caps
    "视频 · 日用" -> Res.string.biz_composite_video_daily
    "超大核 · 上限" -> Res.string.biz_composite_prime_cores_cap
    "选择画像" -> Res.string.biz_profile_page_select_profile
    "选择频点" -> Res.string.biz_frequency_page_select_frequency
    "采样整机负载" -> Res.string.biz_studio_sample_device_load
    "采样目标应用" -> Res.string.biz_studio_sample_target_app
    "采集整机负载" -> Res.string.biz_kin_advice_sample_device_load
    else -> null
}

private fun label14(text: String): StringResource? = when (text) {
    "CPU 压力高或不可读" -> Res.string.biz_policy_game_status_cpu_pressure_high_or_unavailable
    "CPU 最低频点未确认" -> Res.string.biz_kin_hardware_minimum_cpu_frequency_unconfirmed
    "FAS 帧感调频" -> Res.string.biz_monitor_fas_frame_aware_tuning
    "FAS 等待恢复" -> Res.string.biz_snapshot_fas_restore_pending
    "上次游戏" -> Res.string.biz_policy_fas_last_game
    "上限回读" -> Res.string.biz_policy_cap_cap_readback
    "上限明细" -> Res.string.biz_dashboard_cap_details
    "下一页" -> Res.string.biz_apps_book_next_page
    "仅固定限频模式可用" -> Res.string.biz_policy_game_status_available_only_with_fixed_caps
    "今日额度" -> Res.string.biz_guest_quota_daily_quota
    "全局高级调节" -> Res.string.biz_policy_cap_advanced_global_settings
    "全局：中间区" -> Res.string.biz_composite_global_mid_tier_cores
    "全局：峰值区" -> Res.string.biz_composite_global_peak_cores
    "全局：未确认" -> Res.string.biz_composite_global_unconfirmed
    "切回跟随原策略" -> Res.string.biz_profile_page_revert_to_original_policy
    "动态封顶中档" -> Res.string.biz_snapshot_dynamic_caps_medium
    "受温度、电量或负载限制，本次只能降低画像上限。" -> Res.string.biz_profile_page_temperature_battery_or_load_permits_lowering_profile
    "只读预览" -> Res.string.biz_dashboard_read_only_preview
    "均衡 · 上限" -> Res.string.biz_composite_balanced_caps
    "均衡 · 日用" -> Res.string.biz_composite_balanced_daily
    "完成" -> Res.string.biz_studio_prompts_done
    "当前模块没有完整的 FAS 4 接口，请更新配套模块。" -> Res.string.biz_policy_rule_pages_incomplete_fas_4_support_update_the_companion
    "性能 · 上限" -> Res.string.biz_composite_performance_caps
    "性能 · 日用" -> Res.string.biz_composite_performance_daily
    "按场景筛选" -> Res.string.biz_apps_book_filter_by_scenario
    "按应用偏好" -> Res.string.biz_policy_cap_per_app_preferences
    "按角色选择" -> Res.string.biz_policy_rule_pages_choose_by_role
    "日常 · 维护线程" -> Res.string.biz_policy_rule_pages_everyday_maintenance
    "日常 · 读写线程" -> Res.string.biz_policy_rule_pages_everyday_i_o
    "日用选择 · 预览" -> Res.string.biz_composite_daily_profile_selection_preview
    "未知分类" -> Res.string.biz_policy_apps_unknown_category
    "极低电阈值必须小于低电阈值" -> Res.string.biz_policy_global_the_critical_battery_threshold_must_be_lower
    "查看建议与频点预览" -> Res.string.biz_profile_page_view_suggestions_and_frequency_preview
    "检测到 powerd_freqcap 也在运行。多控制器可能相互覆盖，本应用不会自动停用它。" ->
        Res.string.biz_frequency_page_powerd_freqcap_is_also_running_controllers_may
    "检测到多个应用，等待前台稳定" -> Res.string.biz_policy_game_status_multiple_apps_detected_waiting_for_the_foreground
    "模块响应不完整，请检查版本" -> Res.string.biz_main_activity_incomplete_module_response_check_the_version
    "模块状态已变化，请返回刷新" -> Res.string.biz_apps_book_module_status_changed_go_back_and_refresh
    "温度与负载" -> Res.string.biz_policy_smart_temperature_and_load
    "看门狗" -> Res.string.biz_preferences_watchdog
    "背景" -> Res.string.biz_preferences_background
    "自动换挡" -> Res.string.biz_policy_rule_pages_automatic_tier_switching
    "自定义…" -> Res.string.biz_policy_fas_custom
    "被中断" -> Res.string.biz_root_shell_interrupted
    "超大核以外各簇共用" -> Res.string.biz_policy_smart_shared_by_all_clusters_except_prime_cores
    "采样并核对请求" -> Res.string.biz_kin_studio_sample_and_review_request
    "采样线程负载中" -> Res.string.biz_policy_game_status_sampling_thread_load
    "采集当前负载？" -> Res.string.biz_studio_advice_sample_current_load
    else -> null
}

private fun label15(text: String): StringResource? = when (text) {
    "CPU / GPU 上限" -> Res.string.biz_dashboard_cpu_gpu_caps
    "CPU 频点缺失或不完整" -> Res.string.biz_kin_hardware_cpu_frequency_steps_missing_or_incomplete
    "GPU · 上限" -> Res.string.biz_composite_gpu_cap_1413
    "GPU 额外上限" -> Res.string.biz_studio_data_additional_gpu_cap
    "不限" -> Res.string.biz_policy_apps_unlimited
    "中核" -> Res.string.biz_app_cap_rules_mid_cores
    "中档" -> Res.string.biz_dynamic_status_medium_level
    "云端仅给出方向，不合并手动选项。先在本机采样，核对后再发送。" -> Res.string.biz_kin_studio_cloud_suggestions_do_not_include_manual_edits
    "仅从已安装应用中选择" -> Res.string.biz_apps_book_choose_from_installed_apps_only
    "全局：低算力区" -> Res.string.biz_composite_global_low_capacity_cores
    "全局：非峰值区" -> Res.string.biz_composite_global_non_peak_cores
    "分类上限只会进一步限制当前策略。GPU 为 0 表示不额外限制，不是 0 MHz。" -> Res.string.biz_kin_studio_category_caps_can_only_tighten_the_current
    "切换到固定限频？" -> Res.string.biz_composite_switch_to_fixed_caps
    "切换到智能调度？" -> Res.string.biz_composite_switch_to_smart_scheduling
    "动态封顶静置档" -> Res.string.biz_snapshot_dynamic_caps_idle
    "双目标" -> Res.string.biz_policy_game_status_dual_targets
    "恢复温度应低于开始压频温度" -> Res.string.biz_policy_smart_recovery_temperature_must_be_below_the_throttling
    "手动档位" -> Res.string.biz_apps_book_manual_profiles
    "按原请求重试" -> Res.string.biz_kin_advice_retry_original_request
    "未安装模块" -> Res.string.biz_module_backend_module_not_installed
    "未确认接管" -> Res.string.biz_monitor_control_unconfirmed
    "未确认模式" -> Res.string.biz_studio_mode_unconfirmed
    "查看白名单与休眠设置" -> Res.string.biz_apps_book_view_the_allowlist_and_sleep_settings
    "模块未提供完整的应用偏好接口" -> Res.string.biz_policy_cap_incomplete_per_app_preference_support_in_this
    "模块未确认 GPU 控制通道" -> Res.string.biz_kin_hardware_gpu_control_channel_unconfirmed_by_the_module
    "此应用有专用档，不覆盖" -> Res.string.biz_studio_data_this_app_has_a_dedicated_profile_and
    "画像保存值、频表或日用选择与预览不一致。" -> Res.string.biz_profile_rules_saved_profile_frequency_table_or_daily_selection
    "等待回读复核" -> Res.string.biz_policy_game_status_awaiting_readback_verification
    "等待回读确认" -> Res.string.biz_dynamic_status_waiting_for_readback_confirmation
    "等待守护上报" -> Res.string.biz_snapshot_waiting_for_daemon_report
    "等待守护确认" -> Res.string.biz_dynamic_status_waiting_for_daemon_confirmation
    "等待有效采样" -> Res.string.biz_dashboard_waiting_for_samples
    "等待线程恢复" -> Res.string.biz_policy_game_status_waiting_for_threads_to_be_restored
    "等待负载稳定" -> Res.string.biz_dynamic_status_waiting_for_load_to_stabilize
    "等权保守预算" -> Res.string.biz_monitor_conservative_equal_weight_budget
    "箭头后是向下选档的预览；当前上限是系统上次读回，不代表此应用已生效。普通修改保留原分类和未显示的档位。恢复跟随后保存会撤回全部五档。" ->
        Res.string.biz_apps_book_the_arrow_shows_the_nearest_available_step
    "缺少有效的配置指纹或学习代次，请升级模块。" -> Res.string.biz_kin_strategy_missing_or_invalid_configuration_fingerprint_or_learning
    "自定义目标" -> Res.string.biz_studio_prompts_custom_goal
    "自定义背景" -> Res.string.biz_background_editor_custom_background
    "调度模式未确认，请刷新。" -> Res.string.biz_kin_hardware_scheduling_mode_unconfirmed_refresh_to_check
    "选择应用分类" -> Res.string.biz_kin_studio_select_an_app_category
    "选择本机图片" -> Res.string.biz_wallpaper_page_choose_an_image_on_this_device
    "选择编辑对象" -> Res.string.biz_profile_page_select_a_profile_to_edit
    "配置" -> Res.string.biz_preferences_configuration
    "重启" -> Res.string.biz_preferences_restart
    "预览无效，请重新采样。" -> Res.string.biz_studio_advice_invalid_preview_sample_again
    else -> null
}

private fun label16(text: String): StringResource? = when (text) {
    "AI 建议 · 均衡 · 预览" -> Res.string.biz_composite_ai_suggestions_balanced_preview
    "AI 建议 · 快速 · 预览" -> Res.string.biz_composite_ai_suggestions_fast_preview
    "AI 建议 · 性能 · 预览" -> Res.string.biz_composite_ai_suggestions_performance_preview
    "AI 建议 · 省电 · 预览" -> Res.string.biz_composite_ai_suggestions_power_saver_preview
    "AI 建议 · 社交 · 预览" -> Res.string.biz_composite_ai_suggestions_social_preview
    "AI 建议 · 视频 · 预览" -> Res.string.biz_composite_ai_suggestions_video_preview
    "AI 建议 · 阅读 · 预览" -> Res.string.biz_composite_ai_suggestions_reading_preview
    "AI 建议 · 音乐 · 预览" -> Res.string.biz_composite_ai_suggestions_music_preview
    "BIG · 超大核 · 上限" -> Res.string.biz_composite_big_prime_cores_cap
    "CPU 读回未确认或已过期" -> Res.string.biz_kin_hardware_cpu_readback_unconfirmed_or_stale
    "FAS 全局高级调节" -> Res.string.biz_policy_fas_advanced_global_fas_settings
    "不写入" -> Res.string.biz_kin_advice_no_write
    "不采用" -> Res.string.biz_studio_prompts_none
    "中负载" -> Res.string.biz_monitor_moderate_load
    "中间区" -> Res.string.biz_policy_rule_pages_mid_tier_cores
    "仅在模块正常连接时可用" -> Res.string.biz_main_activity_requires_an_active_module_connection
    "仅预览，不调整设备线程" -> Res.string.biz_policy_cap_preview_only_device_threads_will_not_change
    "免登录" -> Res.string.biz_guest_quota_guest_access
    "内容过长或含不可用字符" -> Res.string.biz_kin_studio_text_is_too_long_or_contains_unsupported
    "原策略页有未保存的草稿，请先处理。" -> Res.string.biz_kin_advice_save_or_discard_the_draft_on_the
    "只采集呈现帧" -> Res.string.biz_policy_game_status_sampling_presented_frames_only
    "完整请求" -> Res.string.biz_kin_advice_full_request
    "已提交但保存值或模式未确认，请刷新并重新读取，不要重复提交。" -> Res.string.biz_kin_advice_submitted_but_saved_values_or_mode_could
    "微信" -> Res.string.biz_preferences_wechat
    "未找到浏览器" -> Res.string.biz_preferences_no_browser_found
    "未知应用档位" -> Res.string.biz_studio_data_unknown_app_profile
    "未知负载档位" -> Res.string.biz_policy_smart_unknown_load_state
    "本机应用" -> Res.string.biz_apps_book_apps_on_this_device
    "本机快照" -> Res.string.biz_studio_local_snapshot
    "本机用量" -> Res.string.biz_guest_quota_usage_on_this_device
    "本机调节" -> Res.string.biz_kin_studio_local_tuning
    "本机配置" -> Res.string.biz_studio_local_configuration
    "本机问答" -> Res.string.biz_studio_prompts_local_questionnaire
    "本机频表" -> Res.string.biz_profile_page_device_frequency_table
    "本次样本" -> Res.string.biz_studio_advice_current_sample
    "本次运行" -> Res.string.biz_monitor_this_session
    "模块保存值 · 守护载入：均衡" -> Res.string.biz_composite_saved_in_module_loaded_by_daemon_balanced
    "模块保存值 · 守护载入：快速" -> Res.string.biz_composite_saved_in_module_loaded_by_daemon_fast
    "模块保存值 · 守护载入：性能" -> Res.string.biz_composite_saved_in_module_loaded_by_daemon_performance
    "模块保存值 · 守护载入：省电" -> Res.string.biz_composite_saved_in_module_loaded_by_daemon_power
    "模块保存值 · 守护载入：社交" -> Res.string.biz_composite_saved_in_module_loaded_by_daemon_social
    "模块保存值 · 守护载入：视频" -> Res.string.biz_composite_saved_in_module_loaded_by_daemon_video
    "模块保存值 · 守护载入：阅读" -> Res.string.biz_composite_saved_in_module_loaded_by_daemon_reading
    "模块保存值 · 守护载入：音乐" -> Res.string.biz_composite_saved_in_module_loaded_by_daemon_music
    "模式已变化，请返回策略页刷新。" -> Res.string.biz_kin_advice_mode_changed_return_to_policies_and_refresh
    "正在提交，请等待核对结果。" -> Res.string.biz_profile_page_submitting_wait_for_verification
    "没有符合频表和安全条件的更改。" -> Res.string.biz_profile_rules_no_changes_meet_frequency_table_and_safety
    "清除应用内的背景副本？" -> Res.string.biz_wallpaper_page_clear_the_background_copy_in_this_app
    "界面动效" -> Res.string.biz_preferences_interface_animations
    "界面风格" -> Res.string.biz_preferences_interface_style
    "硬件峰值" -> Res.string.biz_monitor_hardware_peak
    "硬件能力" -> Res.string.biz_kin_studio_hardware_capabilities
    "确定" -> Res.string.biz_sheets_ok
    "确认" -> Res.string.biz_sheets_confirm
    "补录白名单 · 已提交" -> Res.string.biz_composite_complete_allowlist_submitted
    "这会重置手动策略、分应用档位、分类和深睡名单，并清除 AI 覆盖等记录，不能撤销。不会自动解除暂停或安全模式。" ->
        Res.string.biz_preferences_this_resets_manual_policies_app_profiles_categories
    "选择省电或均衡" -> Res.string.biz_policy_cap_choose_power_saver_or_balanced
    "选择非游戏状态" -> Res.string.biz_kin_studio_select_a_non_game_state
    "重负载" -> Res.string.biz_monitor_heavy_load
    else -> null
}

private fun label17(text: String): StringResource? = when (text) {
    "AI 方向已生成，请预览后决定。" -> Res.string.biz_profile_page_ai_suggestions_ready_review_them_before_deciding
    "GPU 缺少完整频点" -> Res.string.biz_kin_hardware_incomplete_gpu_frequency_table
    "中度负载" -> Res.string.biz_policy_smart_moderate_load
    "中核上限" -> Res.string.biz_studio_data_mid_core_cap
    "仅切换编辑对象，不会启用" -> Res.string.biz_profile_page_changes_the_editing_target_only_without_activating
    "仅在本机生成背景副本，无需 Root 或相册访问权限。不会改动原图、系统壁纸或调度策略。" ->
        Res.string.biz_wallpaper_page_a_local_copy_is_created_without_root
    "低负载" -> Res.string.biz_monitor_low_load
    "修改前" -> Res.string.biz_apps_book_before_changes
    "先处理固定策略草稿" -> Res.string.biz_frequency_page_resolve_the_fixed_cap_draft_first
    "全局设为系统时优先" -> Res.string.biz_policy_rule_pages_global_system_settings_take_priority
    "六态上限" -> Res.string.biz_policy_smart_six_state_caps
    "六态判定" -> Res.string.biz_monitor_detected_load_state
    "切换深睡 · 已提交" -> Res.string.biz_composite_toggle_deep_sleep_submitted
    "前台应用" -> Res.string.biz_monitor_foreground_app
    "可写" -> Res.string.biz_kin_studio_writable
    "名单游戏" -> Res.string.biz_policy_cap_listed_games
    "呈现帧不足或不连续" -> Res.string.biz_policy_game_status_too_few_presented_frames_or_gaps_in
    "复制内容" -> Res.string.biz_sheets_copy_content
    "守护未运行或已暂停" -> Res.string.biz_dynamic_status_daemon_stopped_or_paused
    "将均衡作为日用额外上限" -> Res.string.biz_composite_use_balanced_for_additional_daily_caps
    "将快速作为日用额外上限" -> Res.string.biz_composite_use_fast_for_additional_daily_caps
    "将性能作为日用额外上限" -> Res.string.biz_composite_use_performance_for_additional_daily_caps
    "将省电作为日用额外上限" -> Res.string.biz_composite_use_power_saver_for_additional_daily_caps
    "将社交作为日用额外上限" -> Res.string.biz_composite_use_social_for_additional_daily_caps
    "将视频作为日用额外上限" -> Res.string.biz_composite_use_video_for_additional_daily_caps
    "将阅读作为日用额外上限" -> Res.string.biz_composite_use_reading_for_additional_daily_caps
    "将音乐作为日用额外上限" -> Res.string.biz_composite_use_music_for_additional_daily_caps
    "小核" -> Res.string.biz_app_cap_rules_little_cores
    "按名称或包名筛选" -> Res.string.biz_account_panel_filter_by_name_or_package
    "撤回上次修改 · 预览原值" -> Res.string.biz_profile_page_undo_last_edit_preview_original_values
    "操作失败" -> Res.string.biz_main_activity_operation_failed
    "无法处理图片，请检查格式和可用空间" -> Res.string.biz_background_editor_cannot_process_the_image_check_its_format
    "最多 160 字，不要填写个人信息" -> Res.string.biz_studio_prompts_up_to_160_characters_avoid_personal_information
    "未收到文件路径" -> Res.string.biz_preferences_no_file_path_returned
    "未读到可用频点" -> Res.string.biz_cap_math_no_available_frequency_steps_found
    "未读到守护状态" -> Res.string.biz_main_activity_daemon_status_unavailable
    "未连接真实守护" -> Res.string.biz_policy_fas_no_live_daemon_connected
    "没有可安全执行的更改，不会写入。" -> Res.string.biz_kin_advice_no_changes_can_be_applied_safely_nothing
    "等待恢复基础上限" -> Res.string.biz_dynamic_status_waiting_to_restore_base_caps
    "等待日常限频交权" -> Res.string.biz_policy_game_status_waiting_for_everyday_caps_to_be_released
    "等待游戏进入前台" -> Res.string.biz_policy_game_status_waiting_for_a_game_in_the_foreground
    "等待确认前台应用" -> Res.string.biz_policy_game_status_awaiting_foreground_app_confirmation
    "等待逐核空闲样本" -> Res.string.biz_policy_game_status_waiting_for_per_core_idle_samples
    "等待限频交权确认" -> Res.string.biz_policy_game_status_waiting_for_frequency_control_handoff
    "线程能力或全局参数不完整，仅供查看。" -> Res.string.biz_policy_cap_thread_capabilities_or_global_settings_are_incomplete
    "背景已应用" -> Res.string.biz_background_editor_background_applied
    "轻载维护和读写避开峰值核心，不动主线程与渲染" -> Res.string.biz_policy_cap_keep_light_maintenance_and_i_o_off
    "重启守护" -> Res.string.biz_preferences_restart_daemon
    "重新扫描" -> Res.string.biz_policy_rule_pages_rescan
    "重新检测" -> Res.string.biz_preferences_check_again
    "重新读取" -> Res.string.biz_kin_studio_reload
    "重新连接" -> Res.string.biz_dashboard_reconnect
    "降低一档" -> Res.string.biz_kin_studio_lower_one_step
    "降温优先" -> Res.string.biz_studio_prompts_prioritize_cooling
    "预设超出范围，请刷新后重试" -> Res.string.biz_cap_math_preset_out_of_range_refresh_and_try
    else -> null
}

private fun label18(text: String): StringResource? = when (text) {
    "不额外限制" -> Res.string.biz_kin_strategy_no_additional_limit
    "亮屏日用" -> Res.string.biz_monitor_screen_on_usage
    "今日额度已用完。" -> Res.string.biz_kin_advice_daily_quota_exhausted
    "从上至下" -> Res.string.biz_wallpaper_page_top_to_bottom
    "从左至右" -> Res.string.biz_wallpaper_page_left_to_right
    "低温性能" -> Res.string.biz_policy_smart_cool_device_performance
    "低电阈值" -> Res.string.biz_policy_global_low_battery_threshold
    "低算力区" -> Res.string.biz_policy_rule_pages_low_capacity_cores
    "压频与恢复温度" -> Res.string.biz_policy_smart_throttling_and_recovery_temperatures
    "守护尚未加载智能参数" -> Res.string.biz_studio_data_daemon_has_not_loaded_smart_settings_yet
    "已找到模块，但缺少可读取的控制后端，请在管理器重新安装配套模块。" -> Res.string.biz_module_backend_module_found_but_its_control_backend_is
    "帧时压力升高，撤回试降" -> Res.string.biz_policy_game_status_frame_times_rising_reverting_the_reduction
    "快速 · 上限" -> Res.string.biz_composite_fast_caps
    "快速 · 日用" -> Res.string.biz_composite_fast_daily
    "恢复模块调度，应用已保存的策略。" -> Res.string.biz_preferences_resume_module_scheduling_and_apply_saved_policies
    "按在线核心算力评估" -> Res.string.biz_monitor_based_on_online_core_capacity
    "按电量阈值收紧封顶" -> Res.string.biz_policy_global_tighten_caps_at_battery_thresholds
    "提交" -> Res.string.biz_profile_page_submit
    "支付宝" -> Res.string.biz_preferences_alipay
    "断开并预览" -> Res.string.biz_preferences_disconnect_and_preview
    "新闻" -> Res.string.biz_apps_book_news
    "明显发热" -> Res.string.biz_studio_prompts_noticeably_hot
    "普通熄屏" -> Res.string.biz_monitor_screen_off
    "未确认恢复或写入" -> Res.string.biz_monitor_restore_or_write_unconfirmed
    "本游戏已排除" -> Res.string.biz_policy_game_status_this_game_is_excluded
    "本轮降档到期" -> Res.string.biz_dynamic_status_temporary_reduction_expired
    "查看各簇基础、请求与实际值" -> Res.string.biz_policy_cap_view_base_requested_and_actual_caps_by
    "没有匹配的应用，请清除筛选后重试。" -> Res.string.biz_composite_no_matching_apps_clear_the_filter_and
    "没有有效样本，请保持目标应用在前台" -> Res.string.biz_main_activity_no_valid_samples_keep_the_target_app
    "独立相机上限" -> Res.string.biz_apps_book_camera_cap
    "目标帧率" -> Res.string.biz_policy_fas_target_frame_rate
    "目标应用" -> Res.string.biz_studio_advice_target_app
    "目标微调" -> Res.string.biz_policy_fas_target_adjustment
    "目标需求" -> Res.string.biz_kin_advice_target_requirements
    "确认切换" -> Res.string.biz_profile_page_confirm_switch
    "确认深睡" -> Res.string.biz_monitor_confirmed_deep_sleep
    "等待熄屏并断开充电" -> Res.string.biz_apps_book_waiting_for_the_screen_to_turn_off
    "背景保存失败" -> Res.string.biz_background_editor_could_not_save_the_background
    "负载状态或前台分类已改变，请重新读取。" -> Res.string.biz_kin_strategy_load_state_or_foreground_category_changed_reload
    "采样已过期，请重新采样" -> Res.string.biz_studio_data_sample_expired_sample_again
    "重启守护？" -> Res.string.biz_preferences_restart_daemon_1067
    "问答调优" -> Res.string.biz_studio_guided_tuning
    "问答预览" -> Res.string.biz_studio_prompts_questionnaire_preview
    "阅读是 Soc 独立分类，当前 Kin 接口未提供该分类。可在本机调节，不会混用新闻策略。" ->
        Res.string.biz_kin_studio_reading_is_a_separate_soc_category_unavailable
    else -> null
}

private fun label19(text: String): StringResource? = when (text) {
    "GPU Boost 让位" -> Res.string.biz_monitor_gpu_boost_handoffs
    "不含计额标识" -> Res.string.biz_kin_advice_excludes_the_quota_id
    "仅在本机选择，不上传完整列表" -> Res.string.biz_account_panel_choose_on_this_device_the_full_app
    "仅重启模块进程，不重启手机。" -> Res.string.biz_preferences_only_the_module_process_will_restart_not
    "低电与夜间" -> Res.string.biz_policy_global_low_battery_and_nighttime
    "偏好设置" -> Res.string.biz_preferences_preferences
    "凉快且轻载时略微放宽" -> Res.string.biz_policy_smart_slightly_relax_caps_when_cool_and_under
    "分类读回不一致，已保留草稿" -> Res.string.biz_policy_apps_category_readback_mismatch_draft_retained
    "前台分配延迟" -> Res.string.biz_policy_cap_foreground_allocation_delay
    "发送学习偏好、画像上限、整机负载和需求至 Kin 策略接口。另附安装随机标识计额，不发送包名、完整频表或配置指纹。建议不会自动应用。" ->
        Res.string.biz_profile_page_the_kin_policy_api_receives_learning_preferences
    "可选应用" -> Res.string.biz_account_panel_available_apps
    "后台与休眠" -> Res.string.biz_policy_background_and_sleep
    "守护报告了未知的画像。" -> Res.string.biz_profile_rules_the_daemon_reported_an_unknown_profile
    "实际运行上限仍受温控、供电与系统策略限制。" -> Res.string.biz_kin_advice_actual_caps_remain_subject_to_thermal_power
    "小核上限" -> Res.string.biz_studio_data_little_core_cap
    "少量" -> Res.string.biz_studio_prompts_a_little
    "峰值区" -> Res.string.biz_policy_rule_pages_peak_cores
    "性能强度、分簇与核心控制" -> Res.string.biz_policy_performance_level_cluster_caps_and_core_controls
    "支持作者" -> Res.string.biz_preferences_support_the_developers
    "日用画像已改变，请重新读取。" -> Res.string.biz_profile_page_daily_profile_changed_reload_it
    "未单设，沿用内置值" -> Res.string.biz_policy_smart_no_override_using_the_built_in_value
    "模块保存值 · 守护载入：跟随原策略" -> Res.string.biz_composite_saved_in_module_loaded_by_daemon_use
    "模块读回不一致，结果未确认，请刷新。" -> Res.string.biz_kin_hardware_module_readback_mismatch_result_unconfirmed_refresh_to
    "此页面不可用，请返回重新选择。" -> Res.string.biz_studio_page_unavailable_go_back_and_select_again
    "没有读到可用频率域，请刷新模块状态。" -> Res.string.biz_policy_cap_no_available_frequency_domains_found_refresh_module
    "深睡" -> Res.string.biz_monitor_deep_sleep
    "深色" -> Res.string.biz_preferences_dark
    "独立于深睡开关" -> Res.string.biz_apps_book_independent_of_deep_sleep
    "用于未设专属目标的游戏" -> Res.string.biz_policy_fas_for_games_without_custom_targets
    "画像、负载、模式或频表已变化，请重新读取并预览。" -> Res.string.biz_profile_rules_profile_load_mode_or_frequency_table_changed
    "目标和范围" -> Res.string.biz_policy_fas_targets_and_scope
    "硬件与配置明细" -> Res.string.biz_studio_hardware_and_configuration_details
    "确认并应用" -> Res.string.biz_kin_advice_confirm_and_apply
    "等待前台分配延迟结束" -> Res.string.biz_policy_game_status_waiting_for_the_foreground_allocation_delay
    "等待守护确认分配数量" -> Res.string.biz_policy_game_status_waiting_for_the_daemon_to_confirm_the_824
    "等待守护确认当前场景" -> Res.string.biz_policy_game_status_waiting_for_the_daemon_to_confirm_the
    "等待系统进入深度空闲" -> Res.string.biz_apps_book_waiting_for_system_deep_idle
    "累计耗电" -> Res.string.biz_monitor_total_energy_used
    "经常卡顿" -> Res.string.biz_studio_prompts_frequent_stutter
    "该频率域不可写，请刷新能力。" -> Res.string.biz_kin_strategy_this_frequency_domain_is_read_only_refresh
    "读取 CPU、GPU、温度及电量，仅在本机预览。" -> Res.string.biz_studio_advice_read_cpu_gpu_temperature_and_battery_data
    "选择硬件档位或百分比" -> Res.string.biz_dashboard_choose_a_hardware_step_or_percentage
    "重新读取均衡" -> Res.string.biz_composite_reload_balanced
    "重新读取快速" -> Res.string.biz_composite_reload_fast
    "重新读取性能" -> Res.string.biz_composite_reload_performance
    "重新读取省电" -> Res.string.biz_composite_reload_power_saver
    "重新读取社交" -> Res.string.biz_composite_reload_social
    "重新读取视频" -> Res.string.biz_composite_reload_video
    "重新读取配置" -> Res.string.biz_studio_reload_settings
    "重新读取阅读" -> Res.string.biz_composite_reload_reading
    "重新读取音乐" -> Res.string.biz_composite_reload_music
    "重新读取预设" -> Res.string.biz_policy_cap_reload_presets
    else -> null
}

private fun label20(text: String): StringResource? = when (text) {
    "GPU 读回未确认或已过期" -> Res.string.biz_kin_hardware_gpu_readback_unconfirmed_or_stale
    "上一次请求仍在处理。" -> Res.string.biz_guest_quota_the_previous_request_is_still_processing
    "不代表当前生效" -> Res.string.biz_policy_fas_not_a_live_status
    "不会删除原图。" -> Res.string.biz_wallpaper_page_the_original_image_will_not_be_deleted
    "不支持此画像。" -> Res.string.biz_profile_rules_unsupported_profile
    "不支持这张图片" -> Res.string.biz_paper_store_unsupported_image
    "中核 · 上限" -> Res.string.biz_composite_mid_cores_cap
    "仅固定限频模式可用，原设置保留" -> Res.string.biz_policy_game_status_requires_fixed_caps_existing_settings_retained
    "仅在本机计算，可与云端建议合并" -> Res.string.biz_studio_calculated_locally_can_be_combined_with_cloud
    "仅影响相机保持，不用于扫码保护" -> Res.string.biz_apps_book_applies_only_to_camera_hold_not_code
    "仅支持 fas_api=2、fas_tune_api=4 且完整回读六项参数的模块。当前只读。" -> Res.string.biz_policy_fas_requires_fas_api_2_fas_tune_api
    "低电自动省电" -> Res.string.biz_policy_global_automatic_battery_saver
    "先在本机采样，核对后再发送。AI 只建议方向，本机最多移动相邻一档且幅度不超过 20%。" ->
        Res.string.biz_profile_page_sample_locally_and_review_before_sending_ai
    "六态与智能设置" -> Res.string.biz_policy_six_states_and_smart_settings
    "前台目标未确认" -> Res.string.biz_studio_data_foreground_target_unconfirmed
    "只保存均衡，不会启用或切换画像。\n保持原调度模式，实际运行仍受原上限与系统保护约束。" ->
        Res.string.biz_composite_save_balanced_without_activating_it_or_switching_1480
    "只保存快速，不会启用或切换画像。\n保持原调度模式，实际运行仍受原上限与系统保护约束。" ->
        Res.string.biz_composite_save_fast_without_activating_it_or_switching_1531
    "只保存性能，不会启用或切换画像。\n保持原调度模式，实际运行仍受原上限与系统保护约束。" ->
        Res.string.biz_composite_save_performance_without_activating_it_or_switching_1497
    "只保存省电，不会启用或切换画像。\n保持原调度模式，实际运行仍受原上限与系统保护约束。" ->
        Res.string.biz_composite_save_power_saver_without_activating_it_or_1514
    "只保存社交，不会启用或切换画像。\n保持原调度模式，实际运行仍受原上限与系统保护约束。" ->
        Res.string.biz_composite_save_social_without_activating_it_or_switching_1565
    "只保存视频，不会启用或切换画像。\n保持原调度模式，实际运行仍受原上限与系统保护约束。" ->
        Res.string.biz_composite_save_video_without_activating_it_or_switching_1548
    "只保存阅读，不会启用或切换画像。\n保持原调度模式，实际运行仍受原上限与系统保护约束。" ->
        Res.string.biz_composite_save_reading_without_activating_it_or_switching_1582
    "只保存音乐，不会启用或切换画像。\n保持原调度模式，实际运行仍受原上限与系统保护约束。" ->
        Res.string.biz_composite_save_music_without_activating_it_or_switching_1599
    "名单可能被截断" -> Res.string.biz_beta6_game_rules_the_list_may_be_incomplete
    "后台内存回收" -> Res.string.biz_policy_global_background_memory_reclaim
    "复核画像与采样" -> Res.string.biz_profile_page_verify_profile_and_sample
    "学习配置不完整，请刷新模块。" -> Res.string.biz_studio_data_incomplete_learning_settings_refresh_the_module
    "屏幕未点亮" -> Res.string.biz_policy_game_status_screen_off
    "已选" -> Res.string.biz_apps_book_selected
    "微信 收款码" -> Res.string.biz_composite_wechat_payment_code
    "按硬件频点或百分比选择" -> Res.string.biz_policy_choose_a_hardware_frequency_or_percentage
    "按非游戏状态或分类调整" -> Res.string.biz_frequency_page_tune_by_non_game_state_or_category
    "提前撤回" -> Res.string.biz_monitor_early_rollbacks
    "提高一档" -> Res.string.biz_kin_studio_raise_one_step
    "新闻分类" -> Res.string.biz_composite_news_category
    "未找到可配置的应用。" -> Res.string.biz_composite_no_configurable_apps_found
    "未找到可配置的游戏。" -> Res.string.biz_composite_no_configurable_games_found
    "未读到可调的硬件上限" -> Res.string.biz_studio_data_no_adjustable_hardware_caps_found
    "未读到真实负载或温度" -> Res.string.biz_studio_data_no_live_load_or_temperature_readings
    "未读取到可调频率域。" -> Res.string.biz_apps_book_no_adjustable_frequency_domains_found
    "模块拒绝操作，请刷新后核对版本与配置。" -> Res.string.biz_kin_hardware_the_module_rejected_the_operation_refresh_and
    "此模块未实现性能画像，仅可查看。" -> Res.string.biz_kin_hardware_this_module_does_not_support_performance_profiles
    "没有可调的 CPU 或 GPU 上限。" -> Res.string.biz_kin_strategy_no_adjustable_cpu_or_gpu_caps
    "独立保存精确频点" -> Res.string.biz_frequency_page_save_precise_frequencies_separately
    "白名单只表示深睡豁免，不等于获得厂商后台权限。" -> Res.string.biz_apps_book_this_list_exempts_apps_from_deep_sleep
    "确认设置场景" -> Res.string.biz_apps_book_confirm_scenario_change
    "等待恢复 CPU 上限" -> Res.string.biz_policy_game_status_waiting_to_restore_cpu_caps
    "背景副本无法读取" -> Res.string.biz_paper_store_cannot_read_the_background_copy
    "自适配 cpuset" -> Res.string.biz_policy_cap_adaptive_cpuset
    "色彩" -> Res.string.biz_preferences_colors
    "规则已被其他操作修改，请重新读取" -> Res.string.biz_beta6_game_rules_another_operation_changed_the_rules_reload_them
    "视频、社交、阅读、新闻和音频" -> Res.string.biz_kin_studio_video_social_reading_news_and_audio
    "调度模式已变化，请返回策略页刷新。" -> Res.string.biz_kin_hardware_scheduling_mode_changed_return_to_policies_and
    "调度模式已改变，请返回策略页刷新。" -> Res.string.biz_kin_advice_scheduling_mode_changed_return_to_policies_and
    "辅助调速、低电与夜间、系统优化" -> Res.string.biz_policy_auxiliary_governor_low_battery_nighttime_and_system
    "运行控制" -> Res.string.biz_preferences_runtime_controls
    "运行日志" -> Res.string.biz_preferences_runtime_logs
    "运行状态" -> Res.string.biz_preferences_runtime_status
    "选中即可预览，无需重启" -> Res.string.biz_preferences_select_to_preview_instantly_no_restart_needed
    "逐核算力" -> Res.string.biz_policy_cap_per_core_capacity
    "限频策略" -> Res.string.biz_frequency_page_frequency_cap_policy
    else -> null
}

private fun label21(text: String): StringResource? = when (text) {
    "0 为原图" -> Res.string.biz_wallpaper_page_0_shows_the_original_image
    "0 恢复自动。10–100% 按本档硬件峰值计算，仍受全局上限和温控约束。" -> Res.string.biz_policy_smart_set_0_for_auto_values_of_10
    "不支持此智能目标" -> Res.string.biz_kin_strategy_unsupported_smart_target
    "不支持的模块操作" -> Res.string.biz_main_activity_unsupported_module_operation
    "专属" -> Res.string.biz_policy_rule_pages_custom
    "云端建议" -> Res.string.biz_kin_studio_cloud_suggestions
    "仅处理参与的名单游戏，掉帧时撤回" -> Res.string.biz_policy_fas_tune_participating_games_only_and_back_off
    "关于" -> Res.string.biz_preferences_about
    "关闭" -> Res.string.biz_policy_cap_off
    "前台进程组不完整" -> Res.string.biz_policy_game_status_incomplete_foreground_process_group
    "发送数据" -> Res.string.biz_kin_advice_data_to_send
    "可用核心不足两个时交还系统。全局选「系统」后，应用偏好不能重新授权此类线程。" -> Res.string.biz_policy_cap_the_system_takes_over_if_fewer_than
    "同一包有多个主进程" -> Res.string.biz_policy_game_status_multiple_main_processes_for_one_package
    "名称无效或已使用" -> Res.string.biz_studio_prompts_invalid_name_or_name_already_in_use
    "已保存" -> Res.string.biz_apps_book_saved
    "已关闭" -> Res.string.biz_policy_game_status_off
    "已分配" -> Res.string.biz_policy_game_status_allocated
    "已匹配" -> Res.string.biz_frequency_matched
    "已复制" -> Res.string.biz_sheets_copied
    "已应用" -> Res.string.biz_wallpaper_page_applied
    "已拒绝" -> Res.string.biz_frequency_rejected
    "已排除" -> Res.string.biz_policy_rule_pages_excluded
    "已暂停" -> Res.string.biz_apps_book_paused
    "已设置" -> Res.string.biz_preferences_set
    "已读取" -> Res.string.biz_policy_cap_loaded
    "已连接" -> Res.string.biz_preferences_connected
    "已锁定" -> Res.string.biz_frequency_locked
    "当前" -> Res.string.biz_policy_smart_current
    "按本机簇结构生成任务掩码" -> Res.string.biz_policy_cap_generate_task_masks_from_the_cluster_layout
    "普通提醒保护中" -> Res.string.biz_apps_book_protecting_regular_reminders
    "服务回包无法解析" -> Res.string.biz_main_activity_cannot_parse_the_server_response
    "未确认真实 CPU 簇" -> Res.string.biz_kin_hardware_physical_cpu_clusters_unconfirmed
    "未获得 Root 权限" -> Res.string.biz_module_backend_root_access_not_granted
    "未读到完整上限，请刷新" -> Res.string.biz_policy_apps_incomplete_caps_refresh_to_continue
    "本机问答与建议合并" -> Res.string.biz_composite_local_questionnaire_merged_with_suggestions
    "本游戏线程分配暂停" -> Res.string.biz_policy_game_status_thread_allocation_paused_for_this_game
    "材质与动效" -> Res.string.biz_preferences_materials_and_motion
    "深度睡眠" -> Res.string.biz_apps_book_deep_sleep
    "深度空闲" -> Res.string.biz_policy_smart_deep_idle
    "深睡开关" -> Res.string.biz_apps_book_enable_deep_sleep
    "深睡状态" -> Res.string.biz_apps_book_deep_sleep_status
    "深睡降频" -> Res.string.biz_monitor_deep_sleep_frequency_reductions
    "目标应用未确认" -> Res.string.biz_studio_data_target_app_unconfirmed
    "目标算力区繁忙" -> Res.string.biz_policy_game_status_target_core_tier_busy
    "稳健" -> Res.string.biz_studio_prompts_conservative
    "等待主窗口和系统焦点确认" -> Res.string.biz_policy_game_status_waiting_to_confirm_the_main_window_and
    "等待应用场景和进程组稳定" -> Res.string.biz_policy_game_status_waiting_for_the_app_scenario_and_process
    "自定各簇上限与游戏策略" -> Res.string.biz_policy_customize_cluster_caps_and_game_policies
    "音乐" -> Res.string.biz_apps_book_music
    "音频" -> Res.string.biz_apps_book_audio
    "频率上限" -> Res.string.biz_monitor_frequency_caps
    "频率管理" -> Res.string.biz_policy_frequency_management
    "频率轨迹" -> Res.string.biz_dashboard_frequency_history
    else -> null
}

private fun label22(text: String): StringResource? = when (text) {
    "0 表示不限" -> Res.string.biz_policy_apps_0_means_unlimited
    "0 跟随曲线" -> Res.string.biz_policy_smart_0_follows_the_curve
    "一次保存并回读六项，不改场景开关或应用偏好。" -> Res.string.biz_policy_cap_save_and_verify_all_six_values_together
    "不满足安全降档条件" -> Res.string.biz_dynamic_status_cannot_safely_step_down
    "仅支持已核实的双 CPU 簇映射。" -> Res.string.biz_kin_hardware_only_verified_dual_cluster_cpu_mappings_are
    "仅移除全局额外上限，保留所有画像。" -> Res.string.biz_profile_page_remove_only_the_extra_global_caps_keep
    "发送前核对" -> Res.string.biz_kin_advice_review_before_sending
    "发送至原项目服务：设备、频点、配置、负载与目标描述，单应用时还包含所选包名。附加安装随机标识用于计额。有效建议占用当日额度，不会自动写入。" ->
        Res.string.biz_studio_advice_the_project_service_receives_device_details_frequency
    "同一簇的核心共享上限" -> Res.string.biz_frequency_page_cores_in_the_same_cluster_share_a
    "名单格式错误或重复" -> Res.string.biz_beta6_game_rules_invalid_or_duplicate_list_entries
    "启用后只会进一步收紧原策略，不会锁频或改变调度模式。保存值不代表硬件已经生效。" ->
        Res.string.biz_profile_page_enabling_this_only_tightens_the_original_policy
    "小核 · 上限" -> Res.string.biz_composite_little_cores_cap
    "应用" -> Res.string.biz_apps_book_apps
    "撤回模块持有的限制，直到你手动恢复。" -> Res.string.biz_preferences_release_module_limits_until_you_manually_resume
    "支付宝 收款码" -> Res.string.biz_composite_alipay_payment_code
    "曲线控制" -> Res.string.biz_policy_smart_curve_controlled
    "本次运行的统计会清零" -> Res.string.biz_preferences_resets_statistics_for_this_session
    "正在切换模式或负载状态，请稳定后刷新。" -> Res.string.biz_kin_hardware_mode_or_load_state_is_changing_refresh
    "液态玻璃" -> Res.string.biz_preferences_liquid_glass
    "深睡封顶中" -> Res.string.biz_snapshot_deep_sleep_caps_active
    "深睡白名单" -> Res.string.biz_apps_book_deep_sleep_allowlist
    "由系统调度" -> Res.string.biz_policy_game_status_scheduled_by_the_system
    "短窗 PID 反馈" -> Res.string.biz_policy_game_status_short_window_pid_feedback
    "调度模式或负载状态未确认，请刷新策略。" -> Res.string.biz_profile_rules_scheduling_mode_or_load_state_unconfirmed_refresh
    "返回" -> Res.string.biz_main_activity_back
    "这里设置的是天花板。要单独调整某一档，进入下方的智能目标。" -> Res.string.biz_frequency_page_these_are_upper_limits_to_tune_a
    "选填 · 不要填写个人信息" -> Res.string.biz_kin_studio_optional_avoid_personal_information
    "逐核硬件峰频" -> Res.string.biz_policy_cap_per_core_hardware_peak
    "频点未确认" -> Res.string.biz_profile_page_frequency_steps_unconfirmed
    else -> null
}

private fun label23(text: String): StringResource? = when (text) {
    "0 跟随内置档" -> Res.string.biz_policy_smart_0_uses_the_built_in_level
    "18 字以内" -> Res.string.biz_studio_prompts_up_to_18_characters
    "CPU 请设为 0 或 10–100%。" -> Res.string.biz_policy_smart_set_cpu_to_0_or_10_100
    "LITTLE · 小核" -> Res.string.biz_policy_smart_little_little_cores
    "perf 事件" -> Res.string.biz_policy_global_perf_events
    "上限缺失，返回并刷新分类。" -> Res.string.biz_policy_apps_missing_caps_go_back_and_refresh_categories
    "不再扣全局余量和微调" -> Res.string.biz_policy_rule_pages_ignore_the_global_margin_and_fine_adjustment
    "与 AI 建议合并" -> Res.string.biz_studio_prompts_merge_with_ai_suggestions
    "专属上限" -> Res.string.biz_apps_book_app_specific_caps
    "专属限频" -> Res.string.biz_apps_book_per_app_caps
    "仅在智能调度生效后可调整状态和分类。" -> Res.string.biz_kin_strategy_state_and_category_tuning_requires_active_smart
    "仅接受 -1、0 或 1 的调节方向" -> Res.string.biz_studio_data_only_1_0_or_1_is_allowed
    "仍可提前设置游戏偏好" -> Res.string.biz_policy_game_status_game_preferences_can_still_be_set_in
    "低帧目标高于保护线" -> Res.string.biz_policy_game_status_low_fps_target_exceeds_the_protection_threshold
    "决策温度" -> Res.string.biz_monitor_control_temperature
    "前台组内未找到主进程" -> Res.string.biz_policy_game_status_no_main_process_in_the_foreground_group
    "只在本机核对守护和可调参数" -> Res.string.biz_studio_check_the_daemon_and_adjustable_settings_locally
    "只影响首次分配，不延迟撤回" -> Res.string.biz_policy_cap_affects_initial_allocation_only_not_release
    "只查询剩余次数，不请求模型" -> Res.string.biz_guest_quota_check_remaining_requests_without_calling_the_model
    "只读预览，点此连接本机模块" -> Res.string.biz_dashboard_read_only_preview_tap_to_connect_to
    "向下取硬件档" -> Res.string.biz_frequency_page_round_down_to_a_hardware_step
    "图片过大或无法读取，请选择 32 MB 以内的图片" -> Res.string.biz_background_editor_image_too_large_or_unreadable_choose_an
    "将允许该应用在深睡时保持后台活动。" -> Res.string.biz_apps_book_this_app_will_be_allowed_to_run
    "已交还系统" -> Res.string.biz_policy_game_status_returned_to_system_control
    "已恢复全局" -> Res.string.biz_policy_rule_pages_global_settings_restored
    "已恢复参与" -> Res.string.biz_policy_rule_pages_participation_restored
    "当前上限" -> Res.string.biz_dashboard_current_caps
    "当前参数" -> Res.string.biz_studio_current_settings
    "当前回读" -> Res.string.biz_policy_global_current_readback
    "拓扑来源" -> Res.string.biz_policy_cap_topology_source
    "持续高载、温电保护或读数不足，不能调高上限。" -> Res.string.biz_kin_studio_cannot_raise_caps_under_sustained_high_load
    "提交日用选择？" -> Res.string.biz_composite_submit_daily_profile_selection
    "新线程扫描间隔" -> Res.string.biz_policy_cap_new_thread_scan_interval
    "曲线与学习" -> Res.string.biz_policy_smart_curve_and_learning
    "更流畅" -> Res.string.biz_studio_prompts_smoother_performance
    "更省电" -> Res.string.biz_studio_prompts_longer_battery_life
    "未找到可用模块，请先确认模块已安装并启用。管理器仅负责安装状态，控制请在本 App 完成。" ->
        Res.string.biz_main_activity_no_available_module_found_check_that_it
    "模块未授权写入，请检查守护、频表及策略状态。" -> Res.string.biz_kin_hardware_writes_not_authorized_check_daemon_status_frequency
    "深度空闲巡检" -> Res.string.biz_apps_book_deep_idle_check_interval
    "灵动" -> Res.string.biz_motion_lively
    "状态和分类仅在智能调度生效后可调。请在策略页切换模式，再回来读取。" ->
        Res.string.biz_kin_studio_state_and_category_tuning_requires_smart_scheduling
    "电流" -> Res.string.biz_monitor_current
    "电量" -> Res.string.biz_monitor_battery_level
    "缩短发现更快，也增加扫描开销" -> Res.string.biz_policy_cap_shorter_intervals_find_threads_sooner_but_increase
    "超出模块允许的调节范围，请重新读取。" -> Res.string.biz_kin_hardware_outside_the_tuning_range_allowed_by_the
    "重启守护 · 已提交" -> Res.string.biz_composite_restart_daemon_submitted
    "音频分类" -> Res.string.biz_composite_audio_category
    else -> null
}

private fun label24(text: String): StringResource? = when (text) {
    "0% 跟随原策略" -> Res.string.biz_apps_book_0_uses_the_original_policy
    "CPU 双簇映射或频点不完整，暂不可提交。" -> Res.string.biz_kin_hardware_incomplete_dual_cluster_cpu_mapping_or_frequency
    "专属双目标" -> Res.string.biz_policy_rule_pages_custom_dual_targets
    "仅更新此分类，其他分类和应用名单不变。" -> Res.string.biz_kin_advice_only_this_category_will_change_other_categories
    "修改项将固定为百分比，不再跟随原动态基线。实际运行上限仍受温控、供电与系统策略限制。" ->
        Res.string.biz_composite_modified_values_will_use_fixed_percentages_instead
    "全局仅观察已开启，不会写入频率。" -> Res.string.biz_policy_rule_pages_global_observe_only_is_on_frequencies_will
    "发送并生成建议" -> Res.string.biz_kin_advice_send_and_get_suggestions
    "取消" -> Res.string.biz_sheets_cancel
    "只补本机已安装且未存在的项目" -> Res.string.biz_apps_book_add_only_installed_apps_not_already_on
    "只读预览 · 未连接可写模块" -> Res.string.biz_policy_read_only_preview_no_writable_module_connected
    "可搜索应用名或包名" -> Res.string.biz_composite_search_by_app_or_package_name
    "名称和图标只在本机读取" -> Res.string.biz_apps_book_names_and_icons_are_read_only_on
    "在学习结果上增加偏向，不改写历史" -> Res.string.biz_policy_smart_add_bias_to_the_learned_result_without
    "均帧目标是下界，不要求实测恰好命中。换挡不改保存值和屏幕刷新率。仅保存目标，不改总开关或参与状态。" ->
        Res.string.biz_policy_rule_pages_the_average_fps_target_is_a_floor
    "外观" -> Res.string.biz_background_editor_appearance
    "守护未接管亮屏常态，请稍后再读。" -> Res.string.biz_profile_rules_the_daemon_does_not_yet_control_normal
    "已设专属规则" -> Res.string.biz_policy_rule_pages_custom_rules_set
    "应用分类" -> Res.string.biz_kin_studio_app_categories
    "应用场景" -> Res.string.biz_apps_book_app_scenarios
    "应用更改" -> Res.string.biz_action_apply_changes
    "应用背景" -> Res.string.biz_wallpaper_page_apply_background
    "应用范围" -> Res.string.biz_wallpaper_page_apply_to
    "应用预设" -> Res.string.biz_policy_cap_apply_preset
    "快照无效，请返回重新读取。" -> Res.string.biz_kin_advice_invalid_snapshot_go_back_and_reload
    "提交并复核保存值" -> Res.string.biz_profile_page_submit_and_verify_saved_values
    "操作失败，请重新读取。" -> Res.string.biz_profile_page_operation_failed_reload_the_data
    "整体强度" -> Res.string.biz_policy_cap_overall_level
    "整台设备" -> Res.string.biz_account_panel_device_wide
    "更换图片" -> Res.string.biz_wallpaper_page_change_image
    "服务暂时无法完成请求。" -> Res.string.biz_guest_quota_the_service_cannot_complete_this_request_right
    "未取得完整名单，请重新扫描。" -> Res.string.biz_policy_rule_pages_incomplete_list_scan_again
    "未开启 · 永久白名单仍保留" -> Res.string.biz_apps_book_off_permanent_allowlist_retained
    "本机图片 · 取景与模糊" -> Res.string.biz_preferences_local_image_crop_and_blur
    "水平取景" -> Res.string.biz_wallpaper_page_horizontal_position
    "深睡进程未运行" -> Res.string.biz_apps_book_deep_sleep_process_not_running
    "滑动和切换应用" -> Res.string.biz_studio_prompts_scrolling_and_switching_apps
    "状态" -> Res.string.biz_studio_data_state
    "电量计" -> Res.string.biz_monitor_battery_gauge
    "策略" -> Res.string.biz_liquid_dock_policies
    "配置已变化，请刷新再试" -> Res.string.biz_main_activity_configuration_changed_refresh_and_try_again
    "非动态模式下短窗掉帧提前撤回，关闭仍保留严重掉帧保护" -> Res.string.biz_policy_fas_outside_dynamic_mode_roll_back_early_for
    "频率回读未确认" -> Res.string.biz_policy_game_status_frequency_readback_unconfirmed
    else -> null
}

private fun label25(text: String): StringResource? = when (text) {
    "SoC 温度" -> Res.string.biz_monitor_soc_temperature
    "−1 跟随预设" -> Res.string.biz_policy_cap_1_uses_the_preset
    "不包含额外的安装随机标识" -> Res.string.biz_studio_advice_excludes_the_additional_random_installation_id
    "今日额度已用完，仍可本机调节。" -> Res.string.biz_kin_studio_daily_quota_exhausted_local_tuning_is_still
    "减少不必要的前台轮询" -> Res.string.biz_preferences_reduce_unnecessary_foreground_polling
    "刷新" -> Res.string.biz_main_activity_refresh
    "单次最多调整 5 个百分点。仅改动的轴改为固定上限，温控仍可进一步收紧。" -> Res.string.biz_kin_studio_adjust_by_up_to_5_percentage_points
    "受限" -> Res.string.biz_frequency_limited
    "只读取应用名与包名，不改变配置" -> Res.string.biz_apps_book_read_only_app_and_package_names_without
    "复制手动参数，不包含名单" -> Res.string.biz_preferences_copy_manual_settings_without_app_lists
    "守护未运行 · 保存后下次启动生效" -> Res.string.biz_policy_daemon_not_running_changes_apply_on_next
    "已恢复默认背景" -> Res.string.biz_background_editor_default_background_restored
    "已授权，未连接" -> Res.string.biz_preferences_authorized_not_connected
    "已调整本局目标" -> Res.string.biz_policy_game_status_target_adjusted_for_this_session
    "应用已停用" -> Res.string.biz_main_activity_app_disabled
    "当前场景让位" -> Res.string.biz_dynamic_status_yielding_in_this_scenario
    "当前继承全局" -> Res.string.biz_policy_rule_pages_using_global_settings
    "息屏空闲与通知白名单" -> Res.string.biz_apps_book_screen_off_idle_and_notification_allowlist
    "手动调节 · 均衡 · 预览" -> Res.string.biz_composite_manual_tuning_balanced_preview
    "手动调节 · 快速 · 预览" -> Res.string.biz_composite_manual_tuning_fast_preview
    "手动调节 · 性能 · 预览" -> Res.string.biz_composite_manual_tuning_performance_preview
    "手动调节 · 省电 · 预览" -> Res.string.biz_composite_manual_tuning_power_saver_preview
    "手动调节 · 社交 · 预览" -> Res.string.biz_composite_manual_tuning_social_preview
    "手动调节 · 视频 · 预览" -> Res.string.biz_composite_manual_tuning_video_preview
    "手动调节 · 阅读 · 预览" -> Res.string.biz_composite_manual_tuning_reading_preview
    "手动调节 · 音乐 · 预览" -> Res.string.biz_composite_manual_tuning_music_preview
    "提交恢复均衡原值？" -> Res.string.biz_composite_submit_restore_balanced
    "提交恢复快速原值？" -> Res.string.biz_composite_submit_restore_fast
    "提交恢复性能原值？" -> Res.string.biz_composite_submit_restore_performance
    "提交恢复省电原值？" -> Res.string.biz_composite_submit_restore_power_saver
    "提交恢复社交原值？" -> Res.string.biz_composite_submit_restore_social
    "提交恢复视频原值？" -> Res.string.biz_composite_submit_restore_video
    "提交恢复阅读原值？" -> Res.string.biz_composite_submit_restore_reading
    "提交恢复音乐原值？" -> Res.string.biz_composite_submit_restore_music
    "未显式设置的应用按系统识别归类" -> Res.string.biz_apps_book_use_system_categories_for_apps_without_an
    "本应用在当前场景已交给系统" -> Res.string.biz_policy_game_status_the_system_manages_this_app_in_the
    "本机手动调节，未请求云端。" -> Res.string.biz_kin_studio_manual_tuning_on_this_device_no_cloud
    "此模块未支持该分类，或未打开应用分类策略。" -> Res.string.biz_kin_hardware_the_module_does_not_support_this_category
    "每组画像只保存 CPU / GPU 的额外上限，不更改调度模式。旧模块只能浏览频表。" ->
        Res.string.biz_profile_page_each_profile_stores_additional_cpu_and_gpu
    "电量保护" -> Res.string.biz_policy_game_status_battery_protection
    "等待 FAS 恢复 CPU 上限" -> Res.string.biz_policy_game_status_waiting_for_fas_to_restore_cpu_caps
    "等待守护载入固定限频，请刷新状态" -> Res.string.biz_policy_waiting_for_the_daemon_to_load_fixed
    "结合本机问答" -> Res.string.biz_studio_advice_include_local_questionnaire
    "输入调节需求" -> Res.string.biz_studio_prompts_enter_your_tuning_requirements
    "页面背景" -> Res.string.biz_paper_rules_page_background
    else -> null
}

private fun label26(text: String): StringResource? = when (text) {
    "1% Low 目标" -> Res.string.biz_policy_fas_1_low_target
    "GPU Boost、熄屏策略和核心状态" -> Res.string.biz_policy_cap_gpu_boost_screen_off_policy_and_core
    "不关核，限制到最低可用频点" -> Res.string.biz_policy_cap_limit_to_the_lowest_available_frequency_without
    "专属限频已保存" -> Res.string.biz_apps_book_app_specific_caps_saved
    "低内存设备已使用实色底栏" -> Res.string.biz_preferences_solid_navigation_bar_on_low_memory_devices
    "偶尔卡顿" -> Res.string.biz_studio_prompts_occasional_stutter
    "关闭后交还系统" -> Res.string.biz_policy_cap_turn_off_to_return_control_to_the
    "其余核心" -> Res.string.biz_policy_smart_other_cores
    "冷却中" -> Res.string.biz_dynamic_status_cooling_down
    "取景位置" -> Res.string.biz_wallpaper_page_image_position
    "只保存均衡，不会启用或切换画像。" -> Res.string.biz_composite_save_balanced_without_activating_it_or_switching
    "只保存快速，不会启用或切换画像。" -> Res.string.biz_composite_save_fast_without_activating_it_or_switching
    "只保存性能，不会启用或切换画像。" -> Res.string.biz_composite_save_performance_without_activating_it_or_switching
    "只保存省电，不会启用或切换画像。" -> Res.string.biz_composite_save_power_saver_without_activating_it_or
    "只保存社交，不会启用或切换画像。" -> Res.string.biz_composite_save_social_without_activating_it_or_switching
    "只保存视频，不会启用或切换画像。" -> Res.string.biz_composite_save_video_without_activating_it_or_switching
    "只保存阅读，不会启用或切换画像。" -> Res.string.biz_composite_save_reading_without_activating_it_or_switching
    "只保存音乐，不会启用或切换画像。" -> Res.string.biz_composite_save_music_without_activating_it_or_switching
    "屏幕未点亮或状态未确认" -> Res.string.biz_policy_game_status_screen_off_or_status_unconfirmed
    "已恢复跟随原策略" -> Res.string.biz_apps_book_original_policy_restored
    "应用线程偏好" -> Res.string.biz_policy_rule_pages_app_thread_preferences
    "当前模块没有完整的 FAS 4 能力或六项参数。旧版仅供查看，不会覆盖原配置。" -> Res.string.biz_policy_fas_this_module_lacks_full_fas_4_support
    "当前模式未确认" -> Res.string.biz_studio_data_current_mode_unconfirmed
    "按实际频点编辑 · 保存与启用分开" -> Res.string.biz_kin_studio_edit_hardware_steps_save_and_activate_separately
    "提交分类 · 新闻？" -> Res.string.biz_composite_submit_changes_for_news
    "提交分类 · 社交？" -> Res.string.biz_composite_submit_changes_for_social
    "提交分类 · 视频？" -> Res.string.biz_composite_submit_changes_for_video
    "提交分类 · 阅读？" -> Res.string.biz_composite_submit_changes_for_reading
    "提交分类 · 音频？" -> Res.string.biz_composite_submit_changes_for_audio
    "整机 CPU" -> Res.string.biz_studio_data_total_cpu_usage
    "整机 GPU" -> Res.string.biz_studio_data_total_gpu_usage
    "暂无已设置场景。读取应用后可选择单个或多个应用。" -> Res.string.biz_apps_book_no_scenarios_set_load_the_app_list
    "海湾蓝" -> Res.string.biz_preferences_blue
    "游戏" -> Res.string.biz_apps_book_game
    "状态未知" -> Res.string.biz_snapshot_status_unknown
    "编辑画像" -> Res.string.biz_profile_page_edit_profile
    "编辑目标" -> Res.string.biz_studio_prompts_edit_goal
    "运行控制、备份和恢复" -> Res.string.biz_preferences_runtime_controls_backup_and_restore
    "音乐 · 上限" -> Res.string.biz_composite_music_caps
    "音乐 · 日用" -> Res.string.biz_composite_music_daily
    "默认" -> Res.string.biz_apps_book_default
    else -> null
}

private fun label27(text: String): StringResource? = when (text) {
    "FAS 已获调频授权，暂停本游戏的线程分配" -> Res.string.biz_policy_game_status_fas_has_frequency_control_thread_allocation_paused
    "Soc 智能限频" -> Res.string.biz_preferences_soc_freqcap
    "专属规则回读异常" -> Res.string.biz_beta6_game_rules_invalid_custom_rule_readback
    "今日额度已用完，本机调节不受影响。" -> Res.string.biz_profile_page_daily_quota_exhausted_local_tuning_is_unaffected
    "免登录 · 北京时间零点重置" -> Res.string.biz_studio_no_sign_in_required_resets_at_midnight
    "写入" -> Res.string.biz_kin_advice_write
    "刷新状态" -> Res.string.biz_apps_book_refresh_status
    "刷新额度" -> Res.string.biz_guest_quota_refresh_quota
    "守护状态已改变，请保持亮屏并重新读取。" -> Res.string.biz_kin_hardware_daemon_status_changed_keep_the_screen_on
    "应用上限不可用" -> Res.string.biz_studio_data_app_cap_unavailable
    "应用均衡预设？" -> Res.string.biz_composite_apply_the_balanced_preset
    "应用档位已变化" -> Res.string.biz_app_cap_rules_app_profile_changed
    "应用省电预设？" -> Res.string.biz_composite_apply_the_power_saver_preset
    "应用限频值无效" -> Res.string.biz_app_cap_rules_invalid_app_frequency_cap
    "扫描间隔、前台延迟与四类线程角色" -> Res.string.biz_policy_cap_scan_interval_foreground_delay_and_four_thread
    "按 CPU 各簇和 GPU 设置上限" -> Res.string.biz_apps_book_set_caps_for_each_cpu_cluster_and
    "提交状态 · 高负载？" -> Res.string.biz_composite_submit_changes_for_high_load
    "数值越高，文字背景越实" -> Res.string.biz_wallpaper_page_higher_values_make_the_background_behind_text
    "本次更改会覆盖手动强度和上限。" -> Res.string.biz_policy_cap_this_will_overwrite_manual_performance_levels_and
    "样本不足" -> Res.string.biz_monitor_insufficient_samples
    "每个来源至多 180 行" -> Res.string.biz_preferences_up_to_180_lines_per_source
    "清除短启动计数。如果未暂停，守护将重新启动。" -> Res.string.biz_preferences_clear_the_short_start_counter_the_daemon
    "状态未读取" -> Res.string.biz_apps_book_status_not_loaded
    "目标上限未变化，无需写入。" -> Res.string.biz_kin_hardware_target_caps_unchanged_no_write_needed
    "硬件映射已变化，请撤销后重读。" -> Res.string.biz_frequency_page_hardware_mapping_changed_discard_changes_and_reload
    "稳定帧档低于目标" -> Res.string.biz_policy_game_status_stable_frame_rate_below_target
    "空" -> Res.string.biz_apps_book_empty
    "策略已切换" -> Res.string.biz_app_cap_rules_policy_changed
    "自动优先低算力，非峰值可用更多核心" -> Res.string.biz_policy_cap_auto_favors_low_capacity_cores_non_peak
    "自动避开峰值，低算力只用较低算力区" -> Res.string.biz_policy_cap_auto_avoids_peak_cores_low_capacity_uses
    "请求预览" -> Res.string.biz_studio_advice_request_preview
    "配置或目标已变化，请重新读取" -> Res.string.biz_studio_data_configuration_or_target_changed_reload_the_data
    "重新读取 · 分类 · 新闻" -> Res.string.biz_composite_reload_category_news
    "重新读取 · 分类 · 社交" -> Res.string.biz_composite_reload_category_social
    "重新读取 · 分类 · 视频" -> Res.string.biz_composite_reload_category_video
    "重新读取 · 分类 · 阅读" -> Res.string.biz_composite_reload_category_reading
    "重新读取 · 分类 · 音频" -> Res.string.biz_composite_reload_category_audio
    "高负载" -> Res.string.biz_policy_smart_high_load
    else -> null
}

private fun label28(text: String): StringResource? = when (text) {
    "0 均衡，1000 省电" -> Res.string.biz_policy_smart_0_balanced_1000_power_saver
    "LITTLE · 小核 · 上限" -> Res.string.biz_composite_little_little_cores_cap
    "刷新率不足" -> Res.string.biz_policy_game_status_refresh_rate_too_low
    "固定" -> Res.string.biz_kin_studio_fixed
    "场景" -> Res.string.biz_policy_cap_scenarios
    "已关闭，等待守护撤回" -> Res.string.biz_policy_game_status_off_waiting_for_the_daemon_to_release
    "已排除 · 专属设置" -> Res.string.biz_composite_excluded_custom_settings
    "当前参数无需更改。" -> Res.string.biz_studio_advice_current_settings_need_no_changes
    "当前模块不支持采样" -> Res.string.biz_main_activity_this_module_does_not_support_sampling
    "当前背景不会改变。" -> Res.string.biz_background_editor_your_current_background_will_not_change
    "提交手动调节 · 均衡？" -> Res.string.biz_composite_submit_manual_tuning_balanced
    "提交手动调节 · 快速？" -> Res.string.biz_composite_submit_manual_tuning_fast
    "提交手动调节 · 性能？" -> Res.string.biz_composite_submit_manual_tuning_performance
    "提交手动调节 · 省电？" -> Res.string.biz_composite_submit_manual_tuning_power_saver
    "提交手动调节 · 社交？" -> Res.string.biz_composite_submit_manual_tuning_social
    "提交手动调节 · 视频？" -> Res.string.biz_composite_submit_manual_tuning_video
    "提交手动调节 · 阅读？" -> Res.string.biz_composite_submit_manual_tuning_reading
    "提交手动调节 · 音乐？" -> Res.string.biz_composite_submit_manual_tuning_music
    "提交状态 · 中度负载？" -> Res.string.biz_composite_submit_changes_for_moderate_load
    "提交状态 · 持续高载？" -> Res.string.biz_composite_submit_changes_for_sustained_high_load
    "提交状态 · 深度空闲？" -> Res.string.biz_composite_submit_changes_for_deep_idle
    "提交状态 · 轻度使用？" -> Res.string.biz_composite_submit_changes_for_light_use
    "无法核验名单或写入结果。请返回并重新扫描，不会自动重发。" -> Res.string.biz_policy_rule_pages_cannot_verify_the_list_or_write_result
    "智能" -> Res.string.biz_kin_studio_smart
    "未找到 Soc 智能限频模块（soc_freqcap）。仅安装 App 不能调频，可先使用只读预览。" ->
        Res.string.biz_module_backend_soc_freqcap_soc_freqcap_was_not_found
    "核心控制" -> Res.string.biz_policy_cap_core_controls
    "深睡状态不完整，请重试" -> Res.string.biz_apps_book_incomplete_deep_sleep_status_try_again
    "温电保护或安全条件未确认，暂不可提交。" -> Res.string.biz_kin_hardware_thermal_battery_or_safety_checks_are_unconfirmed
    "游戏场景" -> Res.string.biz_policy_cap_gaming
    "游戏应用" -> Res.string.biz_policy_cap_games
    "游戏识别" -> Res.string.biz_preferences_game_detection
    "游戏调度" -> Res.string.biz_policy_fas_game_scheduling
    "目标快照已过期，请重新读取。" -> Res.string.biz_kin_advice_target_snapshot_expired_reload_it
    "相机保持" -> Res.string.biz_apps_book_camera_hold
    "示例" -> Res.string.biz_apps_book_demo
    "空闲" -> Res.string.biz_monitor_idle
    "通用" -> Res.string.biz_policy_general
    "重新读取 · 状态 · 高负载" -> Res.string.biz_composite_reload_state_high_load
    "静置档" -> Res.string.biz_dynamic_status_idle_level
    "页面和首页主卡" -> Res.string.biz_paper_rules_page_and_overview_card
    else -> null
}

private fun label29(text: String): StringResource? = when (text) {
    "0 暂停更新，保留已有经验" -> Res.string.biz_policy_smart_0_pauses_updates_and_keeps_past_learning
    "专属设置已保存并核验" -> Res.string.biz_policy_rule_pages_custom_settings_saved_and_verified
    "仅在本机计算，不消耗额度。合并时以明确回答为准。" -> Res.string.biz_studio_prompts_calculated_locally_without_using_quota_explicit_answers
    "其他策略已接管" -> Res.string.biz_policy_game_status_another_policy_is_in_control
    "写入失败" -> Res.string.biz_app_cap_rules_write_failed
    "刷新分类上限" -> Res.string.biz_policy_apps_refresh_category_caps
    "刷新应用列表" -> Res.string.biz_account_panel_refresh_app_list
    "刷新模块能力" -> Res.string.biz_kin_studio_refresh_module_capabilities
    "守护读数已过期或未加载，请保持亮屏并刷新。" -> Res.string.biz_kin_hardware_daemon_readings_are_stale_or_missing_keep
    "小核 / 超大核 / GPU" -> Res.string.biz_policy_apps_little_prime_gpu
    "常态限频中" -> Res.string.biz_snapshot_everyday_caps_active
    "应用通用省电预设？" -> Res.string.biz_composite_apply_the_generic_power_saver_preset
    "强调色" -> Res.string.biz_preferences_accent_color
    "当前模块不支持该选项" -> Res.string.biz_apps_book_this_module_does_not_support_this_option
    "息屏时拉长巡检间隔，减少唤醒" -> Res.string.biz_policy_global_check_less_often_with_the_screen_off
    "提交AI 建议 · 均衡？" -> Res.string.biz_composite_submit_ai_suggestions_balanced
    "提交AI 建议 · 快速？" -> Res.string.biz_composite_submit_ai_suggestions_fast
    "提交AI 建议 · 性能？" -> Res.string.biz_composite_submit_ai_suggestions_performance
    "提交AI 建议 · 省电？" -> Res.string.biz_composite_submit_ai_suggestions_power_saver
    "提交AI 建议 · 社交？" -> Res.string.biz_composite_submit_ai_suggestions_social
    "提交AI 建议 · 视频？" -> Res.string.biz_composite_submit_ai_suggestions_video
    "提交AI 建议 · 阅读？" -> Res.string.biz_composite_submit_ai_suggestions_reading
    "提交AI 建议 · 音乐？" -> Res.string.biz_composite_submit_ai_suggestions_music
    "操作超时，结果未确认，请重新读取" -> Res.string.biz_main_activity_operation_timed_out_result_unconfirmed_reload_the
    "服务仅使用窗口包名、范围与焦点等信号，不采集界面文字。开启后会隐藏最近任务卡片，仍可从桌面进入。" ->
        Res.string.biz_preferences_the_service_uses_window_package_names_bounds
    "未收到完整的模块检查结果，请重新检查。" -> Res.string.biz_module_backend_incomplete_module_check_check_again
    "每行一项 KEY=VALUE" -> Res.string.biz_preferences_one_key_value_per_line
    "永久白名单" -> Res.string.biz_apps_book_permanent_allowlist
    "温电保护、游戏或系统接管中，暂不可提交。" -> Res.string.biz_kin_hardware_thermal_or_battery_protection_a_game_or
    "游戏与帧率" -> Res.string.biz_monitor_games_and_frame_rate
    "游戏免打扰" -> Res.string.biz_apps_book_do_not_disturb_for_games
    "留空清除" -> Res.string.biz_account_panel_leave_blank_to_clear
    "目标有独立豁免策略，不能覆盖。" -> Res.string.biz_guest_quota_this_target_has_a_separate_exemption_that
    "相机使用中" -> Res.string.biz_dynamic_status_camera_in_use
    "移除" -> Res.string.biz_apps_book_remove
    "窗口复核节流" -> Res.string.biz_preferences_limit_window_rechecks
    "策略与读回明细" -> Res.string.biz_dashboard_policy_and_readback_details
    "系统" -> Res.string.biz_policy_rule_pages_system
    "网络不可用，请稍后再试。" -> Res.string.biz_guest_quota_network_unavailable_try_again_later
    "读取" -> Res.string.biz_kin_studio_load
    "轻柔" -> Res.string.biz_motion_gentle
    "重新读取 · 状态 · 中度负载" -> Res.string.biz_composite_reload_state_moderate_load
    "重新读取 · 状态 · 持续高载" -> Res.string.biz_composite_reload_state_sustained_high_load
    "重新读取 · 状态 · 深度空闲" -> Res.string.biz_composite_reload_state_deep_idle
    "重新读取 · 状态 · 轻度使用" -> Res.string.biz_composite_reload_state_light_use
    "项目仓库" -> Res.string.biz_preferences_project_repository
    "高耗电判定" -> Res.string.biz_policy_smart_high_drain_threshold
    else -> null
}

private fun label30(text: String): StringResource? = when (text) {
    "GPU 不支持调节或频点缺失，请重新读取能力。" -> Res.string.biz_kin_hardware_gpu_tuning_is_unsupported_or_steps_are
    "不停止守护，不撤销 Root 授权" -> Res.string.biz_preferences_keep_the_daemon_running_and_retain_root
    "仅点击时执行 cores 与 ktune_info" -> Res.string.biz_policy_cap_run_cores_and_ktune_info_only_when
    "今日服务总额度已用完，北京时间零点重置。" -> Res.string.biz_guest_quota_the_daily_service_quota_is_exhausted_it
    "会话学习" -> Res.string.biz_policy_smart_session_learning
    "写入并核对" -> Res.string.biz_studio_advice_write_and_verify
    "写入并核验" -> Res.string.biz_policy_rule_pages_write_and_verify
    "写入未确认" -> Res.string.biz_main_activity_write_unconfirmed
    "刷新已安装应用" -> Res.string.biz_apps_book_refresh_installed_apps
    "刷新应用与图标" -> Res.string.biz_apps_book_refresh_apps_and_icons
    "单独设置角色与延迟" -> Res.string.biz_policy_cap_set_roles_and_delays_individually
    "只读 · 在策略页切换到智能调度后可调整" -> Res.string.biz_policy_read_only_switch_to_smart_scheduling_in
    "只读预览 · 连接配套模块后可读取画像。" -> Res.string.biz_profile_page_read_only_preview_connect_the_companion_module
    "固定参数" -> Res.string.biz_policy_smart_fixed_settings
    "固定模式" -> Res.string.biz_policy_global_fixed_mode
    "固定限频" -> Res.string.biz_dashboard_fixed_caps
    "多选应用" -> Res.string.biz_apps_book_select_multiple_apps
    "导入" -> Res.string.biz_preferences_import
    "导出" -> Res.string.biz_preferences_export
    "将清除应用内的背景副本和取景设置，保留相册原图。" -> Res.string.biz_wallpaper_page_this_removes_the_background_copy_and_positioning
    "尚未应用" -> Res.string.biz_wallpaper_page_not_applied_yet
    "尚未确认" -> Res.string.biz_policy_rule_pages_not_yet_confirmed
    "应用档位列表格式异常" -> Res.string.biz_app_cap_rules_invalid_app_profile_list_format
    "应用预设 · 已提交" -> Res.string.biz_composite_apply_preset_submitted
    "当前模块未提供动态封顶" -> Res.string.biz_dynamic_status_dynamic_caps_are_unavailable_in_this_module
    "当前芯片使用通用省电档" -> Res.string.biz_policy_cap_this_chipset_uses_the_generic_power_saving
    "按本机在线核心和实际负载选择组合，不固定绑单核。切应用、熄屏、相机或压力过高时交还系统；不改优先级或频率。" ->
        Res.string.biz_policy_cap_select_core_groups_by_online_capacity_and
    "搜索" -> Res.string.biz_policy_rule_pages_search
    "智能温控" -> Res.string.biz_policy_smart_smart_thermal_control
    "智能监控" -> Res.string.biz_policy_smart_monitor
    "智能目标" -> Res.string.biz_frequency_page_smart_targets
    "智能策略" -> Res.string.biz_policy_smart_policy
    "智能设置" -> Res.string.biz_policy_smart_smart_settings
    "智能调度" -> Res.string.biz_dashboard_smart_scheduling
    "未确认此画像的读写能力，请核对配套模块。" -> Res.string.biz_profile_rules_profile_read_and_write_support_unconfirmed_check
    "未读到频率域，请核对模块版本和运行状态。" -> Res.string.biz_frequency_page_no_frequency_domains_found_check_the_module
    "松手更新预览，点击「应用背景」保存。界面会跟随主题增加文字衬底。" -> Res.string.biz_wallpaper_page_release_to_update_the_preview_tap_apply
    "核对完整数据" -> Res.string.biz_studio_advice_review_all_data
    "核对当前模式" -> Res.string.biz_studio_advice_check_current_mode
    "核对日用画像" -> Res.string.biz_profile_page_verify_daily_profile
    "核对采样时效" -> Res.string.biz_studio_advice_check_sample_freshness
    "游戏专属设置" -> Res.string.biz_policy_rule_pages_game_specific_settings
    "状态 · 高负载" -> Res.string.biz_composite_state_high_load
    "由 NoActive 接管" -> Res.string.biz_apps_book_managed_by_noactive
    "示例曲线" -> Res.string.biz_dashboard_sample_chart
    "请更新配套模块" -> Res.string.biz_policy_game_status_update_the_companion_module
    "请求 → 目标" -> Res.string.biz_monitor_requested_target
    "请重新读取配置" -> Res.string.biz_studio_prompts_reload_the_configuration
    "返回目标与选择不符。" -> Res.string.biz_kin_strategy_returned_target_does_not_match_the_selection
    "通用省电" -> Res.string.biz_policy_cap_generic_power_saver
    else -> null
}

private fun label31(text: String): StringResource? = when (text) {
    "0–100 %，-1 跟随预设" -> Res.string.biz_composite_0_100_or_1_to_use_the
    "perf 不可用时回退最忙单核" -> Res.string.biz_policy_global_fall_back_to_the_busiest_core_if
    "仅在本机读取完整 CPU / GPU 频点和写入条件" -> Res.string.biz_kin_studio_read_the_complete_cpu_and_gpu_frequency
    "今日 3 次额度已用完，北京时间零点重置。" -> Res.string.biz_guest_quota_all_3_requests_for_today_are_used
    "保存" -> Res.string.biz_policy_save
    "保持" -> Res.string.biz_apps_book_hold
    "单独编辑、预览和启用" -> Res.string.biz_policy_edit_preview_and_activate_separately
    "只读 · 切回固定限频后可调整，设置已保留" -> Res.string.biz_policy_read_only_switch_back_to_fixed_caps
    "守护未接管亮屏常态，或处于保护中，请稍后再试。" -> Res.string.biz_kin_advice_the_daemon_is_not_controlling_normal_screen
    "将写入当前模块。设备配置或目标已改变时会拒绝提交。" -> Res.string.biz_studio_advice_changes_will_be_written_to_the_current
    "尚无日志。" -> Res.string.biz_preferences_no_logs_yet
    "应用名或包名，留空清除" -> Res.string.biz_apps_book_app_or_package_name_leave_blank_to
    "当前没有有效的守护读回。" -> Res.string.biz_monitor_no_valid_daemon_readback_available
    "批量设置场景" -> Res.string.biz_apps_book_set_scenario_for_selection
    "按负载状态或应用分类调节 CPU / GPU" -> Res.string.biz_studio_tune_cpu_and_gpu_by_load_state
    "无需登录。先采样，再核对发送内容。云端只给建议，确认后才写入。" -> Res.string.biz_studio_no_sign_in_needed_sample_first_and
    "日志可能包含前台应用包名等信息，请在分享前检查内容。" -> Res.string.biz_preferences_logs_may_include_foreground_package_names_and
    "智能调度中" -> Res.string.biz_snapshot_smart_scheduling_active
    "核对目标和采样" -> Res.string.biz_kin_advice_verify_target_and_sample
    "添加应用" -> Res.string.biz_apps_book_add_app
    "状态 · 中度负载" -> Res.string.biz_composite_state_moderate_load
    "状态 · 持续高载" -> Res.string.biz_composite_state_sustained_high_load
    "状态 · 深度空闲" -> Res.string.biz_composite_state_deep_idle
    "状态 · 轻度使用" -> Res.string.biz_composite_state_light_use
    "电量低于此值开始省电" -> Res.string.biz_policy_global_start_saving_power_below_this_level
    "画像上限" -> Res.string.biz_profile_page_profile_caps
    "留空清除筛选" -> Res.string.biz_policy_rule_pages_leave_blank_to_clear_the_filter
    "筛选场景" -> Res.string.biz_apps_book_select_a_scenario
    "系统优化" -> Res.string.biz_policy_global_system_optimization
    "系统接管" -> Res.string.biz_policy_cap_system_control
    "系统版本" -> Res.string.biz_preferences_system_version
    "系统管理" -> Res.string.biz_policy_cap_system_managed
    "系统统计" -> Res.string.biz_policy_global_system_statistics
    "自动避开峰值；没有独立中间区时建议保留自动" -> Res.string.biz_policy_cap_auto_avoids_peak_cores_keep_auto_if
    "请先开启界面动效" -> Res.string.biz_preferences_enable_interface_animations_first
    "请先核对应用场景" -> Res.string.biz_apps_book_check_the_app_scenario_first
    "请切换到目标应用" -> Res.string.biz_account_panel_switch_to_the_target_app
    "请返回重新采样。" -> Res.string.biz_studio_advice_go_back_and_sample_again
    "读取日志" -> Res.string.biz_preferences_load_logs
    "读取背景" -> Res.string.biz_background_editor_load_background
    "读取配置" -> Res.string.biz_preferences_load_configuration
    "读回明细" -> Res.string.biz_frequency_page_readback_details
    "轻度使用" -> Res.string.biz_policy_smart_light_use
    "配置或状态已变化，请重新读取并预览。" -> Res.string.biz_kin_hardware_configuration_or_status_changed_reload_and_preview
    "预览值按频表计算。实际生效的上限请看概览中的节点读回。" -> Res.string.biz_policy_cap_previews_use_the_frequency_table_check_node
    else -> null
}
