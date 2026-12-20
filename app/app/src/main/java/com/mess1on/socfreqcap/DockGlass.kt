// SPDX-License-Identifier: Apache-2.0
// Copyright 2025 Kyant. Modified Android Views port of LiquidBottomTabs and Backdrop.
package com.mess1on.socfreqcap

import android.graphics.*
import android.os.Build
import android.view.ViewGroup
import kotlin.math.*

/** 与 KTU 一致：可见底座、只用于采样的强调色页签、独立运动的组合透镜。
 * Android 13 起用 RenderNode / RenderEffect，所有采样仅限本应用底栏附近。 */
internal class DockGlass(private val ui:MainActivity){
    private var layers:TabLayers?=null
    private var dirty=true;private var failed=false
    private val paint=Paint(Paint.ANTI_ALIAS_FLAG)
    private val d=ui.resources.displayMetrics.density
    private val plate=RectF()
    fun changed(){dirty=true}
    fun resize(){
        if(Build.VERSION.SDK_INT>=33)layers?.release()
        layers=null;dirty=true
    }
    fun prepare(c:Canvas,host:ViewGroup,body:RectF,pill:RectF,half:Float,hh:Float,t:Float,light:Float,scale:Float,dx:Float):Boolean{
        if(!failed && Build.VERSION.SDK_INT>=33 && c.isHardwareAccelerated){
            val save=c.save()
            try{
                val pass=layers?:TabLayers(ui,d).also{layers=it}
                pass.record(host,body,pill,half,hh,t,light,scale,dx,dirty)
                pass.base(c);dirty=false;return true
            }catch(e:RuntimeException){
                failed=true;resize();android.util.Log.w("SocDock","系统不支持组合透镜，回退到原生底栏",e)
            }finally{c.restoreToCount(save)}
        }
        plate.set(body);plate.inset((1-scale)*body.width()/2,(1-scale)*body.height()/2)
        paint.color=alphaOf(ui.surface,.95f);c.drawRoundRect(plate,plate.height()/2,plate.height()/2,paint)
        paint.color=alphaOf(ui.accent,.12f);c.drawRoundRect(pill,pill.height()/2,pill.height()/2,paint)
        return false
    }
    fun overlay(c:Canvas,pill:RectF,t:Float,layered:Boolean){
        if(layered && Build.VERSION.SDK_INT>=33)layers?.overlay(c,pill,t)
    }
}

@android.annotation.TargetApi(33)
private class TabLayers(private val ui:MainActivity,private val d:Float){
    private val source=RenderNode("页面原始背板")
    private val blur=RenderNode("底栏背景：增艳与模糊")
    private val visible=RenderNode("底座透镜")
    private val tinted=RenderNode("着色层背板")
    private val tabs=RenderNode("隐藏页签层")
    private val combined=RenderNode("组合透镜")
    private val nodes=arrayOf(source,blur,visible,tinted,tabs,combined)
    private val agsl=ui.resources.openRawResource(R.raw.backdrop_lens).bufferedReader().use{it.readText()}
    private val panelShader=RuntimeShader(agsl)
    private val rowShader=RuntimeShader(agsl)
    private val lensShader=RuntimeShader(agsl)
    private val box=RectF();private val row=RectF();private val clip=Path()
    private val paint=Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
    private val tint=Paint().apply{colorFilter=PorterDuffColorFilter(ui.accent,PorterDuff.Mode.SRC_IN)}
    private val material=alphaOf(if(ui.dark)0xff121212.toInt() else 0xfffafafa.toInt(),.4f)
    private val margin=ceil(24*d).toInt()
    private var panelScale=1f;private var offset=0f;private var glow=0f;private var focus=0f
    private var cellW=0;private var cellH=0
    private var oldT=-1f
    private val shadow=DockShadow(d)
    init{
        val vivid=RenderEffect.createColorFilterEffect(ColorMatrixColorFilter(ColorMatrix().apply{setSaturation(1.5f)}))
        blur.setRenderEffect(RenderEffect.createBlurEffect(8*d,8*d,vivid,Shader.TileMode.CLAMP))
    }
    fun release(){nodes.forEach{it.discardDisplayList()}}
    private inline fun RenderNode.record(w:Int,h:Int,draw:(Canvas)->Unit){
        setPosition(0,0,w,h);val g=beginRecording(w,h)
        try{draw(g)}finally{endRecording()}
    }
    private fun optics(n:RenderNode,shader:RuntimeShader,w:Int,h:Int,height:Float,depth:Float,dispersion:Boolean){
        if(height<=.01f){n.setRenderEffect(null);return}
        val r=min(w,h)*.5f
        shader.setFloatUniform("size",w.toFloat(),h.toFloat());shader.setFloatUniform("offset",0f,0f)
        shader.setFloatUniform("cornerRadii",r,r,r,r)
        shader.setFloatUniform("refractionHeight",height*d);shader.setFloatUniform("refractionAmount",-depth*d)
        shader.setFloatUniform("depthEffect",0f);shader.setFloatUniform("chromaticAberration",if(dispersion)1f else 0f)
        n.setRenderEffect(RenderEffect.createRuntimeShaderEffect(shader,"content"))
    }
    private fun capture(host:ViewGroup){
        val w=host.width+2*margin;val h=host.height+2*margin
        source.record(w,h){g->
            g.drawColor(ui.bg);g.translate((margin-host.left).toFloat(),(margin-host.top).toFloat())
            if(ui.pagePaper!=null)ui.container.background?.draw(g)
            g.translate((ui.scroll.left+ui.stage.left).toFloat(),(ui.scroll.top+ui.stage.top-ui.scroll.scrollY).toFloat())
            ui.stage.draw(g)
        }
        blur.record(w,h){it.drawRenderNode(source)}
    }
    private fun mask(c:Canvas,w:Float,h:Float){
        val r=min(w,h)/2;clip.rewind();clip.addRoundRect(0f,0f,w,h,r,r,Path.Direction.CW);c.clipPath(clip)
    }
    private val gleam=RadialGradient(0f,0f,1f,intArrayOf(Color.WHITE,Color.WHITE,0x00ffffff),floatArrayOf(0f,.5f,1f),Shader.TileMode.CLAMP)
    private val matrix=Matrix()
    private fun surface(c:Canvas,w:Float,h:Float){
        c.drawColor(material)
        if(glow<=0f)return
        c.drawColor(alphaOf(Color.WHITE,.08f*glow),BlendMode.PLUS)
        matrix.setScale(1.5f*h,1.5f*h);matrix.postTranslate(focus.coerceIn(0f,w),h/2);gleam.setLocalMatrix(matrix)
        paint.blendMode=BlendMode.PLUS;paint.shader=gleam;paint.alpha=(.15f*glow*255).roundToInt()
        c.drawRect(0f,0f,w,h,paint);paint.shader=null;paint.blendMode=BlendMode.SRC_OVER;paint.alpha=255
    }
    private fun backdrop(n:RenderNode,b:RectF,scale:Float){
        n.record(b.width().roundToInt(),b.height().roundToInt()){g->
            g.scale(1/scale,1/scale,b.width()/2,b.height()/2)
            g.translate(-margin-b.left-offset,-margin-b.top);g.drawRenderNode(blur)
        }
    }
    private fun plate(g:Canvas,b:RectF,node:RenderNode,t:Float){
        val w=b.width();val h=b.height();val s=g.save()
        g.translate(b.left,b.top);mask(g,w,h);g.drawRenderNode(node);surface(g,w,h)
        shadow.highlight(g,w,h,t);g.restoreToCount(s)
    }
    fun record(host:ViewGroup,body:RectF,pill:RectF,half:Float,hh:Float,t:Float,light:Float,scale:Float,dx:Float,dirty:Boolean){
        box.set(body);row.set(body.left,body.centerY()-hh,body.right,body.centerY()+hh)
        panelScale=scale;offset=dx;glow=light;focus=pill.centerX()-body.left
        if(dirty || !source.hasDisplayList())capture(host)
        val w=body.width().roundToInt();val h=body.height().roundToInt()
        val tw=(2*half).roundToInt().coerceAtLeast(1);val th=(2*hh).roundToInt().coerceAtLeast(1)
        if(visible.width!=w || visible.height!=h)optics(visible,panelShader,w,h,24f,24f,false)
        if(oldT!=t || cellW!=tw || cellH!=th){
            optics(tinted,rowShader,w,th,24*t,24*t,false)
            optics(combined,lensShader,tw,th,10*t,14*t,true)
            oldT=t;cellW=tw;cellH=th
        }
        backdrop(visible,box,scale);backdrop(tinted,row,1f)
        // 隐藏行和可见行复用同一组真实原生控件，不额外创建可点击项。
        // 先绘制 56dp 整行背板，再只给图文上主题色，不把透明度施加在取样层上。
        tabs.record(w,th){g->
            g.translate(-row.left,-row.top);plate(g,row,tinted,t)
            g.translate(row.left,row.top);mask(g,row.width(),row.height())
            val layer=g.saveLayer(0f,0f,row.width(),row.height(),tint)
            val zoom=DockGeometry.tabScale(t)
            for(i in 0 until host.childCount){
                val tab=host.getChildAt(i);val s=g.save()
                g.translate(tab.left-row.left,tab.top-row.top)
                mask(g,tab.width.toFloat(),tab.height.toFloat())
                g.scale(zoom,zoom,tab.width*.5f,tab.height*.5f);tab.draw(g);g.restoreToCount(s)
            }
            g.restoreToCount(layer)
        }
        // 关键点：折射发生在固定的单格坐标系，最后才做分轴拉伸。
        // 对页面和隐藏行先逆变换，避免整层跟着镜片滑动或放大两次。
        combined.record(tw,th){g->
            g.translate(tw*.5f,th*.5f);g.scale(tw/pill.width(),th/pill.height())
            g.translate(-pill.centerX(),-pill.centerY())
            val s=g.save();g.translate(-margin-offset,-margin.toFloat());g.drawRenderNode(source);g.restoreToCount(s)
            g.translate(row.left,row.top);g.drawRenderNode(tabs)
        }
    }
    fun base(c:Canvas){
        val s=c.save();c.scale(panelScale,panelScale,box.centerX(),box.centerY())
        plate(c,box,visible,1f);c.restoreToCount(s)
    }
    fun overlay(c:Canvas,pill:RectF,t:Float){
        val w=cellW.toFloat();val h=cellH.toFloat()
        val s=c.save();c.translate(pill.left,pill.top);c.scale(pill.width()/w,pill.height()/h)
        shadow.outer(c,w,h,t);mask(c,w,h)
        c.drawRenderNode(combined)
        c.drawColor(alphaOf(if(ui.dark)Color.WHITE else Color.BLACK,.10f*(1-t)))
        c.drawColor(alphaOf(Color.BLACK,.03f*t))
        shadow.highlight(c,w,h,t);shadow.inner(c,w,h,t)
        c.restoreToCount(s)
    }
}

/** 遮罩必须在单独层内挖空。不要用同心描边代替上游的模糊内阴影。 */
@android.annotation.TargetApi(33)
private class DockShadow(private val d:Float){
    private val outer=RenderNode("24dp 软投影")
    private val inner=RenderNode("8dp 偏移内阴影")
    private val p=Paint(Paint.ANTI_ALIAS_FLAG)
    private val erase=Paint(Paint.ANTI_ALIAS_FLAG).apply{blendMode=BlendMode.CLEAR}
    private val pad=ceil(48*d).toInt()
    private var prev=-1f
    private val shine=RuntimeShader("""
        uniform float2 size;
        half4 main(float2 coord) {
            float2 h=size*.5; float r=min(h.x,h.y);
            float2 q=coord-h;
            float2 v=sign(q)*max(abs(q)-h+r,0.0);
            float2 n=v/max(length(v),0.0001);
            float a=abs(dot(n,float2(0.70710678)));
            return half4(a);
        }
    """.trimIndent())
    private val pen=Paint(Paint.ANTI_ALIAS_FLAG).apply{
        blendMode=BlendMode.PLUS;style=Paint.Style.STROKE;strokeWidth=ceil(.5f*d)*2f
        maskFilter=BlurMaskFilter(.25f*d,BlurMaskFilter.Blur.NORMAL)
    }
    fun highlight(c:Canvas,w:Float,h:Float,t:Float){
        if(t<=.001f)return
        shine.setFloatUniform("size",w,h);pen.shader=shine;pen.alpha=(127.5f*t).roundToInt()
        val r=min(w,h)/2;c.drawRoundRect(0f,0f,w,h,r,r,pen)
    }
    fun outer(c:Canvas,w:Float,h:Float,t:Float){
        if(t<=.001f)return
        val width=w.toInt()+2*pad;val height=h.toInt()+2*pad
        if(!outer.hasDisplayList() || outer.width!=width || outer.height!=height){
            outer.setPosition(0,0,width,height);val g=outer.beginRecording()
            try{
                g.translate(pad.toFloat(),pad.toFloat());val r=min(w,h)*.5f
                p.color=alphaOf(Color.BLACK,.10f);p.maskFilter=BlurMaskFilter(24*d,BlurMaskFilter.Blur.NORMAL)
                g.drawRoundRect(0f,4*d,w,h+4*d,r,r,p);p.maskFilter=null
                g.drawRoundRect(0f,0f,w,h,r,r,erase)
            }finally{outer.endRecording()}
            outer.setUseCompositingLayer(true,null)
        }
        outer.setAlpha(t);val s=c.save();c.translate(-pad.toFloat(),-pad.toFloat());c.drawRenderNode(outer);c.restoreToCount(s)
    }
    fun inner(c:Canvas,w:Float,h:Float,t:Float){
        val amount=8*d*t
        if(amount<.1f)return
        if(!inner.hasDisplayList() || prev!=amount || inner.width!=w.toInt() || inner.height!=h.toInt()){
            prev=amount;inner.setPosition(0,0,w.toInt(),h.toInt());val g=inner.beginRecording()
            try{
                val r=min(w,h)*.5f;p.color=alphaOf(Color.BLACK,.15f)
                g.drawRoundRect(0f,0f,w,h,r,r,p)
                g.drawRoundRect(0f,amount,w,h+amount,r,r,erase)
            }finally{inner.endRecording()}
            inner.setRenderEffect(RenderEffect.createBlurEffect(amount,amount,Shader.TileMode.DECAL))
        }
        inner.setAlpha(t);c.drawRenderNode(inner)
    }
}
