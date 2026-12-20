// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.app.Dialog
import android.content.*
import android.graphics.Color
import android.graphics.drawable.ColorDrawable
import android.text.InputType
import android.view.*
import android.widget.*

import com.mess1on.socfreqcap.coui.Action
import com.mess1on.socfreqcap.coui.Document
import com.mess1on.socfreqcap.coui.Panel

internal fun interface PanelClose { fun dismiss() }

internal fun MainActivity.sheet(title:String,create:(LinearLayout,PanelClose)->Unit){
    if(isDestroyed || isFinishing)return
    couiHost?.let { host ->
        val items = host.collect { create(page, PanelClose(host::dismiss)) }
        host.show(Panel.Content(title, items))
        return
    }
    modal?.dismiss()
    val d=Dialog(this,if(dark)android.R.style.Theme_Material_Dialog_NoActionBar else android.R.style.Theme_Material_Light_Dialog_NoActionBar)
    val panel=column().apply {background=round(surface,30);setPadding(dp(12),dp(10),dp(12),dp(16));clipToOutline=true}
    val top=horizontal().apply{setPadding(dp(9),0,0,dp(7))}
    top.addView(label(title,20,ink,true),lp(0,-2,1f))
    top.addView(iconButton("close","关闭"){d.dismiss()},lp(dp(48),dp(48)));panel.addView(top,lp())
    val inner=column();val scroll=ScrollView(this).apply{addView(inner);isVerticalScrollBarEnabled=true}
    panel.addView(scroll,lp(-1,-2,1f));create(inner,PanelClose(d::dismiss))
    val root=FrameLayout(this).apply{setPadding(dp(10),dp(8),dp(10),dp(12));addView(panel,FrameLayout.LayoutParams(-1,-2))}
    d.setContentView(root);d.setCanceledOnTouchOutside(true)
    val win=d.window?:return
    win.setBackgroundDrawable(ColorDrawable(Color.TRANSPARENT));win.setGravity(Gravity.BOTTOM);win.setDimAmount(.32f)
    win.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)
    scroll.overScrollMode=View.OVER_SCROLL_NEVER
    win.setWindowAnimations(if(motion) R.style.SheetAnim else 0)
    d.setOnDismissListener{panel.animate().cancel();if(modal===d)modal=null}
    val w=minOf(resources.displayMetrics.widthPixels,dp(600));val h=(resources.displayMetrics.heightPixels*.80f).toInt()
    root.measure(View.MeasureSpec.makeMeasureSpec(w,View.MeasureSpec.EXACTLY),View.MeasureSpec.makeMeasureSpec(h,View.MeasureSpec.AT_MOST))
    win.setLayout(w,root.measuredHeight.coerceAtMost(h))
    if(motion)panel.translationY=dp(level.sheetDp).toFloat()
    modal=d;d.show()
    if(motion)panel.animate().translationY(0f).setDuration(level.bodyMs)
        .setInterpolator(android.view.animation.PathInterpolator(.22f,.06f,.2f,1f)).start()
}
internal fun MainActivity.ask(title:String,detail:String,positive:String="确认",yes:()->Unit){
    couiHost?.let {
        val destructive=positive in setOf("恢复默认","清除","移除","删除","放弃","导入","恢复")
        it.show(Panel.Confirm(title,detail,positive,yes,destructive));return
    }
    sheet(title){box,d->
        bodyText(box,detail);val buttons=horizontal()
        buttons.addView(actionLabel("取消",true){d.dismiss()},lp(0,-2,1f).apply{marginEnd=dp(9)})
        buttons.addView(actionLabel(positive){d.dismiss();yes()},lp(0,-2,1f));box.addView(buttons,lp().apply{topMargin=dp(12)})
    }
}
internal fun MainActivity.choose(title:String,options:List<String>,selected:Int=-1,chosen:(Int)->Unit){
    if(options.isEmpty())return toast("没有可用选项")
    couiHost?.let { it.show(Panel.Choice(title,options.toList(),selected,chosen));return }
    sheet(title){box,d->options.forEachIndexed{i,text->
        val view=label(text,16,if(i==selected)accent else ink,i==selected).apply {
            minimumHeight=dp(53);gravity=Gravity.CENTER_VERTICAL;isFocusable=true;isSelected=i==selected
            setPadding(dp(16),dp(9),dp(14),dp(9));background=pressed(if(i==selected)alphaOf(accent,.1f) else Color.TRANSPARENT)
            setOnClickListener{d.dismiss();chosen(i)}
        };box.addView(view,lp())
    }}
}
internal fun MainActivity.input(title:String,hint:String,initial:String="",numeric:Boolean=false,done:(String)->Unit){
    couiHost?.let { it.show(Panel.Input(title,hint,initial,numeric,done));return }
    sheet(title){box,d->
        val edit=EditText(this).apply{
            setTextColor(ink);setHintTextColor(muted);textSize=16f;this.hint=hint
            if(numeric)inputType=InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_FLAG_SIGNED
            else inputType=InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            minLines=if(numeric)1 else 3;maxLines=8;gravity=Gravity.START or Gravity.TOP;setText(initial);setSelection(length())
            background=round(bg,17);setPadding(dp(14),dp(14),dp(14),dp(14));isSaveEnabled=false
        };box.addView(edit,lp());box.addView(actionLabel("确定"){val s=edit.text.toString();d.dismiss();done(s)},lp().apply{topMargin=dp(14)})
    }
}
internal fun MainActivity.showText(title:String,text:String){
    couiHost?.let { host ->
        host.show(Panel.Content(title,listOf(Action("复制内容",true,true){
            (getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).setPrimaryClip(ClipData.newPlainText(title,text))
            host.dismiss();toast("已复制")
        },Document(text))))
        return
    }
    sheet(title){box,d->
        box.addView(actionLabel("复制内容",true){
            (getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).setPrimaryClip(ClipData.newPlainText(title,text));toast("已复制");d.dismiss()
        },lp())
        box.addView(label(text,14).apply{setTextIsSelectable(true);setPadding(dp(10),dp(16),dp(10),dp(12))},lp())
    }
}
