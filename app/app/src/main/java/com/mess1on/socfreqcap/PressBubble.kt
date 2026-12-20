// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.graphics.*
import android.view.MotionEvent
import android.view.View
import kotlin.math.min

/** 所有图层共用一只帧钟。触摸只改弹簧目标，不重启动画，也不代替原生控件提交。 */
internal class PressBubble(private val host:View, private val ui:MainActivity,private val dock:Boolean=false):Runnable{
    private var model=LiquidMotion(dock)
    val light get()=model.light
    fun dragTo(pos:Float,v:Float,offset:Float){
        if(!enabled){clear(pos);return}
        model.dragTo(pos,v);model.offset(offset);schedule();host.invalidate()
    }
    private var last=0L
    private var posted=false
    private var down=false
    val position get()=model.position
    val amount get()=model.amount
    val xScale get()=model.xScale
    val yScale get()=model.yScale
    val shift get()=model.shift
    fun velocity()=model.velocity
    private val enabled get()=host.isEnabled && ui.glass && ui.motion
    private fun schedule(){
        if(posted || !model.moving)return
        if(last==0L)last=System.nanoTime()
        posted=true;host.postOnAnimation(this)
    }
    override fun run(){
        posted=false;step(System.nanoTime());schedule()
    }
    fun step(nowNanos:Long){
        if(!enabled){clear();host.invalidate();return}
        if(last!=0L && nowNanos>last)model.advance((nowNanos-last)*1e-9f)
        last=if(model.moving)maxOf(last,nowNanos) else 0L
        host.invalidate()
    }
    fun wave(e:MotionEvent){
        if(!enabled){clear();return}
        when(e.actionMasked){
            MotionEvent.ACTION_DOWN->{down=true;model.down();schedule()}
            MotionEvent.ACTION_UP,MotionEvent.ACTION_CANCEL,MotionEvent.ACTION_POINTER_DOWN->if(down){
                down=false;model.up(e.actionMasked!=MotionEvent.ACTION_UP);schedule()
            }
        }
    }
    fun follow(pos:Float,offsetDp:Float=0f){
        if(!enabled){clear(pos);return}
        model.aim(pos);model.offset(offsetDp);schedule()
    }
    fun select(pos:Float,animatePress:Boolean){
        if(!enabled){clear(pos);return}
        model.aim(pos)
        if(!down){
            if(animatePress && amount<.01f)model.down()
            model.up(!animatePress)
        }
        schedule()
    }
    // 松手同步重画时，仅交接运动数值，不保留旧控件、回调或 Activity。
    fun take():LiquidMotion{
        val result=model;model=LiquidMotion();clear(result.target);return result
    }
    fun resume(state:LiquidMotion,pos:Float){model=state;model.aim(pos);model.up();schedule()}
    fun clear(pos:Float=model.target){
        if(posted)host.removeCallbacks(this)
        posted=false;last=0L;down=false;model.reset(pos)
    }
}

/** 独立的微型采样面：只画当前控件的底色和轨道，不读屏幕或其他应用。 */
internal class TrackLens(private val ui:MainActivity){
    private val box=RectF();private val src=RectF()
    private val edge=Paint(Paint.ANTI_ALIAS_FLAG)
    private val d=ui.resources.displayMetrics.density
    private var film:Bitmap?=null;private var layer:Canvas?=null
    private val lens=GlassOptics(ui)
    fun draw(c:Canvas,pressure:PressBubble,x:Float,halfTrack:Float,trackEnd:Float,trackColor:Int,active:Int,toggle:Boolean,enabled:Boolean){
        val t=if(enabled && c.isHardwareAccelerated)pressure.amount else 0f
        val v=pressure.velocity()
        val grow=.5f
        val width=20f*(1+grow*pressure.xScale)*BubbleMotion.stretchX(v)
        val w=if(toggle)width else min(width,halfTrack+20f-kotlin.math.abs(x))
        val h=12f*(1+grow*pressure.yScale)*BubbleMotion.stretchY(v)
        val save=c.save();c.translate(x,0f)
        c.scale(1/d,1/d);box.set(-w*d,-h*d,w*d,h*d)
        // 白色手柄静置时只有低对比度投影，不能靠永久描边模拟高光。
        edge.color=alphaOf(Color.BLACK,.045f+.055f*t);edge.style=Paint.Style.FILL
        c.drawRoundRect(box.left-d,box.top-d*.15f,box.right+d,box.bottom+1.9f*d,h*d,h*d,edge)
        if(t>.001f){
            if(film==null){film=Bitmap.createBitmap(192,112,Bitmap.Config.ARGB_8888);layer=Canvas(film!!)}
            val tex=film!!;val g=layer!!;tex.eraseColor(ui.surface)
            val s=g.save();g.translate(96f,56f);g.scale(2f,2f)
            val y=if(toggle)14f*.75f*t else 3f*t
            val mx=if(toggle) .6667f+.0833f*t else .6667f+.3333f*t
            val l=(-halfTrack-x)*mx;val r=(halfTrack-x)*mx
            edge.color=trackColor;g.drawRoundRect(l,-y,r,y,y,y,edge)
            if(!toggle && trackEnd> -halfTrack){
                edge.color=active;g.drawRoundRect(l,-y,(trackEnd-x)*mx,y,y,y,edge)
            }
            g.restoreToCount(s);src.set(-48*d,-28*d,48*d,28*d)
            lens.image(c,tex,src,box,h*d,(if(toggle)5f else 10f)*t,(if(toggle)10f else 14f)*t,t)
            lens.finish(c,box,h*d,alphaOf(Color.WHITE,1f-t),.95f*t)
        }else{
            edge.color=alphaOf(Color.WHITE,if(enabled)1f else .72f);c.drawRoundRect(box,h*d,h*d,edge)
        }
        c.restoreToCount(save)
    }
}
