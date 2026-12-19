// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

internal fun MainActivity.globalPage() {
    val f = PolicyForm(this, ready && !demo)
    if (downOnlyCpu) note("CPU 仅下压 Max。Min、WALT 和调速器由系统管理。")
    else if (restrictedCpu) note("CPU 与 WALT 只读。旧辅助调速参数保留，不参与调节。")
    else section("辅助调速器", if (pSmart) "智能模式暂停" else "固定模式")
    if (!restrictedCpu) card {
        val limiter = f.on("LIMITER", 0) && f.on("LIMITER_APPS", 1)
        toggle(this, "辅助调速器", "持续轻载且频率偏高时试降一档；游戏、相机、智能模式和充电时暂停", limiter,
            f.canEdit && "LIMITER" in conf) { on ->
            if (on) {
                f.put("LIMITER", "1", "0")
                f.put("LIMITER_APPS", "1", "1")
            } else f.put("LIMITER", "0", "0")
            render()
        }
        if ("LIMITER_SAMPLE" in conf) {
            val options=listOf("系统统计","最忙单核","perf 事件")
            val current=f.n("LIMITER_SAMPLE",3)-1
            row(this,"采样方式","perf 不可用时回退最忙单核",options.getOrNull(current)?:"未知",enabled=f.canEdit){
                choose("采样方式",options,current){i->f.stage("LIMITER_SAMPLE",i+1,3)}
            }
        }
        if (status["lim"].orEmpty().isNotEmpty())
            row(this, "当前回读", status["lim"].orEmpty(), status["lmsrc"].orEmpty(), icon = "info")
    }
    section("低电与夜间")
    card {
        f.flag(this, "AUTO_BATT", "低电自动省电", "按电量阈值收紧封顶", 1)
        f.bar(this, "BATT_LOW", "低电阈值", 5..30, 20, "%", "电量低于此值开始省电")
        f.bar(this, "BATT_CRIT", "极低电阈值", 1..20, 10, "%", "必须低于低电阈值")
        f.bar(this, "BATT_CRIT_CUT", "极低电收紧", 0..30, 10, "%", "叠加收紧，受总闸限制")
        f.flag(this, "QUIET_NIGHT", "夜间安静", "息屏时拉长巡检间隔，减少唤醒", 1)
        f.bar(this, "QUIET_NIGHT_S", "夜间巡检间隔", 60..1800, 300, " 秒")
        f.bar(this, "QUIET_NIGHT_START", "夜间开始", 0..23, 0, " 时")
        f.bar(this, "QUIET_NIGHT_END", "夜间结束", 0..23, 7, " 时")
    }
    if (!capOnly) section("系统优化")
    if (!capOnly) card {
        f.flag(this, "SYS_TUNE", "WiFi / 网络 / 内存调优", "默认关闭，使用原厂设置", 0)
        f.flag(this, "BOOT_TRIM", "开机精简", "停调试与遥测服务，减少后台扫描", 0)
        f.flag(this, "BG_TRIM", "后台内存回收", "定期释放页缓存，不杀进程", 0)
        f.bar(this, "BG_TRIM_INTERVAL", "回收间隔", 30..600, 90, " 秒")
    }
    f.finish(if(f.n("BATT_CRIT",10)>=f.n("BATT_LOW",20)) "极低电阈值必须小于低电阈值" else null)
}

