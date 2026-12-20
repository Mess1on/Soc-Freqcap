// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.os.Build
import android.text.TextUtils
import android.view.View
import android.widget.LinearLayout

internal fun MainActivity.tabSection(title: String, top: Int = 0, bottom: Int = 6) {
    val h=label(title,14,readableInk,true).apply {
        if(Build.VERSION.SDK_INT>=28)isAccessibilityHeading=true
        if(pagePaper!=null){
            background=round(alphaOf(bg,.88f),12)
            setPadding(dp(10),dp(5),dp(10),dp(5))
        }
    }
    page.addView(h,lp(-2,-2).apply {
        marginStart=dp(4);topMargin=dp(top);bottomMargin=dp(bottom)
    })
}

internal fun MainActivity.drawFeatures(){
    card {
        row(this,"AI 调节","学习参数、智能策略、应用分类和性能配置",icon="spark",link=true){go("ai","AI 调节")}
    }
    if(!ready) {
        card {
            row(this,when { demo->"只读预览";connected->"模块已停用";else->"模块未连接" },
                if(demo)"示例数据，不写入设备" else currentError.take(72),
                if(connected)"" else "连接",icon="info",action=if(connected)null else ({requestConnection()}))
        }
    }
    val config=resources.configuration
    val groups=featureGroups(conf["STRATEGY"],capOnly,restrictedCpu,status.systemCpu(),frequencyTitle,policyData.hint("cfg_freq"))
    val columns=TabLayout.columns(config.screenWidthDp,config.fontScale)
    for((index,group) in groups.withIndex()){
        if(coui)section(group.name) else tabSection(group.name,if(index==0)4 else 16,8)
        if(coui || columns==1){
            card {
                group.items.forEach { item ->
                    val icon=when {
                        coui && item.route=="energy" -> "energy"
                        coui && item.route=="threads" -> "threads"
                        else -> item.icon
                    }
                    row(this,item.title,item.detail,icon=icon,link=true){go(item.route,item.title)}
                }
            }
            continue
        }
        for((line,pair) in group.items.chunked(2).withIndex()){
            val strip=horizontal().apply {isBaselineAligned=false}
            for((slot,item) in pair.withIndex()){
                val tile=featureTile(item)
                strip.addView(tile,lp(0,-1,1f).apply{if(slot>0)marginStart=dp(8)})
            }
            if(pair.size==1)strip.addView(View(this),lp(0,0,1f).apply{marginStart=dp(8)})
            page.addView(strip,lp().apply{if(line>0)topMargin=dp(8)})
        }
    }
}

private fun MainActivity.featureTile(item:Feature):LinearLayout {
    val tile=LiquidGroup(this).apply {
        foreground=pressed(radius=24)
        setPadding(dp(14),dp(12),dp(14),dp(12))
        isFocusable=true;contentDescription="${item.title}，${item.detail}"
        setOnClickListener { go(item.route,item.title) }
    }
    val top=horizontal()
    top.addView(SymbolView(this,item.icon,accent,24),lp(dp(24),dp(24)))
    top.addView(View(this),lp(0,0,1f))
    top.addView(SymbolView(this,"right",muted,20).apply {
        if(resources.configuration.layoutDirection==View.LAYOUT_DIRECTION_RTL)scaleX=-1f
    },lp(dp(24),dp(24)))
    tile.addView(top,lp())
    tile.addView(label(item.title,16,ink,true).apply{
        importantForAccessibility=View.IMPORTANT_FOR_ACCESSIBILITY_NO
        maxLines=2;ellipsize=TextUtils.TruncateAt.END
    },lp().apply{topMargin=dp(6)})
    tile.addView(label(item.detail,12,muted).apply{
        importantForAccessibility=View.IMPORTANT_FOR_ACCESSIBILITY_NO
        maxLines=2;ellipsize=TextUtils.TruncateAt.END
        setLineSpacing(dp(2).toFloat(),1f)
    },lp().apply{topMargin=dp(6)})
    return tile
}
