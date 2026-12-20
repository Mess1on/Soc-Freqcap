// SPDX-License-Identifier: Apache-2.0
package com.mess1on.socfreqcap

/** COUI / 液态玻璃只由本地偏好派生，不读模块状态。 */
internal data class StyleSpec(val coui:Boolean,val dark:Boolean,val color:Int,val refraction:Boolean){
    val key get()=if(coui)"coui" else "liquid"
    val title get()=if(coui)"COUI 风格" else "液态玻璃"
    val barDp get()=if(coui)56 else 64
    val outerDp=16
    val navGap get()=if(coui)0 else 12
    // 页面和分组不能使用同一种底色；不依赖投影也能分清边界。
    val bg get()=if(coui)tone(0xfff0f1f2,0xff000000) else tone(0xfff2f5f9,0xff101216)
    val bar get()=tone(0xfffafafa,if(coui)0xff1e1e1e else 0xff121212)
    val card get()=if(coui)tone(0xffffffff,0xff1a1a1a) else tone(0xffffffff,0xff1d2026)
    val edgeLight get()=tone(0x28446282,0x54ffffff)
    val edgeShade get()=tone(0x40364f72,0x2effffff)
    val innerGlow get()=tone(0xfaffffff,0x17ffffff)
    val shadowTint get()=tone(0xff405677,0xff000000)
    val text get()=tone(0xff191919,0xffe8e8e8)
    val secondary get()=tone(0xff686868,0xffababab)
    val error get()=if(coui)tone(0xffd43225,0xffff6c61) else tone(0xffac273d,0xffffa69b)
    val switchOn get()=if(coui)tint else tone(0xff34c759,0xff30d158)
    val switchWidth get()=if(coui)44 else 64
    val switchHeight get()=if(coui)24 else 28
    val sliderStroke get()=if(coui)20 else 6
    val tabInset get()=if(coui)0 else 4
    val divider get()=if(coui)tone(0x1f000000,0x33ffffff) else tone(0x2003255f,0x2dffffff)
    val tint get()=when(color){1->if(coui)tone(0xff00855c,0xff31d298) else tone(0xff006557,0xff79f5cf);2->if(coui)tone(0xff7855e5,0xffb69aff) else tone(0xff5636b9,0xffd4bdff);else->if(coui)tone(0xff0080ff,0xff1a8cff) else tone(0xff0088ff,0xff0091ff)}
    private fun tone(day:Long,night:Long)=(if(dark)night else day).toInt()
    companion object{fun load(key:String?,dark:Boolean,color:Int,glass:Boolean,lowRam:Boolean)=StyleSpec(key=="coui",dark,color.coerceIn(0,2),key!="coui"&&glass&&!lowRam)}
}
