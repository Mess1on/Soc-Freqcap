// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.animation.ValueAnimator
import android.graphics.*
import android.os.SystemClock
import android.view.*
import android.view.animation.PathInterpolator
import android.widget.*
import kotlin.math.*

/** Only samples our own scrolling layer, never the window, system or other apps.
 * The downsampled surface and both box-filter buffers survive scrolling. */
private class Refraction(val ui:MainActivity) {
    private lateinit var image:Bitmap
    private lateinit var from:IntArray
    private lateinit var scratch:IntArray
    private lateinit var capture:Canvas
    private val p=Paint(Paint.FILTER_BITMAP_FLAG)
    private val out=RectF()
    private var next=0L
    private var dirty=true
    private val mapping=LensMap()
    fun changed(){dirty=true}
    fun render(c:Canvas,host:View){
        val w=host.width; val h=host.height
        val extra=ui.dp(15);val ratio=0.54f/ui.resources.displayMetrics.density
        val nx=max(8,((w+2*extra)*ratio).roundToInt());val ny=max(8,((h+2*extra)*ratio).roundToInt())
        if(!::image.isInitialized || image.width!=nx || image.height!=ny){
            image=Bitmap.createBitmap(nx,ny,Bitmap.Config.ARGB_8888);capture=Canvas(image)
            from=IntArray(nx*ny);scratch=IntArray(nx*ny);dirty=true;next=0L
        }
        val now=SystemClock.uptimeMillis()
        if(dirty && now>=next){
            next=now+33;dirty=false
            image.eraseColor(ui.bg)
            val count=capture.save()
            capture.scale(ratio,ratio)
            // Sample the stationary scene in container space before translating the scrolled content.
            if(ui.pagePaper!=null){
                val behind=capture.save()
                capture.translate((extra-host.left).toFloat(),(extra-host.top).toFloat())
                try{ui.container.background?.draw(capture)}finally{capture.restoreToCount(behind)}
            }
            val x=ui.scroll.left+ui.stage.left-host.left+extra
            val y=ui.scroll.top+ui.stage.top-ui.scroll.scrollY-host.top+extra
            capture.translate(x.toFloat(),y.toFloat())
            try { ui.stage.draw(capture) } finally { capture.restoreToCount(count) }
            image.getPixels(from,0,nx,0,0,nx,ny)
            repeat(2){blur(nx,ny,1,nx,from,scratch);blur(ny,nx,nx,1,scratch,from)}
            mapping.update(w,h,nx,ny,ratio)
            mapping.copy(from,scratch)
            image.setPixels(scratch,0,nx,0,0,nx,ny)
        } else if(dirty) host.postInvalidateDelayed(next-now+1)
        out.set(-extra.toFloat(),-extra.toFloat(),w+extra.toFloat(),h+extra.toFloat())
        c.drawBitmap(image,null,out,p)
    }
    private fun blur(n:Int,lines:Int,stride:Int,pitch:Int,input:IntArray,output:IntArray){
        for(line in 0 until lines){
            val base=line*pitch;var r=0;var g=0;var b=0
            for(i in -8 until n){
                val a=input[base+(i+4).coerceIn(0,n-1)*stride]
                r+=a shr 16 and 255;g+=a shr 8 and 255;b+=a and 255
                if(i>=0){
                    output[base+i*stride]=Color.rgb(r/9,g/9,b/9)
                    val z=input[base+(i-4).coerceAtLeast(0)*stride]
                    r-=z shr 16 and 255;g-=z shr 8 and 255;b-=z and 255
                }
            }
        }
    }
}

internal class LiquidDock(val ui:MainActivity):LinearLayout(ui){
    private val blur=Refraction(ui)
    private val items = mainTabs
    private val blend=DockBlend(items.size)
    private val glideCurve=PathInterpolator(.26f,.04f,.2f,1f)
    private val slop=ViewConfiguration.get(context).scaledTouchSlop
    private var highlighted=-1
    private val icons=mutableListOf<SymbolView>()
    private val labels=mutableListOf<TextView>()
    private var docked=false
    private val edge get()=if(docked)0 else ui.dp(4)
    fun setDocked(value:Boolean){
        if(docked==value)return
        docked=value
        setPadding(edge,ui.dp(4),edge,ui.dp(4))
        invalidateOutline();changed()
    }
    private val p=Paint(Paint.ANTI_ALIAS_FLAG)
    private val clip=Path();private val rect=RectF();private val lens=RectF()
    private var shine:Shader?=null
    private var tint:Shader?=null
    private var anim:ValueAnimator?=null
    private var start=0f;private var startY=0f;private var dragged=false
    private var blurOk=true
    init {
        setWillNotDraw(false);orientation=HORIZONTAL;setPadding(edge,edge,edge,edge)
        outlineProvider=object:ViewOutlineProvider(){override fun getOutline(v:View,o:Outline){o.setRoundRect(0,0,v.width,v.height,if(docked)0f else v.height*.5f)}}
        elevation=ui.dp(9).toFloat()
        val iconDp=TabLayout.iconDp(resources.configuration.fontScale)
        items.forEachIndexed { i,tab ->
            val name=tab.title;val icon=tab.icon
            val b=LinearLayout(ui).apply {
                orientation=VERTICAL
                gravity=Gravity.CENTER
                isFocusable=true
                contentDescription=name
                setOnClickListener { ui.tab(i) }
                val mark=SymbolView(ui,icon,ui.ink,iconDp)
                icons.add(mark)
                addView(mark,LayoutParams(LayoutParams.MATCH_PARENT,ui.dp(iconDp)))
                val title=ui.label(name,11,ui.ink).apply {
                    isSingleLine=true;ellipsize=android.text.TextUtils.TruncateAt.END
                    gravity=Gravity.CENTER
                    textAlignment=View.TEXT_ALIGNMENT_CENTER
                    minimumHeight=(textSize*14f/11f).roundToInt()
                    importantForAccessibility=View.IMPORTANT_FOR_ACCESSIBILITY_NO
                }
                labels.add(title)
                addView(title,LayoutParams(LayoutParams.MATCH_PARENT,LayoutParams.WRAP_CONTENT).apply{topMargin=ui.dp(1)})
            }
            addView(b,LayoutParams(0,-1,1f))
        }
    }
    private val centres=FloatArray(items.size)
    override fun onLayout(changed:Boolean,l:Int,t:Int,r:Int,b:Int){
        super.onLayout(changed,l,t,r,b)
        for(i in centres.indices){
            val slot=getChildAt(i)
            centres[i]=(slot.left+slot.right)*.5f
        }
        if(changed)blur.changed()
    }
    fun changed(){blur.changed();invalidate()}
    private fun selectSemantics(index:Int){
        if(highlighted==index)return
        highlighted=index
        icons.indices.forEach { getChildAt(it).isSelected=it==index }
    }
    private fun paintLabels(){
        icons.indices.forEach { k ->
            val c=mix(ui.ink,ui.accent,blend[k])
            if(icons[k].tone!=c)icons[k].tone=c
            if(labels[k].currentTextColor!=c)labels[k].setTextColor(c)
        }
        invalidate()
    }
    private fun stopGlide(){
        anim?.removeAllUpdateListeners();anim?.cancel();anim=null
    }
    fun settle(i:Int){
        stopGlide();dragged=false
        blend.snap(i);selectSemantics(i);paintLabels()
    }
    fun select(i:Int,smooth:Boolean){
        // A data refresh must not restart or snap an in-flight gesture or tab glide.
        if(!smooth && (dragged || highlighted==i))return
        if(!ui.motion || width==0 || !smooth){settle(i);return}
        if(!blend.tracking && highlighted==i && blend.target==i)return
        stopGlide();selectSemantics(i)
        val travel=i-blend.position
        if(!blend.begin(i,true)){paintLabels();return}
        anim=ValueAnimator.ofFloat(0f,1f).apply {
            duration=ui.level.travelMs(travel);interpolator=glideCurve
            addUpdateListener{blend.frame(it.animatedValue as Float);paintLabels()}
            start()
        }
    }
    override fun onSizeChanged(w:Int,h:Int,oldw:Int,oldh:Int){
        val unit=resources.displayMetrics.density*.35f
        rect.set(unit,unit,w-unit,h-unit);clip.reset();clip.addRoundRect(rect,h*.5f,h*.5f,Path.Direction.CW)
        val light=Color.WHITE
        shine=LinearGradient(0f,0f,w.toFloat(),h.toFloat(),intArrayOf(alphaOf(light,.96f),alphaOf(light,.15f),alphaOf(light,.7f),alphaOf(light,.28f)),null,Shader.TileMode.CLAMP)
        val c=ui.surface
        tint=LinearGradient(0f,0f,0f,h.toFloat(),alphaOf(c,.81f),alphaOf(c,if(ui.dark).7f else .59f),Shader.TileMode.CLAMP)
        changed()
    }
    override fun onDraw(c:Canvas){
        val count=c.save()
        if(!docked)c.clipPath(clip)
        val glass=ui.glass && !docked
        if(glass && blurOk)try{blur.render(c,this)}catch(_:RuntimeException){blurOk=false}
        p.style=Paint.Style.FILL;p.color=ui.surface
        if(glass && blurOk)p.shader=tint
        if(docked)c.drawColor(ui.surface) else c.drawRect(rect,p)
        p.shader=null
        // Backdrop and text baselines stay fixed. Only the foreground lens travels.
        if(glass){
            p.style=Paint.Style.STROKE;p.strokeWidth=resources.displayMetrics.density*.85f
            p.color=Color.WHITE;p.shader=shine;p.alpha=if(ui.dark)92 else 255
            c.drawRoundRect(rect,height*.5f,height*.5f,p)
            p.shader=null
        }
        if(centres.size>1 && width>2*edge){
            val middle=blend.center(centres)
            val half=(width-2*edge)*.5f/items.size
            val extra=ui.level.stretchDp*resources.displayMetrics.density*blend.stretch
            val inset=paddingTop.toFloat()
            lens.set(max(inset,middle-half-extra),inset,
                min(width-inset,middle+half+extra),height-inset)
            val radius=if(docked)ui.dp(16).toFloat() else lens.height()*.5f
            p.style=Paint.Style.FILL
            p.color=mix(ui.surface,ui.accent,if(ui.dark).23f else .13f)
            if(glass)p.alpha=230
            c.drawRoundRect(lens,radius,radius,p)
            if(glass){
                p.style=Paint.Style.STROKE;p.color=Color.WHITE;p.shader=shine
                p.alpha=if(ui.dark)64 else 208
                c.drawRoundRect(lens,radius,radius,p);p.shader=null
            }
        }
        c.restoreToCount(count)
    }
    private fun trackFinger(x:Float){
        val slot=dockPosition(x,centres)
        blend.track(if(ui.motion)slot else slot.roundToInt().toFloat())
        paintLabels()
    }
    override fun onInterceptTouchEvent(ev:MotionEvent):Boolean {
        when(ev.actionMasked){
            MotionEvent.ACTION_DOWN->{start=ev.x;startY=ev.y;dragged=false}
            MotionEvent.ACTION_MOVE->if(width>0 && ev.pointerCount==1 && FlowMotion.dragStarts(ev.x-start,ev.y-startY,slop)){
                stopGlide();dragged=true;trackFinger(ev.x);return true
            }
        }
        return false
    }
    override fun onTouchEvent(e:MotionEvent):Boolean {
        if(!dragged)return super.onTouchEvent(e)
        when(e.actionMasked){
            MotionEvent.ACTION_MOVE->trackFinger(e.x)
            MotionEvent.ACTION_UP->{
                dragged=false
                val next=dockPosition(e.x,centres).roundToInt()
                // Returning to the starting slot is not a re-tap; do not jump to the top.
                if(next==ui.index)select(next,true) else ui.tab(next)
            }
            MotionEvent.ACTION_CANCEL,MotionEvent.ACTION_POINTER_DOWN->{dragged=false;select(ui.index,true)}
        }
        return true
    }
    override fun onDetachedFromWindow(){stopGlide();super.onDetachedFromWindow()}
}
