// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import android.graphics.*
import android.view.*
import android.widget.*
import java.util.Locale
import kotlin.math.*

/** Shared with the chart unit tests. Negative and missing readings leave the chart empty. */
internal fun curve(values:List<Float>,maxGHz:Float):List<Float> = if (maxGHz<=0f || values.any { !it.isFinite() || it<=0f }) emptyList()
    else values.takeLast(40).map{(it/maxGHz).coerceIn(0f,1f)}

// The engraving on the hero is decorative. The time series lives in its own labelled panel below.
private class Tide(private val ui:MainActivity):View(ui){
    private val pen=Paint(Paint.ANTI_ALIAS_FLAG)
    private val waves=List(41){Path()}
    private val blade=Path()
    private var light:Shader?=null
    private var base:Shader?=null
    private var pool:Shader?=null
    private var sheen:Shader?=null
    private val hue=when(ui.prefs.getInt("color",0)){1->0xff04725f.toInt();2->0xff6137bd.toInt();else->0xff044da7.toInt()}
    private val glow=when(ui.prefs.getInt("color",0)){1->0xff6ffcc8.toInt();2->0xffbab2ff.toInt();else->0xff78edff.toInt()}
    override fun onSizeChanged(w:Int,h:Int,oldW:Int,oldH:Int){
        val x=w.toFloat();val y=h.toFloat()
        base=LinearGradient(0f,0f,x,y*.84f,intArrayOf(mix(hue,Color.BLACK,if(ui.dark).72f else .42f),mix(hue,Color.BLACK,.19f),hue,mix(hue,glow,.4f)),floatArrayOf(0f,.46f,.73f,1f),Shader.TileMode.CLAMP)
        pool=RadialGradient(x*.89f,y*.43f,x*.47f,alphaOf(glow,.72f),alphaOf(glow,0f),Shader.TileMode.CLAMP)
        light=LinearGradient(x*.33f,0f,x,y*.51f,intArrayOf(alphaOf(glow,.01f),alphaOf(glow,.44f),alphaOf(Color.WHITE,.9f),alphaOf(glow,.18f)),null,Shader.TileMode.CLAMP)
        sheen=LinearGradient(x*.42f,y,x,y*.08f,intArrayOf(alphaOf(glow,.0f),alphaOf(glow,.18f),alphaOf(Color.WHITE,.44f),alphaOf(glow,.0f)),null,Shader.TileMode.CLAMP)
        waves.forEachIndexed{i,path->
            val t=i/40f;path.reset();path.moveTo(x*.19f,y*(1.18f-t*.23f))
            path.cubicTo(x*(.44f+t*.39f),y*(.76f+t*.15f),x*(.65f-t*.16f),y*(-.45f+1.55f*t),x*1.09f,y*(-.17f+.8f*t))
            if(i==11){blade.set(path);blade.lineTo(x*1.2f,y);blade.lineTo(x*.45f,y*1.4f);blade.close()}
        }
    }
    override fun onDraw(c:Canvas){
        pen.style=Paint.Style.FILL;pen.shader=base;pen.alpha=255;c.drawRect(0f,0f,width.toFloat(),height.toFloat(),pen)
        pen.shader=pool;c.drawRect(0f,0f,width.toFloat(),height.toFloat(),pen);pen.shader=sheen;c.drawPath(blade,pen)
        pen.style=Paint.Style.STROKE;pen.shader=light
        waves.forEachIndexed{i,path->pen.strokeWidth=if(i==11)ui.dp(1).toFloat() else max(1f,resources.displayMetrics.density*.42f);pen.alpha=if(i==11)255 else (80+80*sin(i*.16).pow(2.0)).toInt();c.drawPath(path,pen)}
    }
}
internal class Trace(val ui:MainActivity):View(ui){
    private val values=FloatArray(40)
    private var n=0
    fun update(valuesIn:Collection<Float>,peak:Float){
        n=0
        if(peak>0f)for(v in valuesIn){
            if(!v.isFinite()||v<=0f){n=0;break}
            if(n<40)values[n++]=(v/peak).coerceIn(0f,1f)
        }
        invalidate()
    }
    val path=Path();val area=Path();val pen=Paint(Paint.ANTI_ALIAS_FLAG).apply{strokeJoin=Paint.Join.ROUND;strokeCap=Paint.Cap.ROUND}
    var fill:Shader?=null
    override fun onSizeChanged(w:Int,h:Int,ow:Int,oh:Int){fill=LinearGradient(0f,0f,0f,h.toFloat(),alphaOf(ui.accent,.23f),alphaOf(ui.accent,0f),Shader.TileMode.CLAMP)}
    override fun onDraw(c:Canvas){
        val pad=ui.dp(5).toFloat();val h=height-2*pad;val w=width-2*pad;val right=w+pad
        pen.shader=null;pen.style=Paint.Style.STROKE;pen.color=alphaOf(ui.ink,.09f);pen.strokeWidth=1f
        for(i in 0..2)c.drawLine(pad,pad+h*i/2,right,pad+h*i/2,pen)
        if(n==0)return
        path.reset();var end=0f;var last=pad
        for(i in 0 until n){
            val v=values[i]
            val x=right-((n-1)-i)*w/39f;val y=pad+h*(1-v)
            if(i==0)path.moveTo(x,y)else path.cubicTo((last+x)*.5f,end,(last+x)*.5f,y,x,y)
            end=y;last=x
        }
        area.set(path);area.lineTo(right,height.toFloat());area.lineTo(right-(n-1)*w/39f,height.toFloat());area.close()
        pen.style=Paint.Style.FILL;pen.shader=fill;c.drawPath(area,pen)
        pen.shader=null;pen.style=Paint.Style.STROKE;pen.color=ui.accent;pen.strokeWidth=ui.dp(2).toFloat();c.drawPath(path,pen)
        pen.style=Paint.Style.FILL;c.drawCircle(right,end,ui.dp(3.5f).toFloat(),pen)
    }
}

/** Same policy order and units in Overview, Readback and Policy. */
internal fun MainActivity.restrictedCpuCard(bindings:MutableList<(List<Domain>)->Unit>?=null){
    val down=downOnlyCpu
    section("CPU 系统读数", if(down) "Max 只降 · MHz" else "只读 · MHz")
    val metrics=listOf("Max","Min","Cur")
    // COUI 使用同一份域与目标信息，避免向不可见的旧布局填充读数。
    if(coui){
        card {
            val cpuRows=readings.filter { it.source!="GPU" }
            if(cpuRows.isEmpty())bodyText(this,"未读到 CPU 频率簇，请刷新。",13)
            cpuRows.forEach { domain ->
                val values=metrics.zip(domain.cpuMHz).joinToString("   ") { (name,v) -> "$name $v" }
                val detail=if(down)values+"\n"+domain.cpuTargetSummary() else values
                row(this,domain.name+" · "+domain.source,detail,icon="cpu",
                    tint=if(domain.result in listOf("floor","locked","rejected"))danger else ink)
            }
            val cpu=status.cpuSummary();val walt=status.waltSummary()
            row(this,"CPU / WALT","CPU $cpu\nWALT $walt"+if(down)" · 事件 "+status.capEventBackend() else "",
                tint=if(cpu=="交权待确认" || walt=="等待恢复")danger else ink)
            if(down && route in listOf("home","readback"))row(this,"设置 CPU Max","按簇选择频点或百分比",icon="cpu",link=true){go("cfg_freq",frequencyTitle)}
        }
        return
    }
    val cells=mutableListOf<Pair<Int,List<TextView>>>()
    val targets=mutableMapOf<Int,TextView>()
    val state=label("",13,muted,true)
    card {
        fun entry(name:String, header:Boolean=false):List<TextView>{
            val r=horizontal().apply {setPadding(dp(16),dp(9),dp(16),dp(9))}
            r.addView(label(name,if(header)13 else 14,if(header)muted else ink,!header),lp(0,-2,1.2f))
            val values=metrics.map { metric ->
                label(if(header)metric else "",if(header)13 else 14,if(header)muted else ink,!header).apply {
                    gravity=Gravity.END
                    r.addView(this,lp(0,-2,1f))
                }
            }
            addView(r,lp())
            return values
        }
        entry("频率簇",true)
        readings.forEachIndexed { i,d -> if(d.source!="GPU"){
            line(this)
            cells.add(i to entry("${d.name}\n${d.source}"))
            if(down){
                val detail=label("",13,muted).apply {setPadding(dp(16),0,dp(16),dp(12))}
                targets[i]=detail
                addView(detail,lp())
            }
        }}
        if(cells.isEmpty())bodyText(this,"未读到 CPU 频率簇，请刷新。",13)
        line(this)
        state.setPadding(dp(16),dp(12),dp(16),dp(12));addView(state,lp())
        if(down && route in listOf("home","readback"))row(this,"设置 CPU Max","按簇选择频点或百分比",icon="cpu"){go("cfg_freq",frequencyTitle)}
    }
    val update:(List<Domain>)->Unit={rows->
        for((i,labels) in cells){
            val values=rows[i].cpuMHz
            labels.forEachIndexed { j,v ->
                if(v.text!=values[j])v.text=values[j]
                v.contentDescription="${rows[i].source} ${metrics[j]} ${values[j]} MHz"
            }
            targets[i]?.let { detail ->
                val d=rows[i]
                detail.text=d.cpuTargetSummary()
                detail.setTextColor(if(d.result in listOf("floor","locked","rejected"))danger else muted)
            }
        }
        val cpu=status.cpuSummary();val walt=status.waltSummary()
        state.text=if(down) "CPU $cpu\nWALT $walt  ·  事件 ${status.capEventBackend()}" else "CPU $cpu    ·    WALT $walt"
        state.setTextColor(if(cpu=="交权待确认" || walt=="等待恢复")danger else muted)
    }
    update(readings)
    bindings?.add(update)
}

/** 两种风格共用原版波纹主卡。轮询只改读数，不重建图形或替换点击处理。 */
internal class OverviewHero(
    val frame: FrameLayout, val state: TextView, val badge: TextView,
    val track: TextView, val peak: TextView, val detail: TextView,
)

internal fun MainActivity.overviewHero(): OverviewHero {
    // 滚动容器可能不限定高度；先量内容，再让背景填满主卡。
    val frame=object: FrameLayout(this) {
        override fun onMeasure(w:Int,h:Int){
            super.onMeasure(w,h)
            getChildAt(0).measure(MeasureSpec.makeMeasureSpec(measuredWidth,MeasureSpec.EXACTLY),
                MeasureSpec.makeMeasureSpec(measuredHeight,MeasureSpec.EXACTLY))
        }
    }.apply{background=round(accent,30);clipToOutline=true}
    val artwork=heroPaper?.let{ selected -> PaperView(this,true).apply{show(selected)} } ?: Tide(this)
    frame.addView(artwork,FrameLayout.LayoutParams(-1,0))
    val content=column().apply{setPadding(dp(21),dp(18),dp(18),dp(20))}
    val white=Color.WHITE
    val top=horizontal()
    val state=label(if(connected || demo)status.summary() else if(currentError.isBlank())"检查连接中" else "模块未连接",16,white,true)
    top.addView(state,lp(0,-2,1f))
    val jump=label(when{demo->"只读预览";!connected->"连接";else->status["soc"]?.uppercase()?:"设备"},12,white,true).apply{
        background=round(alphaOf(0xff071934.toInt(),.62f),20);setPadding(dp(12),dp(7),dp(12),dp(7));gravity=Gravity.CENTER;maxWidth=dp(132);maxLines=2
    }
    top.addView(jump);content.addView(top,lp())
    val track=label("CPU 实时最高频率",13,alphaOf(white,.93f))
    content.addView(track,lp().apply{topMargin=dp(23)})
    val ghz=horizontal()
    val peak=label("—",if(resources.configuration.fontScale>1.25f)43 else 57,white,true).apply {
        letterSpacing=-.045f;isSingleLine=true
        // Reserve a complete reading even before the first poll or if a reading is missing.
        minimumWidth=kotlin.math.ceil(paint.measureText("8.88")).toInt()+dp(1)
    }
    ghz.addView(peak,lp(-2,-2));ghz.addView(label("GHz",17,white,true),lp(-2,-2).apply{marginStart=dp(8);gravity=Gravity.BOTTOM;bottomMargin=dp(9)})
    content.addView(ghz,lp().apply{topMargin=dp(4)})
    val detail=label("",14,white,true).apply{setLineSpacing(dp(3).toFloat(),1f)}
    content.addView(detail,lp().apply{topMargin=dp(12)})
    frame.addView(content,FrameLayout.LayoutParams(-1,-2))
    frame.isFocusable=true;frame.setOnClickListener{if(!connected&&!demo)requestConnection() else go("monitor","实时监控")}
    if(demo){
        jump.isFocusable=true;jump.contentDescription="只读预览，点此连接本机模块";jump.setOnClickListener{requestConnection()}
        top.post { val rect=Rect();jump.getHitRect(rect);rect.inset(-dp(5),-dp(9));top.touchDelegate=TouchDelegate(rect,jump) }
    }
    frame.foreground=pressed(radius=30)
    return OverviewHero(frame,state,jump,track,peak,detail)
}

internal fun MainActivity.drawHome(){
    val hero=overviewHero()
    val state=hero.state;val peak=hero.peak;val detail=hero.detail
    page.addView(hero.frame,lp().apply{bottomMargin=dp(10)})
    if(demo) button("连接本机模块 · 申请 Root", !busy) { requestConnection() }
    if(!demo&&!connected){
        note(currentError.ifBlank{"正在检查模块连接…"})
        button("重新连接",!busy){requestConnection()}
        button("查看示例界面",!busy,true){resetPreview()}
        return
    }
    val notes=mutableListOf<(List<Domain>)->Unit>()
    val chart=Trace(this)
    val sampleInfo=label("",13,muted)
    card {
        val strip=horizontal().apply{setPadding(dp(18),dp(12),dp(18),dp(7))}
        strip.addView(label("频率轨迹",16,ink,true),lp(0,-2,1f));strip.addView(sampleInfo)
        addView(strip,lp());addView(chart,lp(-1,dp(59)).apply{marginStart=dp(13);marginEnd=dp(13);bottomMargin=dp(10)})
        isFocusable=true;setOnClickListener{go("monitor","实时监控")};foreground=pressed()
    }
    val domains=readings
    if(restrictedCpu)restrictedCpuCard(notes)
    section(if(restrictedCpu)"GPU 上限" else "当前上限","读回值 / 硬件峰值")
    card {
        domains.forEachIndexed {i,dom->
            if(restrictedCpu && dom.source!="GPU")return@forEachIndexed
            val bar=horizontal().apply{setPadding(dp(18),dp(12),dp(18),dp(7))}
            val title=label(dom.name,15,ink,true)
            if(restrictedCpu)notes.add { rows ->
                val result=rows[i].result
                title.text="GPU · "+when {
                    status["handoff_pending"]=="1" -> "交权中"
                    result=="inactive" -> "未启用"
                    else -> gpuResultLabel(result)
                }
            }
            bar.addView(title,lp(0,-2,1f))
            val amount=label("",14,muted,true);bar.addView(amount);addView(bar,lp())
            bar.minimumHeight=dp(48);bar.isFocusable=true;bar.background=pressed(radius=14)
            bar.setOnClickListener{go("cfg_freq",frequencyTitle,dom.source)}

            val tint=if(dom.source=="GPU")if(dark)0xff60dcc5.toInt() else 0xff159d88.toInt() else accent
            val trackBar=FrameLayout(this@drawHome).apply{background=round(mix(surface,ink,.085f),5);clipToOutline=true}
            val filled=View(this@drawHome).apply{background=round(tint,5);pivotX=0f}
            trackBar.addView(filled,FrameLayout.LayoutParams(-1,-1));addView(trackBar,lp(-1,dp(7)).apply{marginStart=dp(18);marginEnd=dp(18);bottomMargin=dp(8)})
            notes.add {rows->
                val d=rows.getOrNull(i)
                val mismatch=dom.source=="GPU" && d!=null && d.targetKHz>0 && d.khz>0 && d.targetKHz!=d.khz
                if(dom.source=="GPU")amount.setTextColor(if(mismatch||d?.result=="locked"||d?.result=="rejected")danger else muted)
                amount.text=(if(mismatch)"未匹配  " else "")+"${d?.amount?:"—"} / ${((d?.maxKHz?:0L)/1000.0).roundToInt()} MHz"
                filled.scaleX=d?.pct?:0f
            }
        }
        row(this,if(downOnlyCpu)"设置 GPU 上限" else frequencyTitle,"选择硬件档位或百分比",icon=if(restrictedCpu)"gpu" else "cpu"){
            go("cfg_freq",frequencyTitle,if(restrictedCpu)"GPU" else "")
        }
        row(this,"策略与读回明细",icon="sliders"){go("readback","上限明细")}
    }
    card {
        row(this,"调度模式",value=if(conf["STRATEGY"]=="smart")"智能调度" else "固定限频",icon="layers"){go("policy","调度模式")}
        row(this,"能耗统计",icon="leaf"){go("energy","能耗统计")}
        row(this,"守护管理",icon="power"){go("manage","守护管理")}
    }
    refreshReadings={
        val title=status.summary()
        if(state.text!=title)state.text=title
        val now=if(restrictedCpu)status.peak() else if(status.running())corePeak else "—"
        if(peak.text!=now)peak.text=now
        detail.text="SoC  ${status.unitValue("temp","°C")}    ·    电量  ${status.unitValue("batt","%")}" 
        sampleInfo.text=when{demo->"示例曲线";historyHz.isEmpty()->"等待有效采样";else->"${historyHz.size} 个采样点"}
        chart.contentDescription="CPU 最高频率，${sampleInfo.text}，当前 ${peak.text} GHz"
        val updated=readings
        chart.update(historyHz,updated.traceCeilingGHz())
        notes.forEach {it(updated)}
    };refreshReadings?.invoke()
}

internal fun MainActivity.demoSample(){
    demo=true
    conf=fields("""STRATEGY=cap
PERF_STRENGTH=60
CPU_PCT_LITTLE=68
CPU_PCT_BIG=62
GPU_PCT=52
APP_PROFILE=1
FAS_ENABLED=0
FAS_OBSERVE=0
THREAD_ALLOC=0
THREAD_ALLOC_GAME=0
FSM_BOUNDS=1
FSM_LEARN=1
KERNEL_TUNE=2
SCREEN_POLICY=cap
AUTO_BATT=1
QUIET_NIGHT=1""")
    status=fields("""alive=1
disabled=0
safemode=0
paused=0
state=normal
screen=on
strat=0
soc=SM8850
ver=2.6 Beta4
batt=76
temp=39
cpu_0=3628800
cpu_6=4608000
cpukey_0=CPU_PCT_LITTLE
cpukey_6=CPU_PCT_BIG
cpucur_0=2419200
cpucur_6=2841600
cpu_cap0=3,2467584,2419200,2419200,base,0
cpu_cap1=0,2856960,2841600,2841600,base,0
gpu_cap=624000000,615000000,615000000,1,0
gpu_max=1200000000
fas_api=2
fas_tune_api=2
ta_tune_api=1
energy_mj=1465000
stat_on_ms=963000
stat_power=on
stat_off_ms=750000
stat_off_uah=12800
stat_idle_ms=1800000
stat_idle_uah=17300""")
    cores=mapOf("corehz_6" to "2112000")
    historyHz.clear();historyHz.addAll(listOf(1.2f,1.65f,1.28f,1.2f,1.7f,1.8f,2.6f,2.3f,1.6f,1.28f,1.47f,2.3f,1.9f,2.5f,1.6f,1.25f,1.27f,1.2f,1.85f,1.65f,1.79f,2.3f,2.68f,2.4f,1.4f,1.31f,1.62f,1.6f,1.52f,2.1f,2.5f,2.2f,2.4f,1.8f,1.6f,1.7f,1.2f,1.7f,1.55f,2.112f))
}
