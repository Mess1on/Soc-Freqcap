package com.mess1on.socfreqcap

import org.junit.Assert.*
import org.junit.Test
import kotlin.math.*

class GlassDockTest {
    @Test fun styleChoiceIsStableAndSeparatesThemes(){
        for(night in listOf(false,true))for(color in 0..2)for(glass in listOf(false,true)){
            val l=StyleSpec.load("liquid",night,color,glass,false);val c=StyleSpec.load("coui",night,color,glass,false)
            assertEquals("liquid",l.key);assertEquals("coui",c.key);assertTrue(l.refraction==glass);assertFalse(c.refraction)
            assertNotEquals(l.bg,c.bg);assertNotEquals(l.tint,c.tint);assertTrue(c.navGap==0);assertTrue(l.navGap>0)
        }
        assertEquals("liquid",StyleSpec.load(null,false,0,true,false).key)
    }
    @Test fun liquidSurfaceSeparatesFromPageWithOrWithoutRefraction(){
        for (night in listOf(false,true)) for (ram in listOf(false,true)) for (enabled in listOf(false,true)) {
            val spec=StyleSpec.load("liquid",night,0,enabled,ram)
            assertEquals(255,spec.bg ushr 24);assertEquals(255,spec.card ushr 24)
            for (shift in listOf(0,8,16)){
                val surface=spec.card ushr shift and 255
                val backdrop=spec.bg ushr shift and 255
                assertTrue(surface-backdrop>=6)
            }
            assertTrue(spec.edgeLight ushr 24 in 32..96)
            assertTrue(spec.edgeShade ushr 24 in 32..96)
            assertEquals(enabled&&!ram,spec.refraction)
        }
    }
    @Test fun couiSurfaceDoesNotInheritLiquidTints(){
        val day=StyleSpec.load("coui",false,0,true,false)
        val dark=StyleSpec.load("coui",true,0,true,false)
        assertEquals(0xfff0f1f2.toInt(),day.bg);assertEquals(0xffffffff.toInt(),day.card)
        assertEquals(0xff000000.toInt(),dark.bg);assertEquals(0xff1a1a1a.toInt(),dark.card)
    }
    @Test fun pressedRowIsAnIndependentBackdrop(){
        assertEquals(1f,DockGeometry.tabScale(0f),0f)
        assertEquals(1.2f,DockGeometry.tabScale(1f),0f)
        assertEquals(1.1f,DockGeometry.tabScale(.5f),.001f)
        assertTrue(DockGeometry.panelScale(331.2f,1f)<DockGeometry.tabScale(1f))
    }
    @Test fun directDragUsesDeltaAndIndependentStretch(){
        assertEquals(1.5f,DockGeometry.drag(1f,40f,80f,4),0f)
        assertEquals(.5f,DockGeometry.drag(1f,40f,-80f,4),0f)
        assertEquals(3f,DockGeometry.drag(2f,300f,80f,4),0f)
        val m=LiquidMotion(dock=true);m.down();m.dragTo(.6f,2f)
        assertEquals(.6f,m.position,0f);m.advance(.095f)
        assertTrue(m.light>0 && m.velocity>0 && m.amount>0)
        m.dragTo(.4f,-2f);assertEquals(.4f,m.position,0f);assertTrue(m.velocity>0)
        m.up();m.aim(1f/3);m.advance(.035f);assertTrue(m.position>1f/3)
        repeat(180){m.advance(1f/90)};assertFalse(m.moving);assertEquals(1f/3,m.position,0f)
        assertEquals(0f,m.velocity,0f);assertEquals(0f,m.light,0f)
    }
    @Test fun fourSlotsMatchReference() {
        val w=DockGeometry.width(360f)
        assertEquals(331.2f,w,.001f)
        assertEquals(423.2f,DockGeometry.width(700f),.001f)
        assertEquals(64f,DockGeometry.height(1f),0f)
        assertEquals(80.8f,(w-2*DockGeometry.EDGE)/4f,.001f)
        val pill=DockGeometry.HEIGHT-2*DockGeometry.EDGE
        assertEquals(56f,pill,0f)
        assertEquals(78f,pill*(1+DockGeometry.ZOOM),.001f)
        assertEquals(347.2f,w*DockGeometry.panelScale(w,1f),.001f)
    }
    @Test fun touchKeepsIndependentSpringAxes(){
        assertEquals(0f,BubbleMotion.response(0),0f)
        assertTrue(BubbleMotion.response(120)>.86f)
        assertTrue(BubbleMotion.response(245,.6f,250f)>1f)
        assertEquals(1f,BubbleMotion.response(750,.7f,250f),.001f)
        assertEquals(0f,BubbleMotion.tabTravel(Float.NaN),0f)
        for(v in listOf(-1f,-.2f,0f,.2f,1f)){
            assertTrue(BubbleMotion.stretchX(v) in .83f..1.25f)
            assertTrue(BubbleMotion.stretchY(v) in .80f..1.20f)
        }
    }
    @Test fun offsetsAreBoundedAndReturnHome(){
        for(w in listOf(200f,280f,320f,360f,432f,640f,1000f)){
            val body=DockGeometry.width(w)
            assertTrue(body<=w && body<=423.201f && (body-8f)/4>=48f)
            assertEquals(0f,DockGeometry.shift(0f,w),0f)
            assertEquals(1f,DockGeometry.panelScale(w,0f),0f)
            for(delta in 1..1100 step 9){
                val v=DockGeometry.shift(delta.toFloat(),w)
                assertTrue(v in 0f..4f)
                assertEquals(-v,DockGeometry.shift(-delta.toFloat(),w),.0001f)
            }
        }
        assertEquals(84f,DockGeometry.height(3f),0f)
    }
    @Test fun settlesWithoutChasingTouch(){
        val c=floatArrayOf(75f,145f,215f,285f)
        val b=DockBlend(4);b.track(dockPosition(210f,c));assertEquals(210f,b.center(c),.001f)
        b.begin(3,true);var last=210f
        for(n in 0..100){b.frame(DockGeometry.glide(n/100f));assertTrue(b.center(c)>=last-.001f);last=b.center(c)}
        assertEquals(285f,last,.001f)
        assertEquals(0f,DockGeometry.glide(-1f),0f);assertEquals(1f,DockGeometry.glide(1f),.001f)
    }
    @Test fun continuousPositionKeepsVelocityOnReversal(){
        val m=LiquidMotion();m.down();m.aim(.9f);m.advance(.055f)
        val before=m.position;assertTrue(before in .3f.. .65f)
        m.aim(.1f);assertEquals(before,m.position,0f)
        m.advance(.004f);assertTrue(m.position>before)
        m.advance(.20f);assertTrue(m.position<.15f);assertTrue(m.velocity<0f)
        m.advance(.8f);assertEquals(.1f,m.position,.001f)
    }
    @Test fun releaseKeepsLensUntilCloseToTarget(){
        val m=LiquidMotion();m.down();m.advance(.32f);m.aim(1f);m.offset(4f);m.up()
        m.advance(.13f);assertTrue(m.position<.975f);assertTrue(m.amount>.99f)
        assertTrue(m.shift in .1f..2f)
        m.advance(.14f);assertTrue(m.amount<.4f);assertTrue(m.xScale>m.amount)
        repeat(100){m.advance(.016f)}
        assertFalse(m.moving);assertEquals(0f,m.shift,0f);assertEquals(1f,m.position,0f)
    }
    @Test fun tensionAndCompressionAreNotClampedAway(){
        val m=LiquidMotion();m.down();m.advance(.24f)
        assertTrue(m.xScale>1.08f && m.yScale>1f && m.xScale>m.yScale)
        m.advance(.6f);m.up();m.advance(.26f)
        assertTrue(m.xScale<-.06f && m.yScale<0f)
        m.down();m.advance(.12f);assertTrue(m.xScale>.5f)
    }
    @Test fun animationDoesNotDependOnRefreshRate(){
        for(hz in listOf(30,60,90,120,144)){
            val m=LiquidMotion();m.down();m.aim(1f)
            repeat(hz/6){m.advance(1f/hz)}
            assertEquals(BubbleMotion.response(167),m.position,.003f)
            assertEquals(BubbleMotion.response(167,.6f,250f),m.xScale,.004f)
            assertTrue(m.velocity>0f)
        }
    }
    @Test fun shortTapsCancelledDragAndIdle(){
        val m=LiquidMotion();m.down();m.up();m.advance(.075f);assertTrue(m.amount>.6f)
        m.down();m.aim(2f);m.advance(.03f);m.up(true);m.aim(-1f)
        m.advance(.2f);assertTrue(m.amount<.03f)
        m.advance(1.2f);assertFalse(m.moving);assertEquals(0f,m.position,0f)
        m.down();m.advance(2f);assertFalse(m.moving);assertEquals(1f,m.amount,0f)
        m.up();m.advance(2f);assertFalse(m.moving)
    }
    @Test fun sliderStillHasItsOriginalTravel(){
        assertEquals(-90f,BubbleMotion.knobX(0f,200f),.001f)
        assertEquals(0f,BubbleMotion.knobX(.5f,200f),.001f)
        assertEquals(90f,BubbleMotion.knobX(1f,200f),.001f)
    }
}
