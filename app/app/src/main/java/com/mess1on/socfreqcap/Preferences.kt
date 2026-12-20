// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.content.Intent
import android.graphics.Typeface
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.view.Gravity
import android.view.View
import android.widget.ImageView
import androidx.compose.ui.graphics.asImageBitmap
import com.mess1on.socfreqcap.coui.Document
import com.mess1on.socfreqcap.coui.Entry
import com.mess1on.socfreqcap.coui.Picture

internal fun MainActivity.readLogs(){
    val tab=source
    fetch("读取日志",{api("logs",tab,"180")}) { text ->
        if(route=="logs" && source==tab){logs=text;render()}
    }
}
private val logSources=linkedMapOf("all" to "全部","daemon" to "守护","sleep" to "深睡","service" to "看门狗","install" to "安装")
private fun MainActivity.logsPage(){
    card {
        row(this,"日志来源",value=logSources[source].orEmpty(),icon="log",enabled=ready && !busy){
            if(busy)return@row toast("正在读取，请稍后再切换来源")
            choose("日志来源",logSources.values.toList(),logSources.keys.indexOf(source)){
                if(busy || !ready || route!="logs")return@choose
                source=logSources.keys.elementAt(it);logs="";render(false);readLogs()
            }
        }
        toggle(this,"详细日志","仅排查问题时开启",conf["LOG_VERBOSE"]=="1",ready && "LOG_VERBOSE" in conf){save(mapOf("LOG_VERBOSE" to if(it)"1" else "0"))}
        row(this,"导出完整日志","保存到公共下载目录",icon="link",enabled=ready){
            ask("导出日志？","日志可能包含前台应用包名等信息，请在分享前检查内容。","导出"){
                fetch("导出日志",{api("log_export").also{check(it.startsWith("OK /")){"未收到文件路径"}}}){showText("保存位置",it.drop(3))}
            }
        }
    }
    section("最近记录",if(ready)"每个来源至多 180 行" else "")
    if(logs.isBlank() || !ready)note("尚无日志。") else card {
        if(emitCoui(Document(logs.takeLast(30000))))return@card
        val v=label(logs.takeLast(30000),12,ink).apply{
            typeface=Typeface.MONOSPACE;setTextIsSelectable(true);setLineSpacing(dp(3).toFloat(),1f);setPadding(dp(15),dp(16),dp(15),dp(16))
        };addView(v,lp())
    }
}
private fun MainActivity.appearance(){
    val scheme=listOf("auto","light","dark");val labels=listOf("跟随系统","浅色","深色")
    val at=scheme.indexOf(prefs.getString("scheme","auto")).coerceAtLeast(0)
    val accents=listOf("海湾蓝","松石绿","鸢尾紫")
    section("界面风格")
    stylePicker()
    section("色彩与背景")
    card {
        row(this,"显示模式",value=labels[at],icon="sun"){
            choose("显示模式",labels,at){prefs.edit().putString("scheme",scheme[it]).apply();redress()}
        }
        val idx=prefs.getInt("color",0).coerceIn(0,2)
        row(this,"强调色",value=accents[idx],icon="spark",tint=accent){
            choose("强调色",accents,idx){prefs.edit().putInt("color",it).apply();redress()}
        }
        row(this,"自定义背景","本机图片 · 取景与模糊",paper.state?.style?.target?.title?:"默认","photo", link = true){paper.open()}
    }
    section("动效")
    card {
        toggle(this,"界面动效","底栏滑行、内容过渡与面板动画",prefs.getBoolean("motion",true)){
            applyMotion(it)
            render()
        }
        row(this,"动效强度",when {
            !prefs.getBoolean("motion",true)->"请先开启界面动效"
            !motion->"系统已关闭动画"
            else->"选中即可预览，无需重启"
        },level.title,"sliders",enabled=motion){
            choose("动效强度",MotionLevel.entries.map{it.title},level.ordinal){
                changeLevel(MotionLevel.entries[it])
                render(direction=1)
            }
        }
    }
    note("轻柔的移动距离最短，均衡适合日常切换，灵动的滑行更明显。液态玻璃可单独关闭。")
}
private fun MainActivity.accessPage(){
    val label=if(BuildConfig.SOC_PREVIEW)"预览版未启用" else when(GameWatchService.authorization(this)){
        null->"权限状态未知";false->"未授权";true->if(GameWatchService.connected)"已连接" else "已授权，未连接"
    }
    card {
        row(this,"无障碍服务",value=label,icon="shield")
        if(!BuildConfig.SOC_PREVIEW){
            row(this,"最近识别",GameWatchService.lastPkg(this@accessPage).ifEmpty{"暂无有效记录"})
            row(this,"系统无障碍设置",icon="link"){
                runCatching{startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))}.onFailure{toast("请手动打开系统无障碍设置")}
            }
            toggle(this,"辅助前台识别","允许守护使用本机窗口提示",conf["FG_ACC"]=="1",ready && "FG_ACC" in conf){save(mapOf("FG_ACC" to if(it)"1" else "0"))}
        }
        toggle(this,"窗口复核节流","减少不必要的前台轮询",conf["PROBE_CADENCE"]=="1",ready && "PROBE_CADENCE" in conf){save(mapOf("PROBE_CADENCE" to if(it)"1" else "0"))}
    }
    note(if(BuildConfig.SOC_PREVIEW)"独立包不注册第二套游戏识别服务，不影响原版的授权。" else "服务仅使用窗口包名、范围与焦点等信号，不采集界面文字。开启后会隐藏最近任务卡片，仍可从桌面进入。")
}
private fun MainActivity.manage(){
    val s=status;val paused=s["paused"]=="1";val safe=s["safemode"]=="1"
    section("运行状态",if(connected)s.summary() else "未连接")
    card {
        row(this,"模块位置",rootDir?:"未连接",icon=if(coui)"folder" else "cpu")
        row(this,"重新检测",icon="refresh"){requestConnection()}
        if(BuildConfig.SOC_PREVIEW && !demo)row(this,"断开并预览","不停止守护，不撤销 Root 授权",icon="moon",enabled=!busy){resetPreview()}
    }
    section("运行控制")
    card {
        val op=when{safe->"退出安全模式";paused->"恢复守护";else->"暂停守护"}
        row(this,op,icon=if(paused||safe)"play" else "pause",enabled=ready && !(paused&&s["alive"]=="1")){
            ask("$op？",when{safe->"清除短启动计数。如果未暂停，守护将重新启动。";paused->"恢复模块调度，应用已保存的策略。";else->"撤回模块持有的限制，直到你手动恢复。"},op){
                mutate(op,when{safe->"safemode_off";paused->"resume";else->"pause"})
            }
        }
        row(this,"重启守护","本次运行的统计会清零",icon="refresh",enabled=ready&&!paused&&!safe){
            ask("重启守护？","仅重启模块进程，不重启手机。","重启"){mutate("重启守护","restart")}
        }
    }
    section("配置")
    card {
        undo?.let{(old,expected)->row(this,"撤销上次配置",old.keys.joinToString("、"),icon=if(coui)"undo" else "clock",enabled=ready){
            if(!expected.all{conf[it.key]==it.value})toast("设置已经改变，无法撤销")else ask("撤销上次设置？","只恢复列出的手动参数，不恢复已被清理的 AI 覆盖。","恢复"){save(old){undo=null}}
        }}
        row(this,"导出配置","复制手动参数，不包含名单",enabled=ready,icon=if(coui)"copy" else "log"){
            fetch("读取配置",{api("conf_export")}){showText("导出配置",it)}
        }
        row(this,"导入配置",enabled=ready,icon=if(coui)"import" else "layers"){
            input("导入配置","每行一项 KEY=VALUE") {raw->
                val lines=raw.lines().map{it.trim()}.filter{it.isNotEmpty()&&!it.startsWith('#')&&!it.startsWith("gov_locked=")}
                val keys=lines.map{it.substringBefore('=')}
                if(raw.length>40000 || lines.size !in 1..300 || keys.distinct().size!=keys.size || keys.any{it !in conf||!it.matches(Regex("[A-Z][A-Z0-9_]*"))} || lines.any{'=' !in it})toast("存在重复、未知或格式不符的配置项")
                else {
                    val selected=if(restrictedCpu) lines.filter {
                        status.restrictedConfigAllowed(it.substringBefore('='),it.substringAfter('=')) &&
                            (it!="FAS_ENABLED=1" || "FAS_OBSERVE=1" in lines || conf["FAS_OBSERVE"]=="1")
                    } else lines
                    val notice=if(restrictedCpu) "仅导入${if(downOnlyCpu) "本机各簇 CPU Max、" else ""}GPU 和通用设置。已跳过 ${lines.size-selected.size} 项。" else "将替换对应参数，可能改变调度模式和已授权策略。建议先导出备份。"
                    if(selected.isEmpty())toast("没有适用的配置项")
                    else ask("导入 ${selected.size} 项配置？",notice,"导入"){
                        mutate("导入配置","conf_import_many",*selected.toTypedArray()){policyData.drafts.clear();policyData.clearCategories()}
                    }
                }
            }
        }
        row(this,"恢复默认配置",icon=if(coui)"reset" else "power",enabled=ready,tint=danger){
            ask("恢复默认配置？","这会重置手动策略、分应用档位、分类和深睡名单，并清除 AI 覆盖等记录，不能撤销。不会自动解除暂停或安全模式。","恢复默认"){
                mutate("恢复默认","reset_all"){policyData.drafts.clear();policyData.clearCategories()}
            }
        }
    }
}
internal fun MainActivity.drawSettings(){
    when(route){
        "theme"->appearance()
        "wallpaper"->drawWallpaper()
        "logs"->logsPage()
        "access"->accessPage()
        "manage"->manage()
        "about"->{
            val appName=getString(R.string.app_name)
            val versionText="v${BuildConfig.VERSION_NAME} · ${BuildConfig.VERSION_CODE}"
            card {
                if(emitCoui(Entry(title=appName,summary=versionText,pkg=packageName)))return@card
                gravity=Gravity.CENTER_HORIZONTAL
                setPadding(dp(16),dp(14),dp(16),dp(14))
                if(pagePaper==null)background=round(mix(surface,accent,if(dark).16f else .09f),24)
                addView(ImageView(this@drawSettings).apply {
                    setImageResource(R.mipmap.ic_launcher_round)
                    importantForAccessibility=View.IMPORTANT_FOR_ACCESSIBILITY_NO
                },lp(dp(48),dp(48)))
                addView(label(appName,22,ink,true).apply{
                    gravity=Gravity.CENTER;setTypeface(Typeface.DEFAULT,Typeface.BOLD)
                },lp().apply{topMargin=dp(4)})
                addView(label(versionText,14,muted).apply{
                    gravity=Gravity.CENTER
                },lp().apply{topMargin=dp(4)})
            }
            section("应用设置")
            card {
                row(this,"设置","常规偏好与权限",icon="gear", link = true){go("settings","设置")}
                row(this,"主题设置","配色、壁纸与动效",icon="sun", link = true){go("theme","主题设置")}
            }
            section("版本")
            card {
                row(this,"系统版本",value="Android ${Build.VERSION.RELEASE}")
                row(this,"模块信息",value=if(connected)status["ver"].orEmpty() else "未连接",enabled=connected){
                    fetch("读取模块信息",{callAbout()}){showText("模块信息",it)}
                }
            }
            section("项目与支持")
            card {
                row(this,"项目仓库","梦笙 Mess1on & Ktwo",icon="link"){
                    runCatching{startActivity(Intent(Intent.ACTION_VIEW,Uri.parse("https://github.com/Mess1on/Soc-Freqcap")))}.onFailure{toast("未找到浏览器")}
                }
                row(this,"支持作者",icon=if(coui)"heart" else "star", link = true){go("support","支持作者")}
            }
            note("控制台不包含守护。模块安装、升级、停用和卸载均由模块管理器完成。")
        }
        "support"->{
            for((name,src) in listOf("微信" to R.drawable.reward_wechat,"支付宝" to R.drawable.reward_alipay)){
                section(name)
                if(coui){
                    val bitmap=android.graphics.BitmapFactory.decodeResource(resources,src)
                    if(bitmap!=null)emitCoui(Picture(bitmap.asImageBitmap(),"$name 收款码",244))
                }else card{addView(ImageView(this@drawSettings).apply{setImageResource(src);contentDescription="$name 收款码";scaleType=ImageView.ScaleType.FIT_CENTER},lp(-1,dp(244)).apply{topMargin=dp(12);bottomMargin=dp(12)})}
            }
        }
        "settings"->{
            section("外观")
            card {
                row(this,"主题设置",value=if(dark)"深色" else "浅色",icon="sun", link = true){go("theme","主题设置")}
                row(this,"自定义背景",if(paper.state==null)"未设置" else "已设置",icon="photo", link = true){paper.open()}
            }
            section("常规与权限")
            card {
                row(this,"游戏识别",icon="shield", link = true){go("access","游戏识别")}
                row(this,"后台与休眠",icon="moon", link = true){go("sleep","后台与休眠")}
                row(this,"AI 调节额度",value=guestUsage.text(),icon="chart", link = true){go("quota","AI 调节额度")}
                row(this,"守护与配置","运行控制、备份和恢复",icon=if(coui)"power" else "sliders", link = true){go("manage","守护管理")}
                row(this,"运行日志",icon="log", link = true){go("logs","运行日志")}
            }
        }
    }
}
private fun MainActivity.callAbout()=if(ready)api("about")else "模块已停用，未调用后端"
