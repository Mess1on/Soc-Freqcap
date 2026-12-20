// SPDX-License-Identifier: Apache-2.0
// Copyright 2025, compose-coui-ui contributors. Modified for Android Views.
package com.mess1on.socfreqcap

import android.graphics.*
import android.graphics.drawable.ColorDrawable
import android.view.MotionEvent
import android.view.View
import android.widget.Switch
import android.widget.SeekBar

// 只用于液态玻璃原生页面。COUI 的开关与滑条由 coui-preference 提供。
internal fun MainActivity.styleSwitch(): Switch = if (glass) StyledSwitch(this) else Switch(this)
internal fun MainActivity.styleSeek(): SeekBar = if (glass) StyledSeek(this) else SeekBar(this)

private class ControlSlot(val w:Int,val h:Int,val side:Int=0):ColorDrawable(Color.TRANSPARENT){
    override fun getIntrinsicWidth()=w
    override fun getIntrinsicHeight()=h
    override fun getPadding(out:Rect):Boolean {out.set(side,0,side,0);return side>0}
}
private class ControlFinish(val ui:MainActivity){
    val d=ui.resources.displayMetrics.density
    val rail=if(ui.dark)0x5c787880 else 0x33787878
    private val p=Paint(Paint.ANTI_ALIAS_FLAG)
    fun bar(c:Canvas,l:Float,r:Float,h:Float,color:Int,stroke:Float=0f){
        p.color=color;p.style=if(stroke>0) Paint.Style.STROKE else Paint.Style.FILL
        p.strokeWidth=stroke;c.drawRoundRect(l,-h,r,h,h,h,p)
    }
}
private class StyledSwitch(val ui:MainActivity):Switch(ui){
    private val f=ControlFinish(ui)
    private val marker=ControlSlot(ui.dp(20),ui.dp(24))
    private val press=PressBubble(this,ui)
    private val bubble=TrackLens(ui)
    override fun dispatchTouchEvent(event:MotionEvent):Boolean{if(ui.glass)press.wave(event);return super.dispatchTouchEvent(event)}
    override fun onDetachedFromWindow(){press.clear();super.onDetachedFromWindow()}
    init{
        background=null;showText=false;gravity=android.view.Gravity.CENTER_VERTICAL
        val pad=ui.dp(13);setPadding(pad,0,pad,0)
        switchMinWidth=ui.dp(64);thumbTintList=null;trackTintList=null
        thumbDrawable=marker;trackDrawable=ControlSlot(switchMinWidth,ui.dp(28),ui.dp(12))
    }
    override fun draw(c:Canvas){
        if(!ui.motion && !isPressed)jumpDrawablesToCurrentState()
        super.draw(c)
        val save=c.save();c.translate(width*.5f,height*.5f);c.scale(f.d,f.d)
        val travel=marker.w*.5f/f.d
        val x=((marker.bounds.exactCenterX()-width*.5f)/f.d).coerceIn(-travel,travel)
        val a=(1+x/travel*(if(layoutDirection==View.LAYOUT_DIRECTION_RTL)-1 else 1))*.5f
        val col=mix(f.rail,if(ui.dark)0xff30d158.toInt() else 0xff34c759.toInt(),a)
        val opacity=(Color.alpha(f.rail)/255f)*(1f-a)+a
        val track=alphaOf(col,opacity*(if(isEnabled)1f else .42f))
        f.bar(c,-32f,32f,14f,track)
        if(isEnabled && isFocused)f.bar(c,-33f,33f,15f,ui.accent,1.3f)
        bubble.draw(c,press,x,32f,x,track,track,true,isEnabled)
        c.restoreToCount(save)
    }
}
private class StyledSeek(val ui:MainActivity):SeekBar(ui){
    private val f=ControlFinish(ui)
    private val inset=ui.dp(20)
    private val press=PressBubble(this,ui)
    private val bubble=TrackLens(ui)
    private var lastTarget=Float.NaN
    private var releasing=false
    private var carry:LiquidMotion?=null
    private fun fraction():Float{
        val low=if(android.os.Build.VERSION.SDK_INT>=26)min else 0
        return ((progress-low).toFloat()/(max-low).coerceAtLeast(1)).coerceIn(0f,1f)
    }
    private fun sync(){
        val next=fraction()
        if(!lastTarget.isFinite() || !isEnabled || !ui.motion)press.clear(next)
        else if(lastTarget!=next)press.follow(next)
        lastTarget=next
    }
    override fun dispatchTouchEvent(event:MotionEvent):Boolean{
        sync();press.wave(event)
        val epoch=ui.epoch
        releasing=event.actionMasked==MotionEvent.ACTION_UP && isEnabled && ui.motion
        try{
            val handled=super.dispatchTouchEvent(event)
            val state=carry
            if(state==null){
                sync()
                if(!handled && event.actionMasked==MotionEvent.ACTION_DOWN)press.clear(fraction())
            }else if(ui.epoch==epoch && ui.motion && ui.glass && contentDescription!=null){
                // 策略页会在 onStopTrackingTouch 中同步 render()。只把数值交给同页同一条，
                // 不延迟保存、不再触发监听器，也不把旧 View 留在页面中。
                val next=findReplacement(ui.page)
                if(next!=null){
                    next.lastTarget=next.fraction();next.press.resume(state,next.lastTarget)
                }
            }
            return handled
        }finally{releasing=false;carry=null}
    }
    private fun findReplacement(view:View):StyledSeek?{
        if(view is StyledSeek && view!==this && view.isEnabled && view.contentDescription==contentDescription &&
            view.max==max && view.progress==progress)return view
        if(view is android.view.ViewGroup)for(i in 0 until view.childCount){
            findReplacement(view.getChildAt(i))?.let{return it}
        }
        return null
    }
    override fun onDetachedFromWindow(){
        if(releasing)carry=press.take() else press.clear()
        lastTarget=Float.NaN;super.onDetachedFromWindow()
    }
    init{
        background=null;progressDrawable=ColorDrawable(Color.TRANSPARENT)
        thumbTintList=null;thumb=ControlSlot(2*inset,ui.dp(32))
        if(android.os.Build.VERSION.SDK_INT>=24)tickMark=null
        setPadding(inset,0,inset,0)
    }
    override fun onDraw(c:Canvas){
        sync()
        val amount=press.position
        val end=((width*.5f-inset)/f.d).coerceAtLeast(0f);val x=end*(2*amount-1)
        val save=c.save();c.translate(width*.5f,height*.5f)
        c.scale(if(layoutDirection==View.LAYOUT_DIRECTION_RTL)-f.d else f.d,f.d)
        val active=alphaOf(ui.accent,if(isEnabled)1f else .3f)
        val center=BubbleMotion.knobX(amount,end*2f)
        f.bar(c,-end,end,3f,f.rail)
        if(amount>0f)f.bar(c,-end,x,3f,active)
        bubble.draw(c,press,center,end,x,f.rail,active,false,isEnabled)
        if(isEnabled && (isFocused || isHovered))f.bar(c,center-28,center+28,17f,alphaOf(ui.accent,if(isFocused).9f else .45f),1.4f)
        c.restoreToCount(save)
    }
}
