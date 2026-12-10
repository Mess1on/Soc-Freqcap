/* SPDX-License-Identifier: GPL-3.0-only */
(function (global) {
  'use strict';
  const key = 'sf_ai_prompt_presets_v1';
  const limit = 8;
  const maxChars = 160;
  const maxBytes = 480;
  const forbidden = /[\p{Cc}\p{Cf}\p{Cs}]/u;
  const builtins = [
    {id:'balance', name:'日常均衡', preference:'balanced',
     smart:'日常刷视频、聊天时希望滑动顺畅，轻载后及时回到省电档。请结合当前负载小幅调整。',
     cap:'日常刷视频、聊天时兼顾续航和滑动流畅。请按实测频点保留合理余量，小幅调整 CPU 与 GPU 上限。'},
    {id:'battery', name:'省电优先', preference:'battery',
     smart:'主要用于阅读、聊天，优先延长续航。轻载时更偏省电，同时保留基本交互响应。',
     cap:'主要用于阅读、聊天，优先延长续航。按真实频点适度收紧其余 CPU 簇和空闲 GPU 的上限，保留基本交互。'},
    {id:'smooth', name:'流畅优先', preference:'smooth',
     smart:'频繁切换应用和滑动列表，优先减少卡顿与档位抖动。请结合负载变化改善响应，不盲目追求高频。',
     cap:'频繁切换应用和滑动列表，优先减少卡顿。根据当前瓶颈和温度为相关 CPU 簇或 GPU 留出余量。'},
    {id:'cool', name:'降温优先', preference:'battery',
     smart:'连续使用时机身容易发热。优先降低持续发热并保持可用响应，不改系统温控。',
     cap:'连续使用时机身容易发热。结合温度与负载适当收紧持续高频，不改系统温控。'}
  ];
  function inspect(raw) {
    if (typeof raw !== 'string' || raw.length>4096) return null;
    const normalized = raw.replace(/\r\n?/g, '\n');
    if (forbidden.test(normalized.replace(/\n/g,''))) return null;
    const text = normalized.trim();
    const length = Array.from(text).length;
    // TextEncoder is not required by older Android WebViews.
    const bytes = Array.from(text).reduce((n,ch)=>{
      const cp=ch.codePointAt(0); return n+(cp<=0x7f?1:cp<=0x7ff?2:cp<=0xffff?3:4);
    },0);
    return {text,length,valid:length<=maxChars && bytes<=maxBytes};
  }
  function title(raw) {
    if (typeof raw!=='string' || forbidden.test(raw)) return '';
    const value=raw.trim();
    return Array.from(value).length<=18?value:'';
  }
  function list() {
    try {
      const raw=global.localStorage.getItem(key);
      if (!raw || raw.length>15000) return [];
      const parsed=JSON.parse(raw);
      if (!Array.isArray(parsed)) return [];
      const seen=new Set();
      return parsed.slice(0,limit).flatMap(row=>{
        const name=row&&title(row.name), goal=row&&inspect(row.goal);
        if (!name || seen.has(name) || !goal?.valid || !goal.text || builtins.some(p=>p.name===name)) return [];
        seen.add(name); return [{name,goal:goal.text}];
      });
    } catch (_) { return []; }
  }
  function write(rows) {
    try { global.localStorage.setItem(key,JSON.stringify(rows)); return true; }
    catch (_) { return false; }
  }
  function save(rawName, rawGoal, existingName) {
    const name=title(rawName), goal=inspect(rawGoal);
    if (!name) return {error:'预设名称需为 1–18 个字。'};
    if (!goal?.valid || !goal.text) return {error:'请先填写有效的提示词。'};
    const rows=list();
    const at=rows.findIndex(p=>p.name===existingName);
    if (builtins.some(p=>p.name===name) || rows.some((p,i)=>p.name===name && i!==at)) return {error:'已有同名预设。'};
    if (at<0 && rows.length>=limit) return {error:'最多保存 8 条自定义预设，请先删除一条。'};
    const item={name,goal:goal.text};
    if (at<0) rows.push(item); else rows[at]=item;
    return write(rows)?{item}:{error:'未能写入本机预设。'};
  }
  function remove(name) {
    const rows=list();
    return write(rows.filter(p=>p.name!==name));
  }
  function text(preset, mode) { return preset[mode==='cap'?'cap':'smart']; }
  global.SocAiPrompts={builtins,defaultPreset:builtins[0],list,save,remove,text,inspect,maxChars};
})(window);
