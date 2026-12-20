// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
@file:Suppress("DEPRECATION")
package com.mess1on.socfreqcap

import androidx.activity.ComponentActivity
import androidx.activity.addCallback
import android.app.AlertDialog
import android.app.Dialog
import android.content.*
import android.content.res.Configuration
import android.graphics.Color
import android.os.*
import android.provider.Settings
import android.text.InputType
import android.view.*
import android.view.inputmethod.InputMethodManager
import android.widget.*
import org.json.JSONObject
import java.util.concurrent.Executors
import kotlin.math.*

internal data class Screen(val name:String,val title:String,val param:String="",var y:Int=0)
internal data class AppEntry(val pkg:String,val mode:String,val source:String="")
internal class AppBook {
    var entries:List<AppEntry> = emptyList()
    var installed:List<Pair<String,String>> = emptyList()
    var whitelist:List<String> = emptyList()
    var loaded=false
}
internal val roots = mainTabs.map { Screen(it.route, it.title) }

internal class MainActivity:ComponentActivity(){
    var couiHost: CouiHost? = null
        private set
    fun refreshCouiTheme() {
        prepareTheme()
        chrome()
    }
    private fun mount(position: Int = 0) {
        couiHost = null
        refreshReadings = null
        if (coui) {
            // 原生业务声明块仍以 LinearLayout 作接收者，不将它挂到界面上。
            page = column()
            val host = CouiHost(this)
            couiHost = host
            setContentView(host.view)
        } else {
            setContentView(layout())
        }
        render(false, position)
    }
    private fun position() = if (!coui && ::scroll.isInitialized) scroll.position else 0
    val prefs:SharedPreferences by lazy {
        // Keep existing preview preferences across in-place updates.
        getSharedPreferences(if (BuildConfig.SOC_PREVIEW) "prism" else "soc-ui", MODE_PRIVATE)
    }
    var dark=false;var glass=true;var accent=0xff0065d8.toInt()
    private var animationsEnabled=true
    val motion get()=FlowMotion.allowed(prefs.getBoolean("motion",true),animationsEnabled)
    var level=MotionLevel.BALANCED
        private set
    fun changeLevel(selected:MotionLevel){
        level=selected
        prefs.edit().putString("motionLevel",selected.key).apply()
    }
    private fun stopEntrance(){
        page.animate().cancel()
        page.alpha=1f
        page.translationX=0f
    }
    private fun syncMotion(){
        level=MotionLevel.saved(prefs.getString("motionLevel",null))
        animationsEnabled=if(Build.VERSION.SDK_INT>=26)android.animation.ValueAnimator.areAnimatorsEnabled()
            else runCatching { Settings.Global.getFloat(contentResolver,Settings.Global.ANIMATOR_DURATION_SCALE,1f)>0f }.getOrDefault(true)
        if(!motion && ::page.isInitialized){
            stopEntrance()
            if(::dock.isInitialized)dock.settle(index)
        }
    }
    fun applyMotion(enabled:Boolean){
        prefs.edit().putBoolean("motion",enabled).apply()
        syncMotion()
    }
    var style=StyleSpec.load(null,false,0,true,false)
        private set
    val coui get()=style.coui
    val ink get()=style.text
    val muted get()=style.secondary
    val danger get()=style.error
    val surface get()=style.card
    val bg get()=style.bg
    var index=0
    var history=mutableListOf(roots[0].copy())
    val route get()=history.last().name
    val args get()=history.last().param
    lateinit var container:FrameLayout;lateinit var scroll:StableScroll;lateinit var page:LinearLayout
    private lateinit var tabHeader:FrameLayout
    lateinit var stage:LinearLayout
    lateinit var dock:LiquidDock;lateinit var busyView:TextView
    var modal:Dialog?=null;var insetTop=0;var insetBottom=0
    var currentError="";var demo=false;var connected=false;var started=false
    var epoch=0L;var pending=false;var polling=false
    var link=ModuleBackend.Connection()
    val rootDir get()=link.module
    val ready get()=connected && !demo && status["disabled"]!="1" && link.apiPath!=null
    val active get()=connected && !demo && status.running()
    val busy get()=pending
    val frequencyCatalog=FrequencyCatalog()
    var conf:Fields=emptyMap()
    var readings:List<Domain> = emptyList()
        private set
    var status:Fields=emptyMap()
        set(next){
            if(field.cpuMode()!=next.cpuMode())undo=null
            field=next
            frequencyCatalog.clear()
            readings=next.domains()
        }
    var installed:List<Pair<String,String>> = emptyList()
    val appsState=AppBook();var logs="";var source="all"
    lateinit var paper:BackgroundEditor
    lateinit var appIcons:AppIcons
    var corePeak="—"
        private set
    var cores:Fields=emptyMap()
        set(value){field=value;corePeak=value.peak()}
    val historyHz=ArrayDeque<Float>()
    var refreshReadings:(()->Unit)?=null
    var undo:Pair<Fields,Fields>?=null
    val io=Executors.newSingleThreadExecutor { r->Thread(r,"Soc-IO").apply{isDaemon=true} }
    val main=Handler(Looper.getMainLooper())
    val tick=object:Runnable{override fun run(){if(started&&!isFinishing&&!isDestroyed){poll();main.postDelayed(this,3000)}}}

    override fun onCreate(state:Bundle?){
        super.onCreate(state)
        onBackPressedDispatcher.addCallback(this) { back() }
        paper=BackgroundEditor(this)
        appIcons=AppIcons(this, isLowRam())
        prepareTheme();chrome()
        demo=BuildConfig.SOC_PREVIEW && !prefs.getBoolean("connect",false)
        if(demo)demoSample()
        mount()
        paper.restore(state)
        if(!demo)connect()
    }
    override fun onConfigurationChanged(c:Configuration){super.onConfigurationChanged(c);redress()}
    override fun onSaveInstanceState(out:Bundle){paper.saveInstance(out);super.onSaveInstanceState(out)}
    override fun onActivityResult(request:Int,result:Int,data:Intent?){super.onActivityResult(request,result,data);if(request==BackgroundEditor.PICK)paper.receive(result,data)}
    override fun onResume(){super.onResume();syncMotion();couiHost?.refresh();started=true;if(route=="access")render();GameWatchService.syncPanelRecents(this);main.removeCallbacks(tick);main.postDelayed(tick,900)}
    override fun onPause(){
        started=false;main.removeCallbacks(tick)
        if(!coui){stopEntrance();dock.settle(index)}
        super.onPause()
    }
    override fun onDestroy(){epoch++;started=false;main.removeCallbacksAndMessages(null);modal?.dismiss();couiHost=null;appIcons.close();io.shutdownNow();super.onDestroy()}
    fun toast(s:String){
        if(isFinishing || isDestroyed)return
        val host=couiHost
        if(host!=null)host.notifyUser(s) else Toast.makeText(this,s,Toast.LENGTH_SHORT).show()
    }
    fun applyPaper(){
        if(coui){render();return}
        container.background=pagePaper?.let{PaperSurface(it,bg)} ?: android.graphics.drawable.ColorDrawable(bg)
        protectBars()
        render()
    }
    private fun protectBars(){
        val scrim=if(coui || pagePaper==null)Color.TRANSPARENT else alphaOf(bg,.82f)
        window.statusBarColor=scrim
        window.navigationBarColor=if(Build.VERSION.SDK_INT<26&&!dark)Color.BLACK else scrim
    }

    private fun prepareTheme(){
        dark=when(prefs.getString("scheme","auto")){"light"->false;"dark"->true;else->resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK==Configuration.UI_MODE_NIGHT_YES}
        style=StyleSpec.load(prefs.getString("uiStyle",null),dark,prefs.getInt("color",0),prefs.getBoolean("glass",true),isLowRam())
        glass=style.refraction;accent=style.tint;syncMotion()
    }
    fun chooseStyle(next:String){
        if(next !in listOf("liquid","coui")||next==style.key||busy)return
        prefs.edit().putString("uiStyle",next).apply();redress()
    }
    fun isLowRam()=(getSystemService(ACTIVITY_SERVICE) as? android.app.ActivityManager)?.isLowRamDevice==true
    private fun chrome(){
        protectBars()
        if(Build.VERSION.SDK_INT>=29)window.isNavigationBarContrastEnforced=false
        var flags=View.SYSTEM_UI_FLAG_LAYOUT_STABLE or View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN or View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
        if(!dark)flags=flags or View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR or if(Build.VERSION.SDK_INT>=26)View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR else 0
        window.decorView.systemUiVisibility=flags
    }
    fun redress(){
        val y=position()
        if(!coui)stopEntrance()
        modal?.dismiss();prepareTheme();chrome();mount(y)
    }

    private fun layout():View{
        container=FrameLayout(this).apply{background=pagePaper?.let{PaperSurface(it,bg)} ?: android.graphics.drawable.ColorDrawable(bg)}
        scroll=StableScroll(this)
        stage=column().apply{isFocusableInTouchMode=true;clipToPadding=false;clipChildren=false}
        page=column()
        scroll.addView(stage,FrameLayout.LayoutParams(-1,-2))
        container.addView(scroll,FrameLayout.LayoutParams(-1,-1))
        tabHeader=FrameLayout(this)
        container.addView(tabHeader,FrameLayout.LayoutParams(-1,dp(64),Gravity.TOP))
        dock=LiquidDock(this)
        container.addView(dock,FrameLayout.LayoutParams(-1,dock.hostHeight,Gravity.CENTER_HORIZONTAL or Gravity.BOTTOM))
        busyView=label("",14f,ink,true).apply{visibility=View.GONE;gravity=Gravity.CENTER;setPadding(dp(18),dp(10),dp(18),dp(10));background=round(surface,20);elevation=dp(8).toFloat()}
        container.addView(busyView,FrameLayout.LayoutParams(-2,-2,Gravity.TOP or Gravity.CENTER_HORIZONTAL).apply{topMargin=dp(9)})
        container.setOnApplyWindowInsetsListener { v,i ->
            insetTop=i.systemWindowInsetTop; insetBottom=i.systemWindowInsetBottom
            v.setPadding(i.systemWindowInsetLeft,insetTop,i.systemWindowInsetRight,0)
            positionBars(); i
        }
        container.addOnLayoutChangeListener { v,l,_,r,_,oldLeft,_,oldRight,_ ->
            if (v===container && r-l!=oldRight-oldLeft) positionBars()
        }
        return container
    }
    private fun positionBars(){
        val primary=history.size==1
        val width=container.width.takeIf { it>0 } ?: resources.displayMetrics.widthPixels
        val safe=width-container.paddingLeft-container.paddingRight
        val spec=TabLayout(safe,resources.displayMetrics.density,resources.configuration.fontScale)
        val frame=dock.layoutParams as FrameLayout.LayoutParams
        // 保留组合透镜的透明扩张区，页签使用主线安全宽度与间距。
        val gap=insetBottom+spec.gap-dock.bleed
        if(frame.bottomMargin!=gap){frame.bottomMargin=gap;dock.layoutParams=frame}
        tabHeader.setPadding(spec.gutter,0,spec.gutter,0)
        val overlay=primary && glass && !spec.docked
        val viewport=scroll.layoutParams as FrameLayout.LayoutParams
        val top=if(primary)spec.header else 0
        val bottom=if(primary && !overlay)insetBottom+spec.clearance else 0
        if(viewport.topMargin!=top || viewport.bottomMargin!=bottom){
            viewport.topMargin=top;viewport.bottomMargin=bottom;scroll.layoutParams=viewport
        }
        val tail=dp(16)+when { overlay->spec.clearance+insetBottom; primary->0; else->insetBottom }
        stage.setPadding(spec.gutter,dp(if(primary)8 else 12),spec.gutter,tail)
    }
    private val offsets=IntArray(roots.size)
    private fun replaceScroller(keepContent:Boolean=false){
        // Detach the old scroller with its fling. Never reattach old rows on navigation.
        val old=scroll
        val slot=container.indexOfChild(old)
        val placement=old.layoutParams
        container.removeViewAt(slot)
        stopEntrance()
        if(keepContent){
            old.removeView(stage)
        }else{
            val previous=stage
            stage=column().apply {
                setPadding(previous.paddingLeft,previous.paddingTop,previous.paddingRight,previous.paddingBottom)
                isFocusableInTouchMode=true
                clipToPadding=false
                clipChildren=false
            }
            page=column()
        }
        scroll=StableScroll(this)
        scroll.addView(stage,FrameLayout.LayoutParams(-1,-2))
        container.addView(scroll,slot,placement)
    }
    fun tab(i:Int){
        if(i !in roots.indices)return
        if(history.size==1 && index==i){
            if(!coui){
                dock.select(i,true)
                if(scroll.position>0){replaceScroller(keepContent=true);scroll.restoreAtLayout(0)}
            }
            return
        }
        if(history.size==1)offsets[index]=position()
        val delta=i-index
        index=i;history=mutableListOf(roots[i].copy());move(offsets[i],delta)
    }
    fun go(name:String,title:String,arg:String=""){
        val root=roots.indexOfFirst{it.name==name}
        if(root>=0){tab(root);return}
        history.last().y=position();history.add(Screen(name,title,arg));move(0,1)
    }
    fun back(){
        if(couiHost?.showing==true){couiHost?.dismiss();return}
        if(paper.interceptBack())return
        when{
            history.size>1->{history.removeAt(history.lastIndex);move(history.last().y,-1)}
            index!=0->tab(0)
            else->finish()
        }
    }
    private fun move(y:Int,delta:Int){
        epoch++;modal?.dismiss();couiHost?.dismiss()
        deferredLogs=route=="logs" && ready && busy
        if(coui)render(false) else {
            replaceScroller()
            val direction=FlowMotion.sign(delta,container.layoutDirection==View.LAYOUT_DIRECTION_RTL)
            render(false,y,direction)
        }
        when(route){
            "apps","sleep","white"->if(ready)readBook()
            "logs"->if(ready && !busy)readLogs()
            "home","monitor"->poll()
            "quota","ai"->if(ready)queryGuestQuota()
        }
    }
    fun render(keep:Boolean=true,position:Int=0,direction:Int=0){
        if(isFinishing||isDestroyed)return
        refreshReadings=null
        couiHost?.let { it.render();return }
        val animate=direction!=0
        val y=if(keep)scroll.position else position
        val primary=history.size==1
        val dockWasVisible=dock.visibility==View.VISIBLE
        if(animate || !motion)stopEntrance()
        page.removeAllViews()
        tabHeader.removeAllViews()
        tabHeader.visibility=if(primary)View.VISIBLE else View.GONE
        if(stage.childCount>0 && stage.getChildAt(0)!==page)stage.removeViewAt(0)
        if(animate)stage.requestFocus()
        dock.visibility=if(primary)View.VISIBLE else View.GONE
        positionBars()
        if(!primary || !dockWasVisible)dock.settle(index) else dock.select(index,animate)
        heading(when(route){"cfg_freq"->frequencyTitle;"apps"->"应用策略";else->history.last().title},primary)
        if(page.parent==null)stage.addView(page,lp())
        if(route !in listOf("home","wallpaper","theme","about","support","features") && !ready)card{row(this,when{demo->"只读预览";connected->"模块已停用";else->"模块未连接"},if(demo)"示例数据，不写入设备" else currentError.take(72),if(!connected)"连接" else "",icon="info",action=if(!connected)({requestConnection()}) else null)}
        drawRoute()
        scroll.restoreAtLayout(y)
        if(animate && motion){
            page.translationX=level.entrance(primary,direction)*resources.displayMetrics.density
            page.alpha=FlowMotion.startAlpha(level,motion,true)
            page.animate().translationX(0f).alpha(1f).setDuration(level.bodyMs)
                .setInterpolator(android.view.animation.PathInterpolator(.22f,.08f,.19f,1f)).start()
        }
    }
    private fun heading(title:String,primary:Boolean){
        val bar=horizontal().apply{if(!primary)setPadding(0,dp(3),0,dp(12))}
        if(!primary)bar.addView(iconButton("back","返回"){back()},lp(dp(48),dp(48)))
        val t=label(title,if(primary)22f else 26f,ink,true)
        if(Build.VERSION.SDK_INT>=28)t.isAccessibilityHeading=true
        if(primary){
            t.setTypeface(android.graphics.Typeface.DEFAULT,android.graphics.Typeface.BOLD)
            t.maxLines=1;t.ellipsize=android.text.TextUtils.TruncateAt.END
        }else t.letterSpacing=-.02f
        bar.addView(t,lp(0,-2,1f))
        if(pagePaper!=null){
            t.background=round(alphaOf(bg,.88f),18)
            t.setPadding(dp(12),dp(5),dp(12),dp(6))
            (t.layoutParams as LinearLayout.LayoutParams).marginEnd=dp(5)
        }
        if(route=="home")bar.addView(iconButton("spark","AI 调节"){go("ai","AI 调节")},lp(dp(48),dp(48)))
        when(route){
            "apps","white"->bar.addView(iconButton("search","搜索应用"){searchBook()},lp(dp(48),dp(48)))
            "home","features","monitor","energy","logs","policy","readback","cfg_freq"->
                bar.addView(iconButton("refresh",if(demo)"刷新：确认连接本机模块" else "刷新"){refreshPage()},lp(dp(48),dp(48)))
        }
        if(primary)tabHeader.addView(bar,FrameLayout.LayoutParams(-1,-1))
        else stage.addView(bar,0,lp())
    }

    fun drawRoute(){
        when(route){
            "home"->drawHome()
            "features"->drawFeatures()
            "apps","sleep","white"->drawBook()
            "settings","access","theme","wallpaper","logs","about","manage","support"->drawSettings()
            "monitor","energy","readback"->drawMonitor()
            "ai","quota","fps"->drawStudio()
            else->if(route.startsWith("ai_"))drawStudio() else drawPolicy()
        }
    }
    private var deferredLogs=false
    var taskLabel: String? = null
        private set
    private fun showBusy(label:String?){
        taskLabel=label
        pending=label!=null
        val host=couiHost
        if(host!=null)host.refresh() else {
            busyView.text=label.orEmpty();busyView.visibility=if(label==null)View.GONE else View.VISIBLE
        }
        // A quick switch away and back can outlive the previous request. Don't reuse its result.
        if(!pending && deferredLogs){
            deferredLogs=false
            val requested=epoch
            main.post {
                if(!isFinishing && !isDestroyed && epoch==requested && route=="logs" && ready && !busy)readLogs()
            }
        }
    }
    fun fetch(label:String,work:()->String,done:(String)->Unit){
        if(pending||isFinishing||isDestroyed)return
        val e=epoch;showBusy(label)
        io.execute{
            val result=runCatching{work()}
            runOnUiThread{
                if(isDestroyed||isFinishing)return@runOnUiThread
                showBusy(null)
                if(e!=epoch){render();if(ready&&route in listOf("apps","sleep","white"))readBook();return@runOnUiThread}
                result.fold(onSuccess={out->runCatching{done(out)}.onFailure{toast(it.message?:"内容无法解析");render()}},onFailure={currentError=it.message?:"操作失败";toast(currentError);render()})
            }
        }
    }
    private fun callApi(path:String,words:List<String>):String{
        if(words.isEmpty()||words.size>350)error("指令无效")
        if(words[0] !in verbs) error("不支持的模块操作")
        if(words.any{it.length>4096||it.contains('\u0000')||it.contains('\n')||it.contains('\r')})error("参数无效")
        fun q(s:String)="'"+s.replace("'","'\\''")+"'"
        val r=RootShell.execSync("exec /system/bin/sh ${q(path)} "+words.joinToString(" "){q(it)},15000)
        if(!r.ok()) {
            val why = r.why().take(140)
            error(when {
                r.timeout -> "操作超时，结果未确认，请重新读取"
                words.first() in setOf(KinApi.CONTEXT, KinApi.PREPARE, KinApi.APPLY, "ai_mode", "ai_cap_apply", "ai_apply", "ai_app_apply") -> kinError(why)
                else -> why
            })
        }
        return r.out.orEmpty().trimEnd()
    }
    fun api(vararg words:String):String{
        if(!ready)error("仅在模块正常连接时可用")
        return callApi(link.apiPath?:error("未连接"),words.toList())
    }
    private fun connect(){
        if(pending)return
        showBusy("正在读取模块…");cores=emptyMap();historyHz.clear()
        if(demo){demo=false;status=emptyMap();conf=emptyMap();render()}
        io.execute{
            val r=runCatching{
                val target=ModuleBackend.connect()
                if(target.error!=null)error(target.error)
                val path=target.apiPath?:error("未找到可用模块，请先确认模块已安装并启用。管理器仅负责安装状态，控制请在本 App 完成。")
                val cfg=fields(callApi(path,listOf("conf_get")));val st=fields(callApi(path,listOf("status")))
                check(cfg["STRATEGY"] in listOf("cap","smart") && st["alive"] in listOf("0","1")){"模块响应不完整，请检查版本"}
                Triple(target,cfg,st)
            }
            runOnUiThread{
                if(isDestroyed||isFinishing)return@runOnUiThread
                showBusy(null);demo=false;appsState.loaded=false;installed=emptyList()
                appsState.entries=emptyList();appsState.whitelist=emptyList();appsState.installed=emptyList();logs="";undo=null
                r.fold(onSuccess={link=it.first;conf=it.second;status=it.third;connected=true;currentError="";prefs.edit().putBoolean("connect",true).apply()},onFailure={connected=false;link=ModuleBackend.Connection();conf=emptyMap();status=emptyMap();currentError=it.message?:"未连接"})
                if(ready && status.running() && (restrictedCpu || status.hasCompleteCoreSample()))recordCores(status)
                render()
                if(ready)when(route){
                    "apps","sleep","white"->readBook()
                    "home","monitor"->if(status.running() && !restrictedCpu && !status.hasCompleteCoreSample())poll()
                    "logs"->readLogs()
                    "ai","quota"->queryGuestQuota()
                }
            }
        }
    }
    fun requestConnection(){if(demo)ask("连接本机模块？","将申请 Root，读取已安装模块的状态与配置。不会启动或重启守护。","连接"){connect()} else connect()}
    fun refreshPage(){
        when(refreshAction(route,demo,ready,busy)){
            RefreshAction.WAIT -> Unit
            RefreshAction.CONFIRM -> requestConnection()
            RefreshAction.RETRY -> connect()
            RefreshAction.LOGS -> readLogs()
            RefreshAction.BOOK -> readBook()
            RefreshAction.RELOAD -> refreshConnected()
        }
    }
    private fun readCores(st:Fields):Fields = st.liveCores {
        runCatching{fields(api("cores"))}.getOrDefault(emptyMap())
    }

    private fun recordCores(cs:Fields){
        cores=cs
        val khz=cs.peakKHz()
        if(khz==0L){historyHz.clear();return}
        historyHz.addLast(khz / 1e6f)
        if(historyHz.size>40)historyHz.removeFirst()
    }
    /** A toolbar refresh is not a reconnect. Keep history, undo and app selections intact. */
    private fun refreshConnected(){
        val e=epoch
        val live=route=="home" || route=="monitor"
        showBusy("正在刷新…")
        io.execute{
            val result=runCatching{
                val cfg=fields(api("conf_get"))
                val st=fields(api("status"))
                check(cfg["STRATEGY"] in listOf("cap","smart") && st["alive"] in listOf("0","1")){"模块回读不完整"}
                Triple(cfg,st,if(live)readCores(st) else emptyMap())
            }
            main.post{
                if(isFinishing || isDestroyed)return@post
                showBusy(null)
                result.fold(onSuccess={(cfg,st,cs)->
                    if(conf!=cfg){undo=null;policyData.clearCategories();policyData.preset=null}
                    if(status["pid"]!=st["pid"] || !st.running())historyHz.clear()
                    conf=cfg;status=st;currentError=""
                    if(live || !st.running())recordCores(cs)
                },onFailure={
                    connected=false;conf=emptyMap();status=emptyMap();recordCores(emptyMap())
                    currentError="刷新失败，请重新连接";toast(currentError)
                })
                render()
                if(ready && e!=epoch && route in listOf("apps","white","sleep"))readBook()
            }
        }
    }
    fun poll(){
        if(!started||!ready||polling||pending||route !in listOf("home","monitor","readback","energy"))return
        polling=true;val e=epoch;val live=route in listOf("home","monitor")
        io.execute{
            val result=runCatching{
                val st=fields(api("status"));check(st["alive"] in listOf("0","1")){"未读到守护状态"}
                val cs=if(live) readCores(st) else emptyMap()
                st to cs
            }
            runOnUiThread{
                polling=false
                if(isDestroyed||isFinishing||!started||e!=epoch||pending)return@runOnUiThread
                result.fold(onSuccess={(st,cs)->
                    val old=status
                    val rows=readings
                    if(old["pid"]!=st["pid"])historyHz.clear()
                    status=st;currentError=""
                    if(live || !st.running())recordCores(cs)
                    val bind=refreshReadings
                    if (bind!=null && old["soc"]==st["soc"] && old["disabled"]==st["disabled"] &&
                        old.cpuMode()==st.cpuMode() && rows.sameShape(readings)) {
                        bind();dock.changed()
                    } else if(modal==null)render()
                },onFailure={currentError="读取失败，点击刷新重新连接";connected=false;status=emptyMap();conf=emptyMap();cores=emptyMap();historyHz.clear();render()})
            }
        }
    }
    fun save(values:Map<String,String>,after:(()->Unit)?=null){
        if(!ready||busy||values.isEmpty())return
        if(values.keys.any{it !in conf || !it.matches(Regex("[A-Z][A-Z0-9_]*"))}){toast("模块不支持该选项");return}
        mutate("保存设置","conf_set_many",*values.map{"${it.key}=${it.value}"}.toTypedArray(),after=after)
    }
    fun mutate(label:String,vararg words:String,after:(()->Unit)?=null){
        if(!ready||busy||words.isEmpty())return
        val e=epoch;val base=conf;showBusy("$label…")
        io.execute{
            val result=runCatching{
                val before=fields(api("status"));check(before["disabled"]=="0"){"模块已停用，请刷新"}
                val write=words[0];val changes=if(write=="conf_set_many")fields(words.drop(1).joinToString("\n")) else emptyMap()
                if (before.restrictedCpu() || restrictedCpu) {
                    check(write !in setOf("preset_apply","cat_set_many") && (write!="cat_set" || words.getOrNull(2)=="gpu")) { "控制能力已变化，请刷新" }
                    if (write=="conf_set_many" || write=="conf_import_many") {
                        check(before.cpuMode()==status.cpuMode() && words.drop(1).all {
                            val k=it.substringBefore('=');val v=it.substringAfter('=')
                            status.restrictedConfigAllowed(k,v) && before.restrictedConfigAllowed(k,v)
                        }) { "控制能力或频率域已变化，请刷新" }
                    }
                }
                if(changes.isNotEmpty()){
                    val current=fields(api("conf_sync"));check(current["STRATEGY"]==base["STRATEGY"]&&changes.keys.all{current[it]==base[it]}){"配置已变化，请刷新再试"}
                }
                val response=api(*words)
                val cfg=fields(api("conf_sync"));val st=fields(api("status"))
                check(cfg["STRATEGY"] in listOf("cap","smart")&&st["alive"] in listOf("0","1")){"回读不完整，操作结果未知"}
                check(changes.all{(k,v)->cfg[k]==v}){"设置读回不一致，请刷新核对"}
                Triple(cfg,st,response)
            }
            runOnUiThread{
                if(isDestroyed||isFinishing)return@runOnUiThread
                showBusy(null)
                result.fold(onSuccess={conf=it.first;status=it.second;currentError="";val keys=if(words[0]=="conf_set_many")words.drop(1).map{word->word.substringBefore('=')}.toMutableSet() else mutableSetOf()
                    if(restrictedCpu) keys.remove("FAS_OBSERVE")
                    else if(keys.any{k->k.startsWith("CPU_PCT_") || k=="GPU_PCT"}) keys.add("PERF_STRENGTH")
                    undo=if(keys.isNotEmpty() && keys.all{k->!base[k].isNullOrBlank() && !conf[k].isNullOrBlank()}) base.filterKeys{k->k in keys} to conf.filterKeys{k->k in keys} else null
                    if(e==epoch)after?.invoke();toast("$label · 已提交");render();if(ready&&route in listOf("apps","white","sleep"))readBook()},onFailure={currentError=it.message?:"写入未确认";toast(currentError);connect()})
            }
        }
    }
    fun loadApps(){
        if(!ready||busy)return
        var items=listOf<Pair<String,String>>()
        fetch("正在读取应用",{
            items=api("apps_list").lineSequence().map{it.trim()}.filter(::studioTarget).distinct().map{pkg->
                val label=runCatching{packageManager.getApplicationLabel(packageManager.getApplicationInfo(pkg,0)).toString()}.getOrDefault(pkg)
                pkg to label
            }.sortedBy{it.second.lowercase()}.toList();""
        }){appIcons.clear();installed=items;appsState.installed=items;if(items.isEmpty())toast("没有可选应用");render()}
    }
    val guestUsage=GuestUsage()
    val kinUsage=GuestUsage()
    fun guestTune(payload:JSONObject,done:(JSONObject)->Unit){
        if(busy || !ready || !started || isFinishing || isDestroyed)return
        val e=epoch;showBusy("正在请求调节建议")
        val op = if (payload.has("strategy")) GuestOp.KIN else GuestOp.TUNE
        val meter=if(op==GuestOp.KIN)kinUsage else guestUsage
        meter.consume()
        SocCloud.submit(this,op,payload.toString()) { result ->
            main.post{
                if(!isDestroyed&&!isFinishing){
                    showBusy(null)
                    updateUsage(result,null,meter)
                    if(e==epoch)runCatching{done(result)}.onFailure{toast("服务回包无法解析");render()} else render()
                }
            }
        }
    }
    fun sample(pkg:String,workload:Boolean):String {
        val dir=rootDir
        check(ready&&dir in ModuleBackend.moduleRoots && studioTarget(pkg)){"无效的采样目标"}
        check(packageManager.getApplicationInfo(pkg,0).enabled){"应用已停用"}
        val script=if(workload)"ai_workload" else "fps_probe"
        val file="$dir/scripts/$script.sh"
        val cmd=if(workload)"exec /system/bin/sh '$file' '$pkg'" else
            "[ -x '$dir/ktufps' ] || exit 78; /system/bin/sleep 5; pid=\$(/system/bin/pidof -s '$pkg') || exit 79; exec /system/bin/sh '$file' \"\$pid\""
        val result=RootShell.execSync("[ -f '$file' ] || exit 78; $cmd",22000)
        check(result.ok()){when(result.code){78->"当前模块不支持采样";79->"请切换到目标应用";else->"没有有效样本，请保持目标应用在前台"}}
        return result.out.orEmpty().trimEnd()
    }
    fun resetPreview(){
        if(busy)return
        epoch++;prefs.edit().putBoolean("connect",false).apply();link=ModuleBackend.Connection();connected=false;currentError=""
        installed=emptyList();appsState.loaded=false;appsState.entries=emptyList();appsState.installed=emptyList();appsState.whitelist=emptyList()
        logs="";undo=null;demoSample();tab(0);render(false)
    }
    val verbs=setOf("status","conf_get","conf_sync","conf_export","conf_import_many","conf_set_many","about","cores",
        "games_list","games_suggest","modes_list","cat_get","app_scene_set","apps_list","builtin_white","labels","modes_set","modes_del",
        "ds_get","ds_state","ds_set","ds_white_add","ds_white_del","ds_seed_builtin","fas_game","fas_games","cat_set","cat_set_many",
        "preset_get","preset_apply","ktune_info","log_export","logs","ovr_show","ovr_clear","reset_all","pause","resume","restart","safemode_off",
        "ai_context","ai_mode","ai_snapshot","ai_apply","ai_cap_apply","ai_app_apply",
        KinApi.CONTEXT,KinApi.PREPARE,KinApi.APPLY)
}
