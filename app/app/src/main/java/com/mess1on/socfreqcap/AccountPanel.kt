// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.os.SystemClock
internal fun MainActivity.studioPicker(s:StudioState,fps:Boolean){
    val q=s.filter.trim()
    val matching=installed.filter{(pkg,label)->studioTarget(pkg)&&(pkg.contains(q,true)||label.contains(q,true))}
    card {
        if(!fps)row(this,"整台设备","根据当前调度模式调整",icon="cpu",enabled=!busy){s.target("");back()}
        row(this,if(installed.isEmpty())"读取应用列表" else "刷新应用列表","仅在本机选择，不上传完整列表",icon="app",enabled=studioReady){loadApps()}
        if(!coui && installed.isNotEmpty())row(this,"搜索应用",q.ifBlank{"按名称或包名筛选"},icon="search"){input("搜索应用","留空清除",q){s.filter=it.take(128);s.shown=24;render(false)}}
    }
    if(installed.isEmpty())return
    section("可选应用","${matching.size} 项")
    if(matching.isEmpty())return note("没有符合条件的应用")
    card {(if(coui)matching else matching.take(s.shown)).forEach{(pkg,label)->
        val choose: () -> Unit = {
            if (studioReady && studio === s && route == "ai_pick") {
                if(fps){if(s.fpsPkg!=pkg)s.frame=null;s.fpsPkg=pkg}else s.target(pkg)
                back()
            }
        }
        if(!emitCoui(com.mess1on.socfreqcap.coui.Entry(label.ifBlank{pkg},pkg,pkg=pkg,enabled=studioReady,click=choose)))
            row(this,label.ifBlank{pkg},pkg,enabled=studioReady,action=choose)
    }}
    if(!coui && matching.size>s.shown)button("显示更多",secondary=true){s.shown+=24;render()}
}

internal fun MainActivity.studioFrames(s:StudioState){
    val pkg=s.fpsPkg
    card {
        row(this,if(pkg.isEmpty())"选择采样应用" else studioName(pkg),pkg,icon="app",enabled=studioReady){s.filter="";s.shown=24;go("ai_pick","采样应用","fps")}
    }
    val f=s.frame?.takeIf{it.pkg==pkg}
    if(f!=null){
        section("上次采样",f.backend)
        card {row(this,"帧提交速率", "${f.samples} 个样本", "${f.hz} 次/秒", "pulse")}
        if(SystemClock.elapsedRealtime()-f.at>=300000L)note("该样本已过期，不会附带到 AI 请求。")
    }
    note("开始后请在 5 秒内切换到目标应用，保持画面运动。这里测量的是进程的缓冲区提交速率，并非屏幕实际呈现帧率。")
    button("开始采样",studioReady && studioTarget(pkg)){
        s.frame=null
        fetch("请切换到目标应用",{sample(pkg,false)}){out->
            if(s===studio&&pkg==s.fpsPkg){s.frame=StudioFrame(pkg,out);render()}
        }
    }
}
