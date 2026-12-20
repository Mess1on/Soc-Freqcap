// SPDX-License-Identifier: Apache-2.0
// Copyright 2025 Kyant. Adapted from AndroidLiquidGlass Catalog for Android Views.
package com.mess1on.socfreqcap

import kotlin.math.*

/** 按压只改变光学尺寸，点击范围、页码、拖动位置均不受弹簧影响。 */
internal object BubbleMotion {
    fun response(ms:Long,zeta:Float=1f,stiffness:Float=1000f):Float{
        if(ms<=0)return 0f
        val t=ms*.001f*sqrt(stiffness)
        return if(zeta>=1f) 1f-(1f+t)*exp(-t) else {
            val q=sqrt(1f-zeta*zeta)
            1f-exp(-zeta*t)*(cos(q*t)+zeta/q*sin(q*t))
        }
    }
    fun stretchX(v:Float)=1f/(1f-(v*.75f).coerceIn(-.2f,.2f))
    fun stretchY(v:Float)=1f-(v*.25f).coerceIn(-.2f,.2f)
    fun tabTravel(v:Float)=if(v.isFinite())v.coerceIn(-.28f,.28f) else 0f
    fun knobX(fraction:Float,track:Float):Float{
        val limit=(track*.5f-10f).coerceAtLeast(0f)
        return ((fraction.coerceIn(0f,1f)-.5f)*track).coerceIn(-limit,limit)
    }
}

/** KTU NavBar：先限宽 460dp，再占可用宽度 92%。每项内层高 56dp。 */
internal object DockGeometry {
    const val EDGE=4f
    const val HEIGHT=64f
    const val ZOOM=78f/56f-1f
    fun width(viewport:Float):Float {
        val w=viewport.coerceAtLeast(0f)
        return (min(w,460f)*.92f).coerceAtLeast(min(w,200f))
    }
    fun panelScale(width:Float,press:Float)=1+16f*press.coerceIn(0f,1f)/max(width,160f)
    fun height(fontScale:Float)=HEIGHT+20f*(fontScale-1).coerceIn(0f,1f)
    fun tabScale(press:Float)=1f+.2f*press.coerceIn(0f,1f)
    fun drag(position:Float,delta:Float,step:Float,count:Int):Float{
        if(step==0f || !delta.isFinite() || count<2)return position
        return (position+delta/step).coerceIn(0f,count-1f)
    }
    fun glide(t:Float):Float {
        val v=t.coerceIn(0f,1f)*9f
        return ((1-(1+v)*exp(-v))/(1-10*exp(-9f))).coerceIn(0f,1f)
    }
    // 横向拖动只带动底座几 dp，边界松手时归零。
    fun shift(dx:Float,width:Float):Float {
        if(!dx.isFinite() || width<=0f)return 0f
        val a=1f-(abs(dx)/width).coerceAtMost(1f)
        return 4f*sign(dx)*(1f-a*a*a)
    }
}

/** 阻尼振子的解析解。改目标不清零速度；按帧时间推进，不依赖固定刷新率。 */
internal class MotionSpring(damping:Float, stiffness:Float, private val epsilon:Float=.00025f){
    private val rate=damping*sqrt(stiffness)
    private val omega=sqrt(max(0f,stiffness-rate*rate))
    var value=0f;private set
    var velocity=0f;private set
    var goal=0f
    val moving get()=value!=goal || velocity!=0f
    fun reset(x:Float){goal=x;value=x;velocity=0f}
    fun advance(dt:Float){
        if(!moving || dt<=0f)return
        val offset=value-goal
        val a=velocity+rate*offset
        val decay=exp(-rate*dt)
        val c=if(omega<.001f)1f else cos(omega*dt)
        val s=if(omega<.001f)dt else sin(omega*dt)/omega
        val y=offset*c+a*s
        value=goal+decay*y
        velocity=decay*(a*c-offset*omega*omega*s-rate*y)
        if(abs(value-goal)<epsilon && abs(velocity)<epsilon*12f)reset(goal)
    }
}

/** 对照 Catalog DampedDragAnimation：位置、速度、压感、两轴尺寸互相独立。
 * 位置和速度使用全行程归一值；不从离散 MotionEvent 间隔估算形变。 */
internal class LiquidMotion(private val dock:Boolean=false) {
    private val highlight=MotionSpring(.5f,300f,.001f)
    val light get()=highlight.value.coerceIn(0f,1f)
    // KTU 的手势阶段位置直接生效，速度独立阻尼，抬手才弹向最近的页签。
    fun dragTo(pos:Float,v:Float){
        travel.reset(pos.coerceIn(0f,1f));speed.goal=if(v.isFinite())v else 0f
    }
    private val travel=MotionSpring(1f,1000f,.00012f)
    private val speed=MotionSpring(.5f,300f,.002f)
    private val press=MotionSpring(1f,1000f)
    private val sx=MotionSpring(.6f,250f)
    private val sy=MotionSpring(.7f,250f)
    private val drift=MotionSpring(1f,300f,.002f)
    val position get()=travel.value.coerceIn(0f,1f)
    val target get()=travel.goal
    val velocity get()=if(dock)speed.value/10f else BubbleMotion.tabTravel(speed.value/10f)
    val amount get()=press.value.coerceIn(0f,1f)
    val xScale get()=sx.value
    val yScale get()=sy.value
    val shift get()=drift.value
    private var waiting=false
    private var minPress=0f
    val moving get()=waiting||travel.moving||speed.moving||press.moving||sx.moving||sy.moving||drift.moving||highlight.moving
    fun reset(pos:Float){
        highlight.reset(0f);travel.reset(pos.coerceIn(0f,1f));speed.reset(0f);press.reset(0f)
        sx.reset(0f);sy.reset(0f);drift.reset(0f);waiting=false;minPress=0f
    }
    fun aim(pos:Float){if(pos.isFinite())travel.goal=pos.coerceIn(0f,1f)}
    fun offset(dp:Float){drift.reset(dp.coerceIn(-4f,4f))}
    private fun inflate(value:Float){press.goal=value;sx.goal=value;sy.goal=value}
    fun down(){
        if(dock)highlight.goal=1f
        waiting=false;minPress=if(dock)0f else .095f;inflate(1f)
    }
    fun up(cancel:Boolean=false){
        if(dock){highlight.goal=0f;speed.goal=0f}
        drift.goal=0f;waiting=!cancel
        if(cancel){minPress=0f;inflate(0f)}
    }
    fun advance(seconds:Float){
        if(!seconds.isFinite() || seconds<=0f)return
        if(seconds>=1f){
            travel.reset(target);speed.reset(0f);drift.reset(drift.goal);highlight.reset(highlight.goal)
            if(waiting)inflate(0f)
            waiting=false;minPress=0f;press.reset(press.goal);sx.reset(sx.goal);sy.reset(sy.goal);return
        }
        // 子步仅用于速度和松手阈值的耦合，长帧也不跨过反向形变。
        val count=ceil(seconds*120f).toInt().coerceAtLeast(1)
        val dt=seconds/count
        repeat(count){
            travel.advance(dt)
            if(!dock)speed.goal=travel.velocity
            speed.advance(dt);highlight.advance(dt)
            drift.advance(dt);press.advance(dt);sx.advance(dt);sy.advance(dt)
            minPress=(minPress-dt).coerceAtLeast(0f)
            if(waiting && minPress<=0f && abs(position-target)<.025f){
                waiting=false;inflate(0f)
            }
        }
    }
}
