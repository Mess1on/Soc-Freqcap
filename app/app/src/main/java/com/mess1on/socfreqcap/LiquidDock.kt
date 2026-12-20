// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.animation.ValueAnimator
import android.graphics.*
import android.view.*
import android.widget.*
import kotlin.math.*

/** 底栏是唯一的悬浮层。四个实际的原生页签继续负责点击、键盘和无障碍操作。 */
internal class LiquidDock(private val ui:MainActivity):LinearLayout(ui){
    private val tabs=mainTabs.map { it.title to it.icon }
    private val d=resources.displayMetrics.density
    private val glass=ui.glass
    val bleed=if(glass)ui.dp(14) else 0
    val hostHeight=2*bleed+TabLayout(0,d,resources.configuration.fontScale).height
    private val edge=ui.dp(if(glass)DockGeometry.EDGE else 5f)
    private val blend=DockBlend(tabs.size)
    private val centres=FloatArray(tabs.size)
    private val panel=RectF();private val pill=RectF()
    private val finish=if(glass)DockGlass(ui) else null
    private val pressure=PressBubble(this,ui,dock=true)
    private val tracker=VelocityTracker.obtain()
    private var grabbed=false
    private var lastX=0f;private var dragSlot=0f
    private val pen=Paint(Paint.ANTI_ALIAS_FLAG)
    private val slop=ViewConfiguration.get(context).scaledTouchSlop
    private var selected=-1
    private var glide:ValueAnimator?=null
    private val span=(tabs.size-1).toFloat()
    private var cancelling=false
    private var dragging=false;private var aborted=false
    private val iconColor=ui.muted
    init {
        orientation=HORIZONTAL;clipToPadding=false;clipChildren=false
        importantForAccessibility=IMPORTANT_FOR_ACCESSIBILITY_NO
        isBaselineAligned=false
        outlineProvider=object:ViewOutlineProvider(){
            override fun getOutline(v:View,o:Outline){
                if(panel.isEmpty){o.setEmpty();return}
                o.setRoundRect(panel.left.toInt(),panel.top.toInt(),panel.right.toInt(),panel.bottom.toInt(),panel.height()/2)
                o.alpha=if(glass).40f else 1f
            }
        }
        elevation=ui.dp(9).toFloat()
        tabs.forEachIndexed { i,(name,glyph)->
            val column=LinearLayout(ui).apply {
                gravity=Gravity.CENTER;orientation=VERTICAL;isFocusable=true
                isClickable=true;contentDescription=name
                setOnClickListener{ui.tab(i)}
                val side=TabLayout.iconDp(resources.configuration.fontScale)
                val icon=SymbolView(ui,glyph,iconColor,side)
                icon.importantForAccessibility=IMPORTANT_FOR_ACCESSIBILITY_NO
                addView(icon,LayoutParams(-1,ui.dp(side)))
                val text=ui.label(name,if(glass)11 else 12,iconColor,true).apply{
                    if(glass && android.os.Build.VERSION.SDK_INT>=28)typeface=Typeface.create(Typeface.DEFAULT,600,false)
                    isSingleLine=true;ellipsize=android.text.TextUtils.TruncateAt.END;gravity=Gravity.CENTER;textAlignment=View.TEXT_ALIGNMENT_CENTER
                    setPadding(0,ui.dp(2),0,0);importantForAccessibility=IMPORTANT_FOR_ACCESSIBILITY_NO
                }
                addView(text,LayoutParams(-1,-2))
            }
            addView(column,LayoutParams(0,-1,1f))
        }
    }
    override fun onMeasure(w:Int,h:Int){
        val size=MeasureSpec.getSize(w)
        val body=TabLayout(size,d,resources.configuration.fontScale).width
        val side=(size-body.coerceIn(0,size))/2+edge
        if(paddingLeft!=side || paddingTop!=bleed+edge)setPadding(side,bleed+edge,side,bleed+edge)
        super.onMeasure(w,h)
    }
    override fun onLayout(changed:Boolean,l:Int,t:Int,r:Int,b:Int){
        super.onLayout(changed,l,t,r,b)
        for(i in centres.indices){val child=getChildAt(i);centres[i]=(child.left+child.right)*.5f}
        val x=(paddingLeft-edge).toFloat()
        panel.set(x,bleed.toFloat(),width-x,(height-bleed).toFloat())
        if(changed){finish?.resize();invalidateOutline()}
        changed()
    }
    fun changed(){finish?.changed();invalidate()}
    private fun mark(i:Int){
        selected=i
        for(k in centres.indices){
            val col=getChildAt(k) as LinearLayout
            col.isSelected=k==i
            val tint=if(i==k)ui.accent else iconColor
            (col.getChildAt(0) as SymbolView).tone=tint
            (col.getChildAt(1) as TextView).setTextColor(tint)
        }
    }
    private fun stop(){glide?.removeAllUpdateListeners();glide?.cancel();glide=null}
    fun settle(i:Int){
        stop();pressure.clear(i/span);dragging=false;blend.snap(i);mark(i);invalidate()
    }
    fun select(i:Int,smooth:Boolean){
        if(!smooth && (dragging || selected==i))return
        if(!smooth || !ui.motion || width==0){settle(i);return}
        if(glass){
            val animate=!cancelling && !aborted
            pressure.select(i/span,animate);mark(i);invalidate();return
        }
        if(!blend.tracking && selected==i && blend.target==i)return
        val travel=i-blend.position
        stop();mark(i)
        if(!blend.begin(i,true)){invalidate();return}
        glide=ValueAnimator.ofFloat(0f,1f).apply {
            duration=ui.level.travelMs(travel)
            interpolator=android.view.animation.LinearInterpolator()
            addUpdateListener{
                blend.frame(DockGeometry.glide(it.animatedFraction))
                invalidate()
            };start()
        }
    }

    // 先画完整的普通行，再叠加只在镜片内可见的主题色行。
    override fun dispatchDraw(c:Canvas){
        if(panel.width()<=2*edge || childCount!=tabs.size){super.dispatchDraw(c);return}
        if(glass)blend.track(pressure.position*span)
        val cx=blend.center(centres);val cy=panel.centerY()
        val half=(panel.width()-2*edge)*.5f/tabs.size
        val hh=panel.height()*.5f-edge
        if(finish==null){
            pen.color=ui.surface;c.drawRoundRect(panel,panel.height()/2,panel.height()/2,pen)
            pill.set(cx-half,cy-hh,cx+half,cy+hh)
            pen.color=mix(ui.surface,ui.accent,if(ui.dark).23f else .16f)
            c.drawRoundRect(pill,hh,hh,pen);super.dispatchDraw(c);return
        }
        val press=pressure.amount
        val vel=pressure.velocity()
        val dx=pressure.shift*d
        val magnify=DockGeometry.panelScale(panel.width()/d,press)
        // 选中胶囊有单独的绘制区，绝不以底座轮廓裁切鼓起的部分。
        val rx=min(half*(1+DockGeometry.ZOOM*pressure.xScale)*BubbleMotion.stretchX(vel),
            min(cx+dx,width-cx-dx)-d)
        val ry=min(hh*(1+DockGeometry.ZOOM*pressure.yScale)*BubbleMotion.stretchY(vel),cy-d)
        pill.set(cx-rx,cy-ry,cx+rx,cy+ry)
        val outer=c.save();c.translate(dx,0f)
        try{
            val layered=finish.prepare(c,this,panel,pill,half,hh,press,pressure.light,magnify,dx)
            val base=c.save();c.scale(magnify,magnify,panel.centerX(),cy)
            super.dispatchDraw(c);c.restoreToCount(base)
            finish.overlay(c,pill,press,layered)
        }finally{c.restoreToCount(outer)}
    }
    override fun dispatchTouchEvent(e:MotionEvent):Boolean{
        if(e.actionMasked==MotionEvent.ACTION_DOWN){
            if(!panel.contains(e.x,e.y))return false
            aborted=false;cancelling=false
            val slot=dockPosition(e.x,centres)
            grabbed=glass && abs(slot-pressure.position*span)<=.5f
            if(grabbed){
                lastX=e.x;dragSlot=pressure.position*span;tracker.clear()
            }
        }
        if(grabbed){
            tracker.addMovement(e);pressure.wave(e)
        }
        if(e.actionMasked==MotionEvent.ACTION_POINTER_DOWN)aborted=true
        if(aborted && !dragging){
            if(e.actionMasked==MotionEvent.ACTION_POINTER_DOWN){
                val cancel=MotionEvent.obtain(e);cancel.action=MotionEvent.ACTION_CANCEL
                super.dispatchTouchEvent(cancel);cancel.recycle()
            }
            return true
        }
        val handled=super.dispatchTouchEvent(e)
        if(!handled && e.actionMasked==MotionEvent.ACTION_DOWN)pressure.clear()
        return handled
    }
    private fun follow(x:Float){
        val step=(centres.last()-centres.first())/span
        if(glass){
            dragSlot=DockGeometry.drag(dragSlot,x-lastX,step,tabs.size);lastX=x
            tracker.computeCurrentVelocity(1000)
            val speed=if(step==0f)0f else tracker.xVelocity/(step*span)
            val goal=if(ui.motion)dragSlot else dragSlot.roundToInt().toFloat()
            pressure.dragTo(goal/span,speed,DockGeometry.shift(x-startX,panel.width()))
        }else{
            val slot=dockPosition(x,centres)
            blend.track(if(ui.motion)slot else slot.roundToInt().toFloat())
        }
        invalidate()
    }
    private var startX=0f; private var startY=0f
    override fun onInterceptTouchEvent(e:MotionEvent):Boolean{
        when(e.actionMasked){
            MotionEvent.ACTION_DOWN->{startX=e.x;startY=e.y;dragging=false}
            MotionEvent.ACTION_MOVE->if(!aborted && (!glass || grabbed) && e.pointerCount==1 &&
                FlowMotion.dragStarts(e.x-startX,e.y-startY,if(glass)0 else slop)){
                stop();dragging=true;follow(e.x);return true
            }
        }
        return false
    }
    override fun onTouchEvent(e:MotionEvent):Boolean{
        if(!dragging)return super.onTouchEvent(e)
        when(e.actionMasked){
            MotionEvent.ACTION_MOVE->follow(e.x)
            MotionEvent.ACTION_UP->{
                dragging=false
                val i=(if(glass)dragSlot else dockPosition(e.x,centres)).roundToInt()
                if(i==ui.index)select(i,true) else ui.tab(i)
            }
            MotionEvent.ACTION_CANCEL,MotionEvent.ACTION_POINTER_DOWN->{
                dragging=false;cancelling=true;select(ui.index,true);cancelling=false
            }
        }
        return true
    }
    override fun onDetachedFromWindow(){stop();pressure.clear();finish?.resize();super.onDetachedFromWindow()}
}
