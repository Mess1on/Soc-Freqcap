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
    check(st.cpuMode()==status.cpuMode()){"调节权限已变化，请刷新"}
    return studioContext(mode,pkg,cfg,studioFields(raw),st.restrictedCpu())
}
internal fun MainActivity.studioRead(s:StudioState){
    val pkg=s.pkg;var read:StudioBase?=null;s.discard();s.current=null
    fetch("核对当前模式",{read=collectStudio(pkg);""}){if(studio===s && pkg==s.pkg){s.current=read;render()}}
}
internal fun MainActivity.studioSample(s:StudioState){
    val base=s.current?:return
    val pkg=base.pkg;val goal=s.prompt();val frame=s.freshFrame()
    val pref=if(s.goal.isEmpty())intentKinds[s.preset] else "balanced"
    val prompt=if(pkg.isEmpty())"读取 CPU、GPU、温度及电量，仅在本机预览。" else "请在开始后切换到 ${studioName(pkg)}，保持前台约 10 秒。采样不会自动上传。"
    ask("采集当前负载？",prompt,"开始"){
        s.discard();val start=SystemClock.elapsedRealtime()
        fetch(if(pkg.isBlank())"读取设备负载" else "请切换到目标应用",{
            base.verify(collectStudio(pkg))
            val values=studioMetrics(if(pkg.isEmpty())api("ai_snapshot") else sample(pkg,true),pkg)
            base.verify(collectStudio(pkg))
            if(base.smart)values.put("current",JSONObject(base.before))
            val ctx=JSONObject(base.context.toString())
            if(pkg.isNotEmpty())ctx.getJSONObject("app").put("package",pkg)
            if(frame!=null)values.put("frameSubmitHz",frame.hz)
            JSONObject().put("requestId",UUID.randomUUID().toString().replace("-",""))
                .put("preference",pref).put("context",ctx).put("goal",goal).put("telemetry",values).toString()
        }){raw->if(s===studio&&s.current===base){s.request=StudioRequest(base,raw,start,frame?.at);go("ai_review","发送前核对")}}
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
        fetch("核对采样时效",{req.verifyTime();req.base.verify(collectStudio(req.base.pkg));""}){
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
                    val draft=req.parse(r);s.discard();s.draft=draft;s.cloudDraft=draft
                    if(draft==null){s.message="当前参数无需更改。";back()}else{back();go("ai_preview","参数预览")}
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
    if(!d.survey && b.smart)button("结合本机问答",!busy,true){go("ai_survey","问答调优")}
    button("确认并应用",studioReady){
        ask("提交 ${changes.size} 项更改？","将写入当前模块。设备配置或目标已改变时会拒绝提交。","应用"){
            var cfg:Fields=emptyMap();var st:Fields=emptyMap()
            fetch("写入并核对",{
                b.verify(collectStudio(b.pkg));api(*b.command(changes))
                cfg=fields(api("conf_sync"));st=fields(api("status"))
                val valid=if(b.smart)changes.all{cfg[it.key]==it.value.toString()}else{
                    val actual=collectStudio(b.pkg);changes.all{actual.before[it.key]==it.value}
                }
                check(valid){"读回不一致，请重新读取"};""
            }){conf=cfg;status=st;s.discard();s.answers.fill(0);s.current=null;s.message="已核对保存值，实际生效以守护回读为准。";while(route.startsWith("ai_")&&history.size>1)back()}
        }
    }
    button("放弃建议",!busy,true){s.discard();back()}
}
