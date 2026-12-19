// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
@file:Suppress("DEPRECATION")
package com.mess1on.socfreqcap

import android.app.Activity
import android.content.*
import android.os.Bundle

/** Separate from RootShell and AI. Only picker's read grant is used, and only for this import. */
internal class BackgroundEditor(private val ui:MainActivity){
    var state:Paper?=null
        private set
    var draft:Paper?=null
        private set
    var busyLabel=""
        private set
    var problem=""
        private set
    private var picking=false
    private var generation=0L
    private var dirty=false
    private val context=ui.applicationContext
    private val lowRam=ui.isLowRam()
    private val editing get()=ui.route=="wallpaper"
    private val busy get()=busyLabel.isNotEmpty()

    // One process-wide lane serializes save/load even if the activity gets recreated during I/O.
    private fun <T> task(title:String, work:()->T, done:(T)->Unit){
        if(busy)return
        val token=++generation
        busyLabel=title;problem=""
        if(editing)ui.render()
        PaperStore.worker.execute{
            val result=try{ Result.success(work()) }
                catch(_:OutOfMemoryError){Result.failure(IllegalStateException("图片太大，请换一张较小的图片"))}
                catch(e:Exception){Result.failure(e)}
            ui.main.post{
                if(ui.isDestroyed || ui.isFinishing || token!=generation)return@post
                busyLabel=""
                result.fold(onSuccess=done,onFailure={e->
                    problem=when(e){
                        is SecurityException->"读不到这张图片，请重新选择"
                        is IllegalStateException, is IllegalArgumentException -> e.message?.takeIf {it in setOf("图片过大或无法读取，请选择 32 MB 以内的图片","图片太大，请换一张较小的图片","图片尺寸不支持","图片为空","背景保存失败")}?:"图片不可用，请换一张重试"
                        else->"无法处理图片，请检查格式和可用空间"
                    }
                    if(editing)ui.render()
                    val next=waiting;waiting=null
                    if(next!=null && editing)importImage(next)
                })
            }
        }
    }
    fun restore(bundle:Bundle?){
        picking=bundle?.getBoolean("paper.pick")==true
        val returnToEditor=picking || bundle?.getBoolean("paper.editor")==true
        if(returnToEditor && !editing){
            ui.index=roots.indexOfFirst { it.name=="about" }
            ui.history=wallpaperStack(bundle?.getBoolean("paper.settings")==true, bundle?.getBoolean("paper.theme")==true)
            ui.render(false)
        }
        task("读取背景",{PaperStore.load(context,lowRam)}){loaded->
            state=loaded
            if(editing && draft==null)draft=loaded
            if(loaded!=null)ui.applyPaper() else if(editing)ui.render()
            val incoming=waiting
            waiting=null
            if(incoming!=null && editing)importImage(incoming)
        }
    }
    private var waiting:android.net.Uri?=null
    fun saveInstance(out:Bundle){
        out.putBoolean("paper.pick",picking);out.putBoolean("paper.editor",editing)
        if(editing){
            out.putBoolean("paper.settings",ui.history.any { it.name=="settings" })
            out.putBoolean("paper.theme",ui.history.any { it.name=="theme" })
        }
    }
    fun open(){
        draft=state;dirty=false
        ui.go("wallpaper","自定义背景")
    }
    fun pick(){
        if(busy || picking)return
        val intent=Intent(Intent.ACTION_OPEN_DOCUMENT).apply{
            type="image/*";addCategory(Intent.CATEGORY_OPENABLE)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            putExtra(Intent.EXTRA_LOCAL_ONLY,true)
        }
        try{picking=true;ui.startActivityForResult(intent,PICK)}catch(_:Exception){
            picking=false;ui.toast("无法打开系统图片选择器")
        }
    }
    fun receive(code:Int,data:Intent?){
        if(!picking)return
        picking=false
        if(code!=Activity.RESULT_OK || !editing)return
        val uri=data?.data ?:return ui.toast("没有读取到图片")
        if(busy)waiting=uri else importImage(uri)
    }
    private fun importImage(uri:android.net.Uri){
        val style=draft?.style?:state?.style?:PaperStyle()
        task("正在读取图片",{
            val raw=PaperStore.importPhoto(context,uri,lowRam)
            Paper(raw,PaperStore.soften(raw,style.blur),style)
        }){photo->
            if(editing){draft=photo;dirty=true;ui.render(false)}
        }
    }
    fun update(style:PaperStyle){
        if(busy || !editing)return
        val old=draft ?:return
        if(style==old.style)return
        if(style.blur!=old.style.blur){
            task("生成模糊预览",{PaperStore.soften(old.picture,style.blur)}){result->
                if(editing){draft=Paper(old.picture,result,style);dirty=true;ui.render()}
            }
        }else{
            draft=old.copy(style=style);dirty=true;problem="";ui.render()
        }
    }
    fun apply(reset:Boolean=false){
        if(busy || !editing)return
        val next=if(reset)null else draft?:return
        task(if(reset)"正在恢复" else "正在保存",{PaperStore.save(context,next)}){
            state=next;draft=next;dirty=false;problem=""
            ui.applyPaper()
            ui.toast(if(reset)"已恢复默认背景" else "背景已应用")
        }
    }
    fun interceptBack():Boolean{
        if(!editing)return false
        if(busy){ui.toast("正在处理背景，请稍候");return true}
        if(dirty){
            ui.ask("放弃未应用的背景？","当前背景不会改变。","放弃"){
                dirty=false;draft=null;problem="";ui.back()
            };return true
        }
        draft=null;return false
    }
    val changed get()=dirty
    companion object{const val PICK=4806}
}
