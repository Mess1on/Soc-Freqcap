/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
const assert = require('node:assert/strict');
const path = require('node:path');
const {JSDOM, ResourceLoader, VirtualConsole} = require('jsdom');
const fs=require('node:fs');
const root = path.join(__dirname, '../webroot/index.html');
const q = n => ({day:new Date(Date.now()+8*3600000).toISOString().slice(0,10), limit:3, used:n, remaining:3-n});
const sent=[], commands=[], errors=[];
const pk='com.example.video', another='com.example.other', stamp='a'.repeat(64), protectedPkg='com.example.protected';
let conf = {STRATEGY:'smart', FSM_ALPHA:'0', FSM_LEARN_RATE:'100', FSM_TICK_S:'2', CPU_PCT_BIG:'68', CPU_PCT_LITTLE:'62', GPU_PCT:'55'};
Object.assign(conf,{FSM_LEARN:'1',FSM_BOUNDS:'1',FSM_BATTERY_BIAS:'0',FSM_LEARN_PROGRESS:'-1'});
let fault='', writes=0, measured=0, pendingCaps='0:0:0', fixedBig='68';
const vc=new VirtualConsole(); vc.on('jsdomError', e=>errors.push(e.message));
const wait=(ms=85)=>new Promise(r=>setTimeout(r,ms));
const respond=(w,id,data)=>setTimeout(()=>{if(w['__sfcb_'+id])w['__sfcb_'+id](JSON.stringify(data));},0);
let d;
function textBtn(root,title){const b=[...root.querySelectorAll('button')].find(x=>x.textContent.trim()===title);assert.ok(b,title);return b;}
// Tiles include explanatory text, so look up the visible title instead of whole tile text.
function tile(title){d.window.__sfTab('tune');const b=[...document().querySelectorAll('#funcGrid button')].find(x=>x.querySelector('b')?.textContent===title);assert.ok(b,title);b.click();}
function document(){return d.window.document;}
function body(){return document().getElementById('advBody').querySelector('.sf-ai-layout');}
function enterApp(pkg){
 d.window.__sfTab('apps');
 return wait().then(()=>{
  const row=[...document().querySelectorAll('#appList .approw')].find(x=>x.textContent.includes(pkg));
  assert.ok(row,pkg); row.click(); textBtn(document().getElementById('sfSheet'),'AI 调节此应用').click();
  return wait();
 });
}
function edit(area,text){area.value=text;area.dispatchEvent(new d.window.Event('input',{bubbles:true}));}
class Local extends ResourceLoader {
 fetch(u){const name=new URL(u).pathname.split('/').at(-1);const f=path.join(path.dirname(root),name);
  return fs.existsSync(f)&&fs.statSync(f).isFile()?Promise.resolve(fs.readFileSync(f)):null;}
}
async function reenter(){document().dispatchEvent(new d.window.Event('visibilitychange'));await wait(100);}
(async()=>{
 d=new JSDOM(fs.readFileSync(root,'utf8'),{url:'https://appassets.local/webroot/index.html?open=1',runScripts:'dangerously',resources:new Local(),pretendToBeVisual:true,virtualConsole:vc,beforeParse(w){
  w.scrollTo=()=>{};
  w.SOC_APP_NATIVE={moduleRoot:()=>'/data/adb/modules/soc_freqcap',isDemo:()=>false,
   apps:()=>pk+'\t示例视频\n'+another+'\t无关应用\n'+protectedPkg+'\t游戏',setStatus:()=>{},setDark:()=>{},setTab:()=>{},
   execAsync(cmd,id){
    const a=[...cmd.matchAll(/'([^']+)'/g)].map(m=>m[1]);
    const op=a[1];commands.push(a.slice(1));let stdout='',code=0;
    if(op==='status') stdout='ver=2.5 Beta9\nalive=1\nstate=run\n';
    if(op==='apps_list') stdout=[pk,another,protectedPkg].join('\n');
    if(op==='ai_mode') { if (fault==='inactive') {stdout='E/AI_INACTIVE';code=8;} else stdout=conf.STRATEGY+'\n'; }
    if(op==='conf_get'||op==='conf_sync')stdout=Object.entries(conf).map(([k,v])=>k+'='+v).join('\n');
    if(op==='ai_context') {
     stdout='context_version=2\nstrategy='+conf.STRATEGY+'\ndevice_model=PLK110\ndevice_soc=SM8850\nandroid_sdk=37\nram_mib=11142\n'+
      'cpu_0=6,384000,3628800,2208000,384000:2208000:3628800\ncpu_6=2,768000,4608000,1862400,768000:1862400:4608000\n'+
      'gpu_kind=kgsl\ngpu_tunable=1\ngpu_model=Adreno840v2\ngpu_max_mhz=1200\ngpu_cap_mhz=600\ngpu_opps_mhz=160:600:1200\nno_serial=private\n';
     if(conf.STRATEGY==='cap') stdout+='active_CPU_PCT_BIG='+fixedBig+'\nactive_CPU_PCT_LITTLE=62\nactive_GPU_PCT=55\n';
     if(conf.STRATEGY==='smart'&&!a[2])stdout+=`smart_tuning_protocol=2\nfsm_bounds=1\nfsm_learn=1\nsmart_token=${stamp}\nbattery_bias=${fault==='waiting'?1:conf.FSM_BATTERY_BIAS}\nlearn_progress=${conf.FSM_LEARN_PROGRESS}\nlearn_rate=${conf.FSM_LEARN_RATE}\nlearning_weight=250\n`;
     if(a[2]) stdout+='app_package='+a[2]+'\napp_category='+(a[2]===protectedPkg?'game':'video')+'\napp_mode=default\napp_caps='+pendingCaps+'\napp_state_token='+stamp+'\n';
    }
    if(op==='ai_snapshot')stdout='telemetry_version=1\ncpuLoadPct=36\ntemperatureC=39\npackageName=com.never.send\ngpuLoadPct=-1\nframeSubmitHz=60\n';
    if(op==='ai_apply'){
     assert.equal(conf.STRATEGY,'smart');assert.deepEqual(a.slice(2),[stamp,'FSM_BATTERY_BIAS=0:302','FSM_LEARN_PROGRESS=-1:200','FSM_LEARN_RATE=100:120']);
     writes++;Object.assign(conf,{FSM_BATTERY_BIAS:'302',FSM_LEARN_PROGRESS:'200',FSM_LEARN_RATE:'120'});stdout='OK 3';
    }
    if(op==='ai_cap_apply'){
     assert.equal(conf.STRATEGY,'cap');assert.deepEqual(a.slice(2),['CPU_PCT_BIG=68:65']);
     writes++;fixedBig='65';stdout='OK 1';
    }
    if(op==='ai_app_apply'){
     assert.equal(conf.STRATEGY,'cap');assert.deepEqual(a.slice(2),[pk,'cap',stamp,'62:0:50']);
     writes++;pendingCaps='62:0:50';stdout='OK '+pk+'='+pendingCaps;
    }
    respond(w,id,{code,stdout:stdout+'\n__SOCFREQ_RC__='+code,stderr:''});
   },
   cloudAsync(op,raw,id){
    const p=JSON.parse(raw);
    if(p.telemetry) assert.ok(!('frameSubmitHz' in p.telemetry),'legacy field must never be sent');
    if(op==='guestQuota') {assert.deepEqual(p,{});return respond(w,id,{ok:true,quota:q(0)});}
    assert.equal(op,'guestTune');assert.equal(typeof p.goal,'string');sent.push(p);
    assert.ok(!raw.includes('private')&&!raw.includes(another)&&!raw.includes('com.never.send')&&!raw.includes(stamp));
    const m=p.context.config.strategy;
    assert.equal(p.context.device.model,'PLK110');assert.equal(p.context.device.soc,'SM8850');
    assert.deepEqual(p.context.device.cpu.map(x=>x.maxKHz),[3628800,4608000]);assert.equal(p.context.device.gpu.maxMHz,1200);
    if(fault==='network')return respond(w,id,{ok:false,error:'NETWORK_ERROR'});
    if(fault==='budget')return respond(w,id,{ok:false,error:'AI_DAILY_BUDGET',quota:q(2)});
    if(fault==='limit')return respond(w,id,{ok:false,error:'QUOTA_EXHAUSTED',quota:q(3)});
    const out={scope:p.context.app?'app':'device',strategy:m,summary:'<img src=broken> 测试说明'};
    if(p.context.app){
     assert.equal(p.context.app.package,pk);assert.equal(p.context.app.category,'video');assert.equal(p.telemetry.appCpuPct,5.7);
     out.target=fault==='wrong-target'?another:pk;out.changes={APP_CPU_BIG_PCT:62,APP_GPU_PCT:50};
    }else if (m==='smart')out.changes=fault==='wrong-mode'?{CPU_PCT_BIG:42}:{FSM_BATTERY_BIAS:302,FSM_LEARN_PROGRESS:500,FSM_LEARN_RATE:120};
    else{assert.ok(!('current' in p.telemetry));out.changes=fault==='wrong-mode'?{FSM_ALPHA:90}:{CPU_PCT_BIG:65};}
    respond(w,id,{ok:true,recommendation:out,quota:q(1)});
   },
   // Extra legacy fields from a bridge must not reach the panel or the request.
   workloadAsync(pkg,id){measured++;assert.equal(pkg,pk);respond(w,id,fault==='wrong-focus'?{code:79,stdout:''}:
    {code:0,stdout:'sample_version=2\napp_package='+pk+'\ncpuLoadPct=52\nappCpuPct=5.7\ngpuLoadPct=33\ntemperatureC=38\nbatteryPct=72\n'});}
  };
 }});
 await new Promise(r=>d.window.addEventListener('load',r,{once:true}));await wait(140);
 d.window.__sfTab('me');await wait();const me=document().getElementById('sfAccount');
 assert.equal(me.querySelector('input'),null);assert.match(me.textContent,/今日剩余 3 \/ 3 次 · 免登录/);
 assert.doesNotMatch(me.textContent,/去登录|注册|密码/);
 tile('智能设置');await wait();assert.equal(body(),null,'AI is not embedded in smart settings');
 tile('智能监控');await wait();const monitor=document().getElementById('p-monitor');
 assert.match(monitor.textContent,/实时指标/);assert.equal(document().getElementById('sfFrameMount'),null);
 assert.doesNotMatch(monitor.textContent,/帧提交|帧采样|开始采样|eBPF|tracefs/);assert.equal(measured,0);
 tile('AI 调节');await wait();let panel=body();assert.match(panel.textContent,/智能模式/);
 const goal=panel.querySelector('#sfAiGoal');
 assert.deepEqual([...panel.querySelectorAll('h3')].map(n=>n.textContent).slice(0,2),['当前配置参数','预设推荐提示词']);
 assert.equal(panel.querySelector('select'),null);assert.ok(!panel.textContent.includes('调节范围'));
 assert.match(panel.querySelector('.sf-ai-values').textContent,/学习速度100/);
 assert.match(panel.querySelector('.sf-ai-values').textContent,/学习进度自动（当前 250/);
 fault='waiting';textBtn(panel,'刷新').click();await wait();assert.equal(textBtn(panel,'AI 调节').disabled,true);
 fault='';textBtn(panel,'刷新').click();await wait();
 textBtn(panel,'少量').click();textBtn(panel,'仅预览问答').click();
 assert.match(panel.querySelector('.sf-preview').textContent,/自动 → 200/);assert.equal(writes,0);assert.equal(sent.length,0);
 textBtn(panel,'关闭建议').click();
 assert.equal(sent.length,0);textBtn(panel,'省电优先').click();const smartPreset=goal.value;
 assert.match(smartPreset,/轻载/);
 for(const preset of d.window.SocAiPrompts.builtins) {
   const P=d.window.SocAiPrompts;
   for(const goal of [P.text(preset,'smart'),P.text(preset,'cap'),P.text(preset,'cap',true)]) assert.ok(P.inspect(goal)?.valid);
   assert.notEqual(P.text(preset,'cap'),P.text(preset,'cap',true));
 }
 edit(goal,'日常阅读优先降温');textBtn(panel,'保存为预设').click();panel.querySelector('#sfAiPresetName').value='我的阅读方案';
 textBtn(panel,'保存预设').click();assert.equal(sent.length,0);
 const store=d.window.localStorage.getItem('sf_ai_prompt_presets_v1');
 assert.deepEqual(JSON.parse(store),[{name:'我的阅读方案',goal:'日常阅读优先降温'}]);
 edit(goal,'只填入不发送');textBtn(panel,'我的阅读方案').click();assert.equal(goal.value,'日常阅读优先降温');
 textBtn(panel,'编辑预设').click();panel.querySelector('#sfAiPresetName').value='低温阅读';textBtn(panel,'保存预设').click();
 assert.deepEqual(JSON.parse(d.window.localStorage.getItem('sf_ai_prompt_presets_v1')),[{name:'低温阅读',goal:'日常阅读优先降温'}]);
 textBtn(panel,'删除自定义预设').click();assert.deepEqual(JSON.parse(d.window.localStorage.getItem('sf_ai_prompt_presets_v1')),[]);
 edit(goal,'温'.repeat(161));assert.equal(textBtn(panel,'AI 调节').disabled,true);
 edit(goal,'😀'.repeat(121));assert.equal(textBtn(panel,'AI 调节').disabled,true);assert.equal(sent.length,0);
 edit(goal,'主要刷视频，希望降温。');fault='network';textBtn(panel,'AI 调节').click();await wait();assert.equal(sent.length,1);
 assert.equal(sent[0].goal,'主要刷视频，希望降温。');assert.equal(sent[0].context.app,undefined);assert.equal(goal.disabled,true);
 fault='';textBtn(panel,'重试同一请求').click();await wait();assert.deepEqual(sent[0],sent[1]);
 assert.deepEqual(sent[0].telemetry.current,{FSM_BATTERY_BIAS:0,FSM_LEARN_PROGRESS:-1,FSM_LEARN_RATE:100});
 assert.match(panel.querySelector('.sf-preview').textContent,/自动 → 500/);
 textBtn(panel,'结合 AI 建议').click();assert.match(panel.querySelector('.sf-preview').textContent,/自动 → 200/);
 assert.equal(writes,0);assert.equal(panel.querySelector('.sf-preview img'),null);textBtn(panel,'确认应用').click();await wait();assert.equal(writes,1);
 assert.match(panel.querySelector('.sf-ai-values').textContent,/省电倾向偏移302/);
 fault='wrong-mode';textBtn(panel,'AI 调节').click();await wait();assert.match(panel.textContent,/不符/);
 fault='inactive';await reenter();assert.match(panel.querySelector('.sf-ai-mode').textContent,/未确认/);
 assert.equal(textBtn(panel,'AI 调节').disabled,true);
 fault='';conf.STRATEGY='cap';await reenter();assert.match(panel.querySelector('.sf-ai-mode').textContent,/限频模式/);
 assert.doesNotMatch(panel.textContent,/去登录|请先.*登录/);assert.equal(textBtn(panel,'AI 调节').disabled,false);
 textBtn(panel,'省电优先').click();assert.notEqual(goal.value,smartPreset);assert.match(goal.value,/频点/);
 assert.match(panel.querySelector('.sf-ai-values').textContent,/大核上限68%/);
 fault='wrong-mode';textBtn(panel,'AI 调节').click();await wait();assert.equal(writes,1);assert.match(panel.textContent,/不符/);
 fault='';textBtn(panel,'AI 调节').click();await wait();textBtn(panel,'确认应用').click();await wait();assert.equal(writes,2);
 assert.match(panel.querySelector('.sf-ai-values').textContent,/大核上限65%/);
 await enterApp(protectedPkg);panel=body();
 assert.equal(textBtn(panel,'AI 调节').disabled,true);assert.equal(measured,0);assert.match(panel.textContent,/不会覆盖/);
 await enterApp(pk);panel=body();fault='wrong-focus';const before=sent.length;
 assert.match(goal.value,/这个应用/);assert.doesNotMatch(goal.value,/省电倾向/);
 textBtn(panel,'AI 调节').click();await wait();assert.equal(measured,1);assert.equal(sent.length,before);
 assert.match(panel.textContent,/未确认目标保持在前台/);
 fault='wrong-target';textBtn(panel,'AI 调节').click();await wait();assert.equal(writes,2);assert.match(panel.textContent,/不符/);
 fault='';textBtn(panel,'AI 调节').click();await wait();assert.match(panel.textContent,/示例视频（com.example.video）/);
 assert.deepEqual(sent.at(-1).telemetry,{cpuLoadPct:52,appCpuPct:5.7,gpuLoadPct:33,temperatureC:38,batteryPct:72});
 assert.match(panel.textContent,/目标主进程占整机 CPU 5\.7%/);assert.doesNotMatch(panel.textContent,/帧提交/);
 assert.equal(sent.at(-1).preference,'battery');
 assert.match(sent.at(-1).goal,/这个应用/);
 textBtn(panel,'确认应用').click();await wait();assert.equal(writes,3);assert.match(panel.textContent,/限频模式.*前台/);
 fault='budget';textBtn(panel,'AI 调节').click();await wait();assert.match(panel.textContent,/100 万 Token/);
 fault='limit';textBtn(panel,'AI 调节').click();await wait();assert.match(panel.textContent,/今天已用完 3 次/);
 assert.equal(textBtn(panel,'AI 调节').disabled,true);
 d.window.__sfTab('me');await wait();assert.equal(me.querySelector('form'),null);
 assert.equal(writes,3);
 assert.deepEqual(errors,[]);console.log('PASS: config first; no scope select; editable preset/save/rename/delete; stable goal on retry; app workload without legacy telemetry; routing and quota');
})().catch(e=>{console.error(e);process.exitCode=1;}).finally(()=>{if(d)d.window.close();});
