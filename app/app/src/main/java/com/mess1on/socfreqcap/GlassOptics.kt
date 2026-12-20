// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.graphics.*
import android.os.Build
import android.view.View
import kotlin.math.min

/** 背景 → 取样变换 → Backdrop 透镜 → 读字衬底 → 镜面高光。仅取应用自身给出的位图。 */
internal class GlassOptics(private val ui:MainActivity){
    private var bitmap:Bitmap?=null
    private var sampler:BitmapShader?=null
    private val matrix=Matrix()
    private var lens:Shader?=null
    private var oldX=Float.NaN; private var oldY=Float.NaN
    private var oldW=0f; private var oldH=0f
    private var oldBounds=RectF()
    private val paint=Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
    private val vivid=ColorMatrixColorFilter(ColorMatrix().apply{setSaturation(1.26f)})
    private var disabled=false
    private val factor=ui.resources.displayMetrics.density
    private val edge=RectF()
    private var shine:Shader?=null
    private var wash:Shader?=null
    private var lastWidth=0f;private var lastHeight=0f
    companion object { private var program:String?=null }

    /** src 为整张纹理在控件坐标中的范围。局部的镜片位置和输入纹理分开变换。 */
    private var generation=0
    private var oldHeight=-1f;private var oldAmount=-1f
    private var oldSpread=-1f;private var oldDepth=-1f
    fun image(c:Canvas,map:Bitmap,src:RectF,box:RectF,r:Float,heightDp:Float,amountDp:Float,dispersion:Float,depth:Float=0f){
        if(box.isEmpty || src.isEmpty)return
        val fresh=bitmap!==map
        if(fresh){
            sampler=BitmapShader(map,Shader.TileMode.CLAMP,Shader.TileMode.CLAMP).apply{
                if(Build.VERSION.SDK_INT>=33)setFilterMode(BitmapShader.FILTER_MODE_LINEAR)
            }
            bitmap=map
        }
        val input=sampler?:return
        val update=fresh||oldX!=src.left||oldY!=src.top||oldW!=src.width()||oldH!=src.height()||box!=oldBounds
        if(update){
            matrix.setScale(src.width()/map.width,src.height()/map.height);matrix.postTranslate(src.left,src.top)
            input.setLocalMatrix(matrix)
            oldX=src.left;oldY=src.top;oldW=src.width();oldH=src.height();oldBounds.set(box)
        }
        val gpu=Build.VERSION.SDK_INT>=33 && c.isHardwareAccelerated && !disabled && heightDp>.01f
        if(gpu && (update || lens==null || generation!=map.generationId || heightDp!=oldHeight ||
                    amountDp!=oldAmount || oldSpread!=dispersion || depth!=oldDepth))try {
            generation=map.generationId;oldHeight=heightDp;oldAmount=amountDp;oldSpread=dispersion;oldDepth=depth
            lens=effect(input,box,r,heightDp,amountDp,dispersion,depth)
        }catch(t:RuntimeException){
            disabled=true;lens=null
            android.util.Log.w("SocOptics","设备未支持玻璃着色器，改用模糊纹理",t)
        }
        paint.shader=if(gpu)lens?:input else input;paint.colorFilter=vivid
        paint.alpha=255;paint.style=Paint.Style.FILL
        c.drawRoundRect(box,r,r,paint);paint.shader=null;paint.colorFilter=null
    }
    @android.annotation.TargetApi(33)
    private fun effect(input:BitmapShader,box:RectF,r:Float,h:Float,a:Float,spread:Float,depth:Float):Shader{
        val src=program?:ui.resources.openRawResource(R.raw.backdrop_lens).bufferedReader().use{it.readText()}.also{program=it}
        val shader=(lens as? RuntimeShader)?:RuntimeShader(src)
        val radius=min(r,min(box.width(),box.height())*.5f)
        shader.setInputShader("content",input)
        shader.setFloatUniform("size",box.width(),box.height())
        shader.setFloatUniform("offset",-box.left,-box.top)
        shader.setFloatUniform("cornerRadii",radius,radius,radius,radius)
        shader.setFloatUniform("refractionHeight",min(h*factor,radius*.92f))
        shader.setFloatUniform("refractionAmount",-a*factor)
        shader.setFloatUniform("depthEffect",depth)
        shader.setFloatUniform("chromaticAberration",spread)
        return shader
    }
    fun finish(c:Canvas,box:RectF,r:Float,body:Int,rim:Float=1f){
        if(box.isEmpty)return
        if(rim<=.001f){
            paint.style=Paint.Style.FILL;paint.color=body;c.drawRoundRect(box,r,r,paint);return
        }
        val w=box.width();val h=box.height()
        if(shine==null || w!=lastWidth || h!=lastHeight){
            val light=Color.WHITE
            shine=LinearGradient(0f,0f,w,h,intArrayOf(alphaOf(light,.99f),alphaOf(light,.26f),alphaOf(light,.94f),alphaOf(light,.10f),alphaOf(light,.75f)),floatArrayOf(0f,.36f,.66f,.81f,1f),Shader.TileMode.CLAMP)
            wash=LinearGradient(0f,0f,0f,h,intArrayOf(alphaOf(light,if(ui.dark).14f else .38f),alphaOf(light,.01f),alphaOf(light,0f),alphaOf(light,if(ui.dark).06f else .15f)),floatArrayOf(0f,.26f,.75f,1f),Shader.TileMode.CLAMP)
            lastWidth=w;lastHeight=h
        }
        val save=c.save();c.translate(box.left,box.top)
        edge.set(0f,0f,w,h)
        paint.style=Paint.Style.FILL;paint.color=body;c.drawRoundRect(edge,r,r,paint)
        paint.shader=wash;paint.alpha=(75*rim.coerceIn(0f,1f)).toInt();c.drawRoundRect(edge,r,r,paint)
        paint.shader=null;paint.style=Paint.Style.STROKE;paint.strokeWidth=factor*1.5f
        paint.color=alphaOf(Color.BLACK,.065f*rim);edge.inset(.95f*factor,.95f*factor)
        c.drawRoundRect(edge,r-factor,r-factor,paint)
        val t=factor*rim;edge.set(t*.5f,t*.5f,w-t*.5f,h-t*.5f)
        paint.strokeWidth=t;paint.alpha=((if(ui.dark)127 else 245)*rim.coerceIn(0f,1f)).toInt();paint.shader=shine
        c.drawRoundRect(edge,r,r,paint);paint.shader=null;c.restoreToCount(save)
    }
}
