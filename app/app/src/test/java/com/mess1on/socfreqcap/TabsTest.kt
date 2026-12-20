// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

import org.junit.Assert.*
import org.junit.Test
import kotlin.math.roundToInt

class TabsTest {
    @Test fun routesLabelsAndIconsShareOneOrder(){
        assertEquals(listOf("home","features","apps","about"), mainTabs.map { it.route })
        assertEquals(listOf("首页","功能","应用","关于"), mainTabs.map { it.title })
        assertEquals(listOf("gauge","app","app","info"), mainTabs.map { it.icon })
        assertEquals(mainTabs.map { it.title },roots.map { it.title })
        assertEquals(mainTabs.map { it.route },roots.map { it.name })
    }
    @Test fun wallpaperPickerRebuildsTheActualParents(){
        fun path(settings:Boolean,theme:Boolean)=wallpaperStack(settings,theme).map { it.name }
        assertEquals(listOf("about","theme","wallpaper"),path(false,true))
        assertEquals(listOf("about","settings","wallpaper"),path(true,false))
        assertEquals(listOf("about","settings","theme","wallpaper"),path(true,true))
        assertEquals(path(false,true),path(false,false))
        assertNotSame(roots.last(),wallpaperStack(true,true).first())
    }
    @Test fun actionsStayScopedToTheirPages(){
        assertEquals(RefreshAction.BOOK,refreshAction(mainTabs[2].route,false,true,false))
        assertEquals(RefreshAction.RELOAD,refreshAction(mainTabs[1].route,false,true,false))
        for(tab in mainTabs){
            assertEquals(RefreshAction.CONFIRM,refreshAction(tab.route,true,false,false))
            assertEquals(RefreshAction.WAIT,refreshAction(tab.route,false,true,true))
        }
        assertEquals(RefreshAction.BOOK,refreshAction("apps",false,true,false))
    }
    @Test fun fullAndLimitedFeaturesStayReachableWithoutNewRootTabs(){
        val core=setOf("policy","apps","smart","cfg_freq","monitor","energy","readback",
            "cap","ai_profiles","categories","global","fas","sleep")
        for(mode in listOf(null,"smart","cap")) for(cap in listOf(true,false)) for(restricted in listOf(true,false)){
            val groups=featureGroups(mode,cap,restricted,false,"CPU / GPU 上限","")
            assertEquals(listOf("智能调度","设备监测","设备调优"),groups.map{it.name})
            assertEquals(listOf("policy","apps"),groups.first().items.take(2).map{it.route})
            val links=groups.flatMap{it.items}.map{it.route}
            assertEquals(if(cap || restricted)core else core+setOf("threads","tuning"),links.toSet())
            assertFalse("fps" in links)
            assertTrue("fas" in links)
            assertEquals(links.size,links.distinct().size)
            assertTrue(links.filter { it!="apps" }.none { route->mainTabs.any{it.route==route} })
        }
    }
    @Test fun preserveR2R3AndDraftHints(){
        val system=featureGroups("smart",true,true,true,"GPU 上限","待保存").flatMap{it.items}.associateBy{it.route}
        assertEquals("gpu",system.getValue("cfg_freq").icon)
        assertEquals("GPU 上限",system.getValue("cfg_freq").title)
        assertEquals("待保存",system.getValue("cfg_freq").detail)
        assertEquals("FAS 帧率观察",system.getValue("fas").title)
        val down=featureGroups("cap",true,true,false,"CPU / GPU 上限","").flatMap{it.items}.associateBy{it.route}
        assertEquals("cpu",down.getValue("cfg_freq").icon)
        assertTrue(down.getValue("smart").detail.contains("只读"))
        assertEquals("应用策略",down.getValue("apps").title)
    }
    @Test fun plk110AndTabletKeepKinGlassDimensions(){
        val phone=TabLayout(1272,3.5f,1f)
        assertEquals(1176,phone.width);assertEquals(224,phone.height)
        assertEquals(42,phone.gap);assertEquals(266,phone.clearance)
        assertEquals(224,phone.header);assertEquals(56,phone.gutter)
        assertEquals(336,TabLayout(1024,1f,1f).width)
        assertEquals(212,TabLayout(1024,1f,1f).gutter)
    }
    @Test fun measuredSafeWidthUsesRealPixelsAndProtectsTapTargets(){
        for(d in listOf(1f,1.5f,2f,2.625f,3.5f,4f)) for(dp in 192..760){
            val safe=(dp*d).roundToInt();val spec=TabLayout(safe,d,1f)
            assertEquals(dp<220,spec.docked)
            assertTrue(spec.width in 1..safe)
            val occupied=if(spec.docked)0 else 2*(4*d).roundToInt()
            assertTrue((spec.width-occupied)/4f>=48*d-1)
            if(spec.docked){assertEquals(0,spec.gap);assertEquals(safe,spec.width)}
            else assertTrue(spec.width<=safe-(20*d).roundToInt())
        }
    }
    @Test fun largeTextAndNarrowWindowsDoNotSqueezeTheGrid(){
        assertEquals(2,TabLayout.columns(363,1f));assertEquals(1,TabLayout.columns(290,1f))
        assertEquals(1,TabLayout.columns(320,1.2f));assertEquals(1,TabLayout.columns(363,1.5f))
        assertEquals(64,TabLayout(360,1f,1.3f).height);assertEquals(76,TabLayout(360,1f,1.31f).height)
        assertEquals(24,TabLayout.iconDp(1.5f));assertEquals(20,TabLayout.iconDp(2f))
    }
}
