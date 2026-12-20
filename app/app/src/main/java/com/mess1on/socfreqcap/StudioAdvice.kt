// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.os.SystemClock
import org.json.JSONObject
import java.util.UUID

private fun MainActivity.collectStudio(pkg:String):StudioBase {
    val mode=api("ai_mode").trim()
    check(mode==conf["STRATEGY"]){"模式已改变，请刷新"}
    val cfg=fields(api("conf_get"))
    val raw=if(pkg.isBlank())api("ai_context") else api("ai_context",pkg)
    val st=fields(api("status"))
    check(st.cpuMode()==status.cpuMode() && st.kinEnabled(mode)) { "调节权限已变化，或正在交权、保护中，请刷新。" }
    val frame=requireKinFrame(st,studioFields(api(KinApi.CONTEXT)),mode)
    if (pkg.isNotEmpty() || mode=="cap") {
        check(kinHardware(frame,st).domains["gpu"]?.writable==true) { "GPU 通道未授权或读回不完整。" }
    }
    return studioContext(mode,pkg,cfg,studioFields(raw),st.restrictedCpu(),st)
}
internal fun MainActivity.studioRead(s:StudioState){
    if (!studioReady || s!==studio || s.hasRequest || !status.kinEnabled(s.strategy)) return
    if (!s.extra && policyData.hint("cfg_learn").isNotEmpty()) return toast("请先保存或撤销学习草稿。")
    val pkg=s.pkg;var read:StudioBase?=null;s.discard();s.current=null
    val at=SystemClock.elapsedRealtime()
    fetch("核对当前模式",{
        val value=collectStudio(pkg)
        check(!value.smart || conf.learningReading()==value.before) { "已保存参数发生变化，请刷新。" }
        read=value;""
    }) { if(studio===s && pkg==s.pkg) { s.current=read; s.readAt=at; render() } }
}
internal fun MainActivity.studioSample(s:StudioState){
    val base=s.current?:return
    val pkg=base.pkg;val goal=s.prompt()
    val pref=s.preference()
    if (!studioReady || s !== studio || s.hasRequest || !guestUsage.canSend(false)) return
    if (SystemClock.elapsedRealtime()-s.readAt !in 0L until 300000L) return toast("基线已过期，请刷新。")
    val prompt=if(pkg.isEmpty())"读取 CPU、GPU、温度及电量，仅在本机预览。" else "请在开始后切换到 ${studioName(pkg)}，保持前台约 10 秒。采样不会自动上传。"
    ask("采集当前负载？",prompt,"开始"){
        if (!started || !studioReady || studio !== s || s.current !== base || s.hasRequest) return@ask
        s.discard();val start=SystemClock.elapsedRealtime()
        fetch(if(pkg.isBlank())"读取设备负载" else "请切换到目标应用",{
            // A selected app can own a stricter cap while it is foreground. Sampling
            // is read-only. Revalidate the CAS and authorization back in the controller
            // before sending (studioReview) and again before the single write.
            if (pkg.isEmpty()) base.verify(collectStudio(pkg))
            val values=studioMetrics(if(pkg.isEmpty())api("ai_snapshot") else sampleWorkload(pkg),pkg)
            if (pkg.isEmpty()) base.verify(collectStudio(pkg))
            if(base.smart)values.put("current",JSONObject(base.before))
            val ctx=JSONObject(base.context.toString())
            if(pkg.isNotEmpty())ctx.getJSONObject("app").put("package",pkg)
            JSONObject().put("requestId",UUID.randomUUID().toString().replace("-",""))
                .put("preference",pref).put("context",ctx).put("goal",goal).put("telemetry",values).toString()
        }){raw->if(s===studio&&s.current===base){s.request=StudioRequest(base,raw,start);go("ai_review","发送前核对")}}
    }
}
internal fun MainActivity.studioReview(s:StudioState){
    val req=s.request?:return note("请返回重新采样。")
    val payload=JSONObject(req.raw);val values=payload.getJSONObject("telemetry")
    section("本次样本",req.base.title)
    card {
        if(req.base.pkg.isNotEmpty())row(this,"目标应用",req.base.pkg,icon="app")
        for((k,info) in studioMetrics)if(values.has(k))row(this,info.first,value=values.get(k).toString()+info.second)
        row(this,"核对完整数据","不包含额外的安装随机标识",icon="log"){showText("请求预览",payload.toString(2))}
    }
    note("发送至原项目服务：设备、频点、配置、负载与目标描述，单应用时还包含所选包名。附加安装随机标识用于计额。有效建议占用当日额度，不会自动写入。")
    if(s.message.isNotBlank())note(s.message)
    if(!guestUsage.canSend(s.pending))note("今日额度已用完，北京时间 00:00 重置。")
    button(if(s.pending)"按原请求重试" else "发送并生成建议",studioReady && guestUsage.canSend(s.pending)){
        if(!guestUsage.canSend(s.pending)){render();return@button}
        val at=s.readAt
        fetch("核对采样时效",{
            req.verifyTime(); req.base.verify(collectStudio(req.base.pkg)); req.verifyTime()
            check(SystemClock.elapsedRealtime()-at in 0L until 300000L) { "基线已过期，请放弃本次请求并刷新。" }
            ""
        }){
            if(s.request!==req || s!==studio || !started)return@fetch
            if(!guestUsage.canSend(s.pending)){render();return@fetch}
            s.pending=true
            guestTune(payload){r->
                if(studio!==s||req!==s.request)return@guestTune
                if(!r.optBoolean("ok")){
                    val code=r.optString("error")
                    s.pending=canRetryGuest(code)
                    if(!s.pending)s.request=null
                    s.message=guestError(code)+if(s.pending)" 重试会沿用原请求。" else ""
                    if(s.pending)render() else back()
                }else{
                    val result=runCatching { req.parse(r) }
                    val draft=result.getOrNull()
                    s.discard();s.draft=draft;s.cloudDraft=draft
                    if(draft==null){
                        s.message=if(result.isFailure) "建议格式或授权范围不匹配，未写入。" else "无需变更或建议超出保护范围，未写入。"
                        back()
                    } else { back(); go("ai_preview","参数预览") }
                }
            }
        }
    }
    button("放弃本次请求",!busy,true){s.discard();back()}
}
internal fun MainActivity.studioPreview(s:StudioState){
    val d=s.draft?:return note("预览无效，请重新采样。")
    val b=d.base;val changes=d.changes
    section(if(b.pkg.isBlank())"整台设备" else studioName(b.pkg),b.title)
    card {
        bodyText(this,d.summary)
        for((k,v) in changes){row(this,b.allowed.getValue(k).title,value=b.display(k,b.before.getValue(k))+" → "+b.display(k,v))}
    }
    if (b.smart && (changes[BIAS_KEY] ?: b.before.getValue(BIAS_KEY)) > 500)
        note("省电偏移超过 500，可能明显降低亮屏响应，请核对预览。")
    if(!d.survey && b.smart)button("结合本机问答",!busy,true){go("ai_survey","问答调优")}
    button("确认并应用",studioReady){
        ask("提交 ${changes.size} 项更改？","将写入当前模块。设备配置或目标已改变时会拒绝提交。","应用"){
            if (!started || !studioReady || route!="ai_preview" || studio!==s || s.draft!==d || s.current!==b) return@ask
            val at=s.readAt
            val expected=b.before+changes
            var cfg:Fields=emptyMap();var st:Fields=emptyMap()
            s.discard(); s.current=null; s.answers.fill(0); undo=null
            s.message="本次预览已失效，请重新读取并核对结果。"
            fetch("写入并核对",{
                val fresh=collectStudio(b.pkg)
                b.verify(fresh)
                val bias=changes[BIAS_KEY]
                if (bias!=null && !d.explicitBias) {
                    check(safeBias(b.before.getValue(BIAS_KEY),bias,fresh.alpha)) { "当前偏向已变化，请重新预览。" }
                }
                check(SystemClock.elapsedRealtime()-at in 0L until 300000L) { "快照已过期，请重新读取。" }
                val command=fresh.command(changes)
                try {
                    api(*command)
                    cfg=fields(api("conf_get")); st=fields(api("status"))
                    val strategy = if (b.mode == "smart") "1" else "0"
                    check(cfg["STRATEGY"] == b.mode && st["strat"] == strategy)
                    if (b.smart) check(cfg.learningReading()==expected)
                    else check(collectStudio(b.pkg).before==expected)
                } catch(e:Exception) {
                    error("${e.message.orEmpty().take(100)} 保存结果未确认，请刷新核对，不要重复提交。")
                }
                ""
            }) {
                conf=cfg; status=st
                s.message=when {
                    !b.smart -> "已核对保存值，实际生效以守护回读为准。"
                    st.learningMatches(cfg) -> "学习参数已保存，守护读回一致。"
                    else -> "学习参数已保存，尚未确认守护加载。请稍后刷新。"
                }
                while(route in listOf("ai_preview","ai_survey","ai_review") && history.size>1) back()
            }
        }
    }
    button("放弃建议",!busy,true){s.discard();back()}
}
