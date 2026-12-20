// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

internal fun MainActivity.studioPicker(s:StudioState){
    fun select(pkg: String) {
        if (route != "ai_pick" || studio !== s || !studioReady || s.hasRequest || profileInFlight()) return
        invalidateProfile(); s.target(pkg); back()
        if (route == "ai" || route == "ai_kin") readScope(s)
    }
    val q=s.filter.trim()
    val matching=installed.filter{(pkg,label)->studioTarget(pkg)&&(pkg.contains(q,true)||label.contains(q,true))}
    card {
        row(this,"整台设备","根据当前调度模式调整",icon="cpu",enabled=studioReady){select("")}
        row(this,if(installed.isEmpty())"读取应用列表" else "刷新应用列表","仅在本机选择，不上传完整列表",icon="app",enabled=studioReady){loadApps()}
        if(!coui && installed.isNotEmpty())row(this,"搜索应用",q.ifBlank{"按名称或包名筛选"},icon="search"){input("搜索应用","留空清除",q){s.filter=it.take(128);s.shown=24;render(false)}}
    }
    if(installed.isEmpty())return
    section("可选应用","${matching.size} 项")
    if(matching.isEmpty())return note("没有符合条件的应用")
    card {(if(coui) matching else matching.take(s.shown)).forEach{(pkg,label)->
        val choose: () -> Unit = { select(pkg) }
        if(!emitCoui(com.mess1on.socfreqcap.coui.Entry(label.ifBlank{pkg},pkg,pkg=pkg,enabled=studioReady,click=choose)))
            row(this,label.ifBlank{pkg},pkg,enabled=studioReady,action=choose)
    }}
    if(!coui && matching.size>s.shown)button("显示更多",secondary=true){s.shown+=24;render()}
}
