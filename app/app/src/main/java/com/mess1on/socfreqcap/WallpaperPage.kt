// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.view.Gravity
import android.view.View
import android.widget.*
import androidx.compose.ui.graphics.asImageBitmap
import com.mess1on.socfreqcap.coui.Picture

internal fun MainActivity.drawWallpaper(){
    val editor=paper
    val current=editor.draft
    val available=editor.busyLabel.isEmpty()
    if(editor.problem.isNotEmpty())note(editor.problem)
    if(current==null){
        if(!available)note(editor.busyLabel+"…")
        card {
            row(this,"选择本机图片","竖版图片更适合整页，横版更适合首页主卡",icon="photo",enabled=available){editor.pick()}
            bodyText(this,"仅在本机生成背景副本，无需 Root 或相册访问权限。不会改动原图、系统壁纸或调度策略。",14)
        }
        if(editor.problem.isNotEmpty())button("清除背景副本",available,true){
            ask("清除应用内的背景副本？","不会删除原图。","清除"){editor.apply(true)}
        }
        return
    }
    section("效果预览",when {
        !available -> "处理中…"
        editor.changed -> "尚未应用"
        else -> "已应用"
    })
    val target = current.style.target
    if (coui && emitCoui(wallpaperPreview(current, hero = target == PaperTarget.HERO))) {
        if (target == PaperTarget.BOTH) emitCoui(wallpaperPreview(current, hero = true))
        note("${current.picture.width} × ${current.picture.height}")
        button("更换图片", available, true) { editor.pick() }
    } else {
        liquidWallpaperPreview(current, available)
    }
    wallpaperOptions(current, available)
}

/** Render only the draft into a bounded thumbnail; saving remains an explicit action. */
private fun MainActivity.wallpaperPreview(current: Paper, hero: Boolean): Picture {
    val display = resources.displayMetrics
    val aspect = if (hero) (resources.configuration.screenWidthDp - 36).coerceIn(180, 620) / 213f
        else display.widthPixels.toFloat() / display.heightPixels.coerceAtLeast(1)
    val w = (640 * aspect).toInt().coerceIn(1, 640)
    val h = (640 / aspect).toInt().coerceIn(1, 640)
    val bitmap = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
    PaperSurface(current, if (hero) accent else bg, hero).apply {
        setBounds(0, 0, w, h)
        draw(Canvas(bitmap))
    }
    return Picture(
        image = bitmap.asImageBitmap(), description = if (hero) PaperTarget.HERO.title else PaperTarget.PAGES.title,
        height = 212, crop = false
    )
}

private fun MainActivity.liquidWallpaperPreview(current: Paper, available: Boolean) {
    val editor = paper
    val display = resources.displayMetrics
    val style = current.style
    val usesPage = style.target != PaperTarget.HERO
    val usesHero = style.target != PaperTarget.PAGES
    // Preserve the actual window and hero aspect ratios, without scaling the real UI or user text.
    val demo=horizontal().apply{gravity=Gravity.CENTER;setPadding(0,dp(2),0,dp(6))}
    val th=dp(212)
    val tw=(th*display.widthPixels.toFloat()/display.heightPixels).toInt().coerceIn(dp(76),dp(140))
    val mini=FrameLayout(this).apply{
        background=round(bg,17);clipToOutline=true
        if(usesPage)addView(PaperView(this@liquidWallpaperPreview,false).also{it.show(current)},FrameLayout.LayoutParams(-1,-1))
    }
    val mw=tw-dp(14)
    val controls=column().apply{setPadding(dp(7),dp(13),dp(7),dp(10))}
    fun tile(h:Int,color:Int):FrameLayout{
        val tile=FrameLayout(this).apply{background=round(color,8);clipToOutline=true}
        controls.addView(tile,lp(-1,h).apply{bottomMargin=dp(5)})
        return tile
    }
    val hero=tile((mw*.58f).toInt(),accent)
    if(usesHero)hero.addView(PaperView(this,true).also{it.show(current)},FrameLayout.LayoutParams(-1,-1))
    hero.addView(label("2.11",15,Color.WHITE,true).apply{gravity=Gravity.CENTER_VERTICAL;setPadding(dp(6),0,0,0)},FrameLayout.LayoutParams(-1,-1))
    val tint=if(usesPage)alphaOf(surface,style.cards/100f) else surface
    for(i in 0..1){
        val block=tile(dp(if(i==0)34 else 53),tint)
        val graph=column().apply{setPadding(dp(6),dp(6),dp(6),0)}
        graph.addView(View(this).apply{background=round(mix(ink,surface,.32f),2)},lp((mw*.45f).toInt(),dp(4)))
        repeat(if(i==0)1 else 3){j->
            graph.addView(View(this).apply{background=round(if(j==1)muted else accent,3)},lp((mw*(.72f-j*.13f)).toInt(),dp(4)).apply{topMargin=dp(6)})
        }
        block.addView(graph)
    }
    mini.addView(controls,FrameLayout.LayoutParams(-1,-2));mini.importantForAccessibility=View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
    demo.addView(mini,lp(tw,th))
    val actions=column().apply{
        background=round(alphaOf(surface,.93f),22)
        setPadding(dp(9),dp(14),dp(9),dp(10))
    }
    actions.addView(label("${current.picture.width} × ${current.picture.height}",13,readableInk,true).apply{gravity=Gravity.CENTER},lp().apply{bottomMargin=dp(12)})
    actions.addView(actionLabel("更换图片",true,available){editor.pick()},lp())
    actions.addView(actionLabel("应用背景",false,available&&editor.changed){editor.apply()},lp().apply{topMargin=dp(9)})
    demo.addView(actions,lp(0,-2,1f).apply{marginStart=dp(18)})
    page.addView(demo,lp().apply{bottomMargin=dp(10)})
}

private fun MainActivity.wallpaperOptions(current: Paper, available: Boolean) {
    val editor = paper
    val display = resources.displayMetrics
    val style = current.style
    val usesPage = style.target != PaperTarget.HERO
    val usesHero = style.target != PaperTarget.PAGES
    card {
        row(this,"应用范围",value=style.target.title,icon="layers",enabled=available){
            choose("应用范围",PaperTarget.entries.map{it.title},style.target.ordinal){editor.update(style.copy(target=PaperTarget.entries[it]))}
        }
        slider(this,"图片不透明度","",style.visible,10..100,unit="%",enabled=available){editor.update(style.copy(visible=it))}
        slider(this,"模糊程度","0 为原图",style.blur,0..24,enabled=available){editor.update(style.copy(blur=it))}
        if(usesPage)slider(this,"卡片不透明度","数值越高，文字背景越实",style.cards,78..100,unit="%",enabled=available){editor.update(style.copy(cards=it))}
    }
    val srcAspect=current.picture.width.toDouble()/current.picture.height
    val pageAspect=display.widthPixels.toDouble()/display.heightPixels
    val heroAspect=(resources.configuration.screenWidthDp-36).coerceIn(180,620)/213.0
    val panX=(usesPage&&srcAspect>pageAspect)||(usesHero&&srcAspect>heroAspect)
    val panY=(usesPage&&srcAspect<pageAspect)||(usesHero&&srcAspect<heroAspect)
    if(panX||panY){
        section("取景位置","等比铺满")
        card {
            if(panX)slider(this,"水平取景","从左至右",style.focusX,0..100,unit="%",enabled=available){editor.update(style.copy(focusX=it))}
            if(panY)slider(this,"垂直取景","从上至下",style.focusY,0..100,unit="%",enabled=available){editor.update(style.copy(focusY=it))}
        }
    }
    note("松手更新预览，点击「应用背景」保存。界面会跟随主题增加文字衬底。")
    if(editor.changed)button("应用背景",available){editor.apply()}
    if(editor.state!=null)button("恢复默认背景",available,true){
        ask("恢复默认背景？","将清除应用内的背景副本和取景设置，保留相册原图。","恢复默认"){editor.apply(true)}
    }
}
