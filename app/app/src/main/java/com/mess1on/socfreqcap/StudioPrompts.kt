// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import org.json.JSONObject

internal val intentNames=listOf("日常均衡","省电优先","流畅优先","降温优先")
internal val intentKinds=listOf("balanced","battery","smooth","battery")
internal fun StudioState.prompt():String {
    if(goal.isNotBlank())return goal
    val target=when{gpuOnly->if(pkg.isNotBlank())"只调整这个应用的 GPU 额外上限。" else "只调整 GPU 上限。";pkg.isNotBlank()->"只调整这个应用的额外上限。";strategy=="smart"->"只调整学习和省电偏向。";else->"只调整可用 CPU 簇与 GPU 的上限。"}
    return target+listOf("兼顾轻载续航、启动和滑动响应，不因一次空闲就加大限制。","阅读和聊天时间长，希望温和省电，保留扫码与输入余量。","优先保证滑动和启动流畅，避免过度限频，也不全局拉满。","结合持续负载和温度减少发热，不干预系统热管理。")[preset.coerceIn(0,3)]
}
internal fun MainActivity.studioPrompts(s:StudioState){
    section("内置目标")
    card{intentNames.forEachIndexed{i,name->row(this,name,value=if(i==s.preset&&s.goal.isBlank())"已选" else "",enabled=!s.pending){s.preset=i;s.goal="";s.discard();render()}}}
    section("自定义目标")
    card{bodyText(this,s.prompt());row(this,"编辑目标","最多 160 字，不要填写个人信息",icon="sliders",enabled=!s.pending){
        input("编辑目标","输入调节需求",s.prompt()){v->
            val t=v.trim();if(t.codePointCount(0,t.length)>160||t.toByteArray().size>480||t.any{it!='\n'&&(it.isISOControl()||it.category==CharCategory.FORMAT)})toast("内容过长或含不可用字符")
            else{s.goal=t;s.discard();render()}
        }
    }}
    val local=runCatching{JSONObject(prefs.getString("userGoals","{}")?:"{}")}.getOrDefault(JSONObject())
    section("保存在本机","${local.length()} / 8")
    card {
        local.keys().asSequence().toList().forEach{k->
            row(this,k,local.optString(k),enabled=!s.pending){choose(k,listOf("使用","删除")){i->
                if(i==0){s.goal=local.getString(k);s.discard();render()}
                else ask("删除预设？",k,"删除"){local.remove(k);prefs.edit().putString("userGoals",local.toString()).apply();render()}
            }}
        }
        row(this,"保存当前目标",icon="star",enabled=local.length()<8){input("预设名称","18 字以内"){name->
            val k=name.trim();if(k.length !in 1..18||k in intentNames||local.has(k))toast("名称无效或已使用")
            else{local.put(k,s.prompt());prefs.edit().putString("userGoals",local.toString()).apply();render()}
        }}
    }
    button("完成"){back()}
}
internal fun MainActivity.studioSurvey(s:StudioState){
    val b=s.current?.takeIf{it.smart}?:return note("请返回并读取当前智能调度配置。")
    val names=listOf("日常偏好","滑动和切换应用","持续使用时发热","历史经验占比","学习速度")
    val labels=listOf(listOf("更省电","更流畅"),listOf("偶尔卡顿","经常卡顿","顺畅，想更省电"),listOf("有些热","明显发热"),listOf("自动","不采用","少量","一半","全部"),listOf("暂停","稳健","适中","快速"))
    val values=listOf(listOf(100,-100),listOf(-50,-100,50),listOf(50,100),listOf(-1,0,200,500,1000),listOf(0,80,100,200))
    fun answer(i:Int)=values[i].getOrNull(s.answers[i]-1)
    note("仅在本机计算，不消耗额度。合并时以明确回答为准。")
    card{names.forEachIndexed{i,n->val choices=listOf("保持现状")+labels[i];row(this,n,value=choices[s.answers[i]]){choose(n,choices,s.answers[i]){s.answers[i]=it;s.draft=s.cloudDraft;render()}}}}
    fun review(merge:Boolean){
        val p=if(merge)s.cloudDraft?.changes.orEmpty().toMutableMap() else mutableMapOf()
        val shifts=(0..2).mapNotNull(::answer)
        if(shifts.isNotEmpty())p[BIAS_KEY]=(b.before.getValue(BIAS_KEY)+shifts.sum()).coerceIn(0,1000)
        answer(3)?.let{p[HISTORY_KEY]=it};answer(4)?.let{p[LEARN_KEY]=it}
        val result=p.filter{it.value!=b.before[it.key]}
        if(result.isEmpty())return toast("参数没有变化")
        if(runCatching{b.validate(result)}.isFailure)return toast("请重新读取配置")
        s.draft=StudioDraft(b,"本机问答"+if(merge)"与建议合并" else "",result,true);go("ai_preview","问答预览")
    }
    button("预览问答结果",studioReady){review(false)}
    if(s.cloudDraft!=null)button("与 AI 建议合并",studioReady,true){review(true)}
}
