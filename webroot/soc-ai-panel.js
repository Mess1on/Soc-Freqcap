/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
(function (global) {
  'use strict';
  const C = global.SocContext;
  const P = global.SocAiPrompts;
  const smart = {
    FSM_BATTERY_BIAS: [0,1000,'省电倾向偏移',''],
    FSM_LEARN_PROGRESS: [-1,1000,'学习进度',' / 1000'],
    FSM_LEARN_RATE: [0,1000,'学习速度',' / 1000']
  };
  const modes = {smart:'智能模式',cap:'限频模式'};
  const own = (o,k) => Object.prototype.hasOwnProperty.call(o,k);
  function formatted(key,value,meta) {
    if (key==='FSM_LEARN_PROGRESS' && String(value)==='-1') return '自动';
    if (key==='FSM_LEARN_RATE' && String(value)==='0') return '暂停学习';
    return String(value)+meta[3];
  }
  // 问答只在本机计算。明确选择优先于云端，未回答的项目不写默认值。
  const questions=[
    ['日常使用偏好',[['保持现状',null],['更省电',100],['更流畅',-100]]],
    ['滑动和切换应用',[['保持现状',null],['偶尔卡顿',-50],['经常卡顿',-100],['顺畅，想更省电',50]]],
    ['持续使用时发热',[['保持现状',null],['有些热',50],['明显发热',100]]],
    ['历史经验占比',[['保持现状',null],['自动',-1],['不采用',0],['少量',200],['一半',500],['全部',1000]]],
    ['学习速度',[['保持现状',null],['暂停学习',0],['稳健',80],['适中',100],['快速',200]]]
  ];
  function surveyPatch(base,answers) {
    const patch={};
    const shifts=answers.slice(0,3).filter(n=>n!==null);
    if (shifts.length) patch.FSM_BATTERY_BIAS=Math.min(1000,Math.max(0,Number(base.FSM_BATTERY_BIAS)+shifts.reduce((a,b)=>a+b,0)));
    if (answers[3]!==null) patch.FSM_LEARN_PROGRESS=answers[3];
    if (answers[4]!==null) patch.FSM_LEARN_RATE=answers[4];
    return patch;
  }
  function el(tag, cls, text) {
    const n=document.createElement(tag); if (cls) n.className=cls; if (text) n.textContent=text; return n;
  }
  function button(text,primary) { const n=el('button',primary?'btn primary':'btn',text); n.type='button'; return n; }
  function field(text,control) { const n=el('label','sf-field'); n.append(el('span',null,text),control); return n; }
  function live() {
    const n=el('p','sf-note'); n.setAttribute('role','status'); n.setAttribute('aria-live','polite'); return n;
  }
  function validChanges(value, allowed) {
    if (!value || typeof value!=='object' || Array.isArray(value)) throw new Error('schema');
    const keys=Object.keys(value);
    if (!keys.length || keys.length>3 || keys.some(k=>!own(allowed,k) || !Number.isInteger(value[k]) || value[k]<allowed[k][0] || value[k]>allowed[k][1])) throw new Error('schema');
    return Object.fromEntries(keys.map(k=>[k,value[k]]));
  }
  function readSnapshot(raw) {
    const f=Object.fromEntries(raw.split('\n').map(l=>l.trim().split('=',2)));
    if (f.telemetry_version!=='1') throw new Error('MODULE');
    const t={};
    for (const [k,min,max] of [['cpuLoadPct',0,100],['gpuLoadPct',0,100],['temperatureC',-10,125],['batteryPct',0,100]]) {
      const n=C.reading(f[k],min,max); if (n!==null) t[k]=n;
    }
    if (!('cpuLoadPct' in t) && !('gpuLoadPct' in t) && !('temperatureC' in t)) throw new Error('NO_DATA');
    return t;
  }
  function deviceLabel(d) {
    const parts=[d.model,d.soc,d.ramMiB?(d.ramMiB/1024).toFixed(1)+' GiB RAM':''].filter(Boolean);
    if (d.cpu) parts.push(d.cpu.map(x=>x.cores+' 核 × '+Math.round(x.maxKHz/1000)+' MHz').join(' / '));
    if (d.gpu) parts.push([d.gpu.model||d.gpu.kind.toUpperCase(),d.gpu.maxMHz?d.gpu.maxMHz+' MHz':''].filter(Boolean).join(' '));
    return parts.join(' · ');
  }
  function metricLabel(t) {
    return [['cpuLoadPct','整机 CPU','%'],['appCpuPct','目标主进程占整机 CPU','%'],['gpuLoadPct','整机 GPU','%'],['temperatureC','温度','℃'],['batteryPct','电量','%']]
      .filter(([k])=>own(t,k)).map(([k,l,u])=>l+' '+t[k]+u).join(' · ');
  }
  function localError(e) {
    const msg=String(e && e.message||'');
    if (/APP_EXEMPT|AI_EXEMPT|AI_POLICY/.test(msg)) return '这个应用有游戏、全速或熄屏专用档，AI 不会覆盖。';
    if (/AI_INACTIVE/.test(msg)) return '限频守护未运行、未亮屏或仍在准备。';
    if (/AI_CPU|AI_GPU/.test(msg)) return '当前硬件节点不足以执行这项调节。';
    if (/AI_MODE|^MODE$/.test(msg)) return '运行模式已改变，请按当前模式重新生成。';
    if (/AI_STALE|AI_CHANGED/.test(msg)) return '本机配置已改动，旧建议没有写入。';
    if (/APP_FOCUS/.test(msg)) return '未确认目标保持在前台，本次没有发送给 AI。';
    if (/APP_GONE|BAD_PKG|NO_APP|NOT_INSTALLED|^TARGET$/.test(msg)) return '找不到目标，请从本机应用详情重新进入。';
    if (/^MODULE$|E\/(UNKNOWN|AI_UPGRADE)/.test(msg)) return '请先更新配套的 SOC 模块（25020 或以上）。';
    if (/^DEVICE$/.test(msg)) return '读不到可调的 CPU 或 GPU 配置。';
    if (/^NO_DATA$/.test(msg)) return '没有读到真实负载或温度，本次没有发送给 AI。';
    if (/^schema$/.test(msg)) return '建议与当前模式、应用或硬件不符，未写入。';
    if (/^LOCAL_BUSY$/.test(msg)) return '上一项设置尚未确认，请稍后重试。';
    return '设备操作未能确认，请检查当前配置后重试。';
  }
  function addRow(list,title,value,cls) {
    const row=el('div',cls); row.append(el('dt',null,title),el('dd',null,value)); list.append(row);
  }
  function mount(adapter, session) {
    let p, epoch=0, seenMode, liveMode=null, modeError='', reading=false, again=false;
    const state={target:null, current:null, telemetry:null, busy:false, draft:null, pending:null, message:'',bad:false,
      builtin:P.defaultPreset, custom:null, rows:P.list()};
    const mode=()=>liveMode && liveMode===adapter.mode()?liveMode:null;
    const targetKey=()=>state.target?.pkg||'';
    const status=(s,bad=false)=>{state.message=s;state.bad=bad;};
    function invalidate() {state.draft=state.cloudDraft=state.pending=null;state.telemetry=null;epoch++;}
    function guard(m, gen) { if (m!==mode() || gen!==epoch || !adapter.aiOpen()) throw new Error('MODE'); }
    function installedTarget(target) {
      return target && C.isPackage(target.pkg) ? {pkg:target.pkg,label:String(target.label||target.pkg).slice(0,100)} : null;
    }
    const answers=questions.map(()=>null);
    function makeSurvey() {
      const card=el('section','card sf-feature sf-survey');
      card.append(el('h3',null,'问答调优'),el('p',null,'仅在本机计算，不消耗额度。可单独预览，也可与 AI 建议合并，冲突时以你的回答为准。'));
      questions.forEach(([label,options],i)=>{
        const group=el('div','sf-ai-chips');
        group.setAttribute('role','group');group.setAttribute('aria-label',label);
        for (const [title,value] of options) {
          const b=button(title);b.classList.add('sf-ai-chip');b.setAttribute('aria-pressed',String(value===null));
          b.onclick=()=>{
            answers[i]=value;
            for (const x of group.children) x.setAttribute('aria-pressed',String(x===b));
            if (state.draft?.survey) state.draft=state.cloudDraft;
            status('已更新回答，尚未写入。');sync();
          };
          group.append(b);
        }
        card.append(el('b',null,label),group);
      });
      const actions=el('div','sf-actions'), only=button('仅预览问答'), merge=button('结合 AI 建议',true);
      only.onclick=()=>previewAnswers(null);merge.onclick=()=>previewAnswers(state.cloudDraft);
      actions.append(only,merge);card.append(actions);
      return {card,only,merge};
    }
    function previewAnswers(cloud) {
      const c=state.current;
      if (!c?.token || c.blocked || state.busy || state.pending || !adapter.aiOpen()) return;
      if (cloud && cloud.token!==c.token) {status(localError(new Error('AI_STALE')),true);sync();return;}
      const changes={...cloud?.changes,...surveyPatch(c.baseline,answers)};
      for (const k of Object.keys(changes)) if (String(changes[k])===c.baseline[k]) delete changes[k];
      state.draft=null;
      if (!Object.keys(changes).length) {status('问答与当前配置一致，无需写入。');sync();return;}
      state.draft={...c,mode:'smart',survey:true,changes,
        summary:cloud?'已合并本机问答。与你的回答冲突的建议已排除。':'仅根据本机回答调整学习偏好，不改运行模式和固定频率。'};
      status('请核对下方预览，确认后才会写入。');sync();
      p.preview.scrollIntoView?.({block:'nearest'});
    }
    async function collect(m,target) {
      const base=await adapter.readConfig();
      if (!base || base.STRATEGY!==m) throw new Error('MODE');
      const pkg=target?.pkg;
      const seen=C.build(await (pkg?adapter.api('ai_context',pkg):adapter.api('ai_context')),base,pkg);
      if (seen.context.config.strategy!==m) throw new Error('MODE');
      if (!target && m==='smart') {
        const {loaded,token,weight}=seen;
        const valid=loaded && Object.entries(smart).every(([k,[lo,hi]])=>C.integer(loaded[k],lo,hi)!==null);
        const blocked=!valid || !/^[a-f0-9]{64}$/.test(token||'')?'未确认守护已加载智能参数。请检查模块版本和游戏交权状态。':
          !seen.enabled?'六态包络或学习已关闭，不写入未启用的参数。':
          Object.keys(smart).some(k=>loaded[k]!==base[k])?'配置已保存，等待守护重新加载。':'';
        return {m,context:seen.context,allowed:smart,local:null,baseline:valid?loaded:{},token,weight,blocked};
      }
      const allowed=target?C.availableAppFields(seen.context.device):
        Object.fromEntries(Object.entries(C.availableCapFields(seen.context.device)).filter(([k])=>own(seen.fixed,k)));
      if (!Object.keys(allowed).length) throw new Error('DEVICE');
      return {m,context:seen.context,allowed,local:seen.local,baseline:target?seen.local.current:m==='cap'?seen.fixed:base};
    }
    async function refreshMode(force=false) {
      if (!p || !adapter.aiVisible() || !adapter.available() || state.busy || adapter.localBusy()) return;
      if (reading) {again ||= force; return;}
      reading=true;
      const target=state.target, key=targetKey();
      try {
        const actual=(await adapter.api('ai_mode')).trim();
        if (!C.validMode(actual)) throw new Error('MODE');
        if (actual!==adapter.mode()) await adapter.readConfig();
        if (actual!==adapter.mode()) throw new Error('MODE');
        liveMode=actual; modeError=''; sync();
        if (force || key!==targetKey() || !state.current || state.current.blocked) {
          const checked=await collect(actual,target);
          if (mode()===actual && key===targetKey() && adapter.aiOpen()) {
            if (state.draft?.token && state.draft.token!==checked.token) {
              state.draft=state.cloudDraft=null;status(localError(new Error('AI_STALE')),true);
            }
            state.current=checked;
            if (force && !checked.blocked) session.guestQuota().catch(()=>{});
          }
        }
      } catch(e) {
        if (key===targetKey()) {
          state.current=null; modeError=localError(e);
          if (!liveMode || /AI_(INACTIVE|UPGRADE|MODE)|^MODE$|E\/UNKNOWN/.test(String(e.message))) liveMode=null;
        }
      } finally {
        reading=false; sync();
        if (again) {again=false;refreshMode(true);}
      }
    }
    function currentRows() {
      const c=state.current;
      if (p.shownConfig===c && p.shownError===modeError) return;
      p.shownConfig=c;p.shownError=modeError;
      p.values.replaceChildren();
      p.values.hidden=!c;
      if (!c) {
        p.device.textContent=modeError || (adapter.available()?'正在读取本机配置…':'配套模块连接后显示当前参数。');
        return;
      }
      p.device.textContent=c.allowed===smart?(c.blocked || '守护已加载 · 只调整以下三项，不切换运行模式。'):deviceLabel(c.context.device);
      for (const [k,meta] of Object.entries(c.allowed)) {
        const old=c.baseline[k];
        const auto=k==='FSM_LEARN_PROGRESS' && old==='-1' && c.weight!=null;
        addRow(p.values,meta[2],old==null||old===''?'未读取':c.local&&old===0?'跟随当前模式':
          auto?'自动（当前 '+c.weight+' / 1000）':formatted(k,old,meta));
      }
    }
    function presetButton(item, custom) {
      const b=button(item.name); b.classList.add('sf-ai-chip');
      b.dataset.preset=custom?'custom':item.id;
      b.onclick=()=>{
        if (state.busy || state.pending) return;
        state.builtin=custom?null:item;state.custom=custom?item.name:null;
        p.goal.value=custom?item.goal:P.text(item,mode(),state.target);
        p.editor.hidden=true; p.presetFeedback.textContent=''; state.draft=state.cloudDraft=null;
        sync();
      };
      return b;
    }
    function renderPresetButtons() {
      p.customs.replaceChildren(...state.rows.map(x=>presetButton(x,true)));
      p.customs.hidden=!state.rows.length;
    }
    function sync() {
      if (!p) return;
      const m=mode();
      if (m!==seenMode) {
        if (seenMode && m!==seenMode && (state.draft || state.pending || state.busy)) status(localError(new Error('MODE')),true);
        state.current=null;
        invalidate(); seenMode=m;
        if (state.builtin && m) p.goal.value=P.text(state.builtin,m,state.target);
      }
      p.mode.textContent=m==='smart'&&!state.target?'智能模式 · 六状态限频':m?modes[m]:modeError?'未确认模式':'读取中';
      p.target.hidden=!state.target;
      p.target.textContent=state.target?'目标应用：'+state.target.label+'（'+state.target.pkg+'）':'';
      currentRows();
      p.usage.textContent=session.quota();
      p.usage.hidden=!p.usage.textContent;
      const exhausted=session.exhausted() && !state.pending;
      const locked=state.busy || Boolean(state.pending);
      const settingsBusy=adapter.localBusy();
      const ready=adapter.available() && !settingsBusy && Boolean(m && state.current && !state.current.blocked);
      p.refresh.disabled=reading || locked || settingsBusy;
      p.survey.card.hidden=m!=='smart' || !!state.target;
      for (const b of p.survey.card.querySelectorAll('button')) b.disabled=locked || !ready;
      p.survey.merge.hidden=!state.cloudDraft;
      p.survey.only.disabled ||= answers.every(x=>x===null);
      p.notice.textContent=modeError || state.current?.blocked?'':(settingsBusy?'上一项设置正在保存。':!ready?'等待守护进程确认当前配置。':exhausted?'今日额度已用完。':'');
      p.notice.hidden=!p.notice.textContent;
      const goal=P.inspect(p.goal.value);
      p.count.textContent=(goal ? goal.length : Array.from(p.goal.value).length)+' / '+P.maxChars;
      p.goal.setAttribute('aria-invalid',goal?.valid?'false':'true');
      p.hint.textContent=goal?.valid?'留空按日常均衡。预设只填入内容，点击 AI 调节才发送提示词、配置与必要的设备读数。':'提示词最多 160 个字符（UTF-8 ≤ 480 字节），可换行，不支持控制字符。';
      p.goal.disabled=locked;
      p.editor.querySelectorAll('input, button').forEach(x=>x.disabled=locked);
      p.save.disabled=locked || !goal?.valid || !goal.text;
      p.rename.hidden=!state.custom;
      p.remove.hidden=!state.custom;
      p.remove.disabled=p.rename.disabled=locked;
      for (const b of p.wrap.querySelectorAll('.sf-ai-compose .sf-ai-chips button')) {
        b.disabled=locked;
        const active=b.dataset.preset==='custom'?state.custom===b.textContent:state.builtin?.id===b.dataset.preset;
        b.setAttribute('aria-pressed',String(active && (b.dataset.preset!=='custom' ||
          state.rows.some(x=>x.name===state.custom && x.goal===goal?.text))));
      }
      p.generate.disabled=!ready||exhausted||session.busy()||state.busy||!goal?.valid;
      p.generate.textContent=state.busy?'正在处理…':state.pending?'重试同一请求':'AI 调节';
      p.cancel.hidden=!state.pending || state.busy;
      p.status.textContent=state.message;
      p.status.hidden=!state.message;
      p.status.dataset.error=String(state.bad);
      p.measure.textContent=state.telemetry?metricLabel(state.telemetry):'';
      p.measure.hidden=!p.measure.textContent;
      renderPreview(ready);
    }
    function renderPreview(ready) {
      p.preview.hidden=!state.draft;
      if (p.shownDraft===state.draft) {
        if (p.confirmApply) p.confirmApply.disabled=!ready||state.busy||session.busy();
        if (p.closePreview) p.closePreview.disabled=state.busy;
        return;
      }
      p.shownDraft=state.draft;p.confirmApply=p.closePreview=null;
      p.preview.replaceChildren();
      if (!state.draft) return;
      const d=state.draft;
      p.preview.append(el('h3',null,'参数预览 · '+modes[d.mode]),el('p',null,d.summary));
      const values=el('dl');
      for (const [k,n] of Object.entries(d.changes)) {
        const meta=d.allowed[k], old=d.baseline[k];
        addRow(values,meta[2],(old==null||old===''||d.local&&old===0?'未设置':formatted(k,old,meta))+' → '+formatted(k,n,meta));
      }
      const actions=el('div','sf-actions'), apply=button('确认应用',true), close=button('关闭建议');
      p.confirmApply=apply;p.closePreview=close;
      apply.disabled=!ready||state.busy||session.busy(); close.disabled=state.busy;
      apply.onclick=()=>applyDraft(d); close.onclick=()=>{state.draft=state.cloudDraft=null;sync();};
      actions.append(apply,close);p.preview.append(values,actions);
    }
    function presetEditor(existing) {
      p.editor.hidden=false; p.editor.dataset.original=existing||'';
      p.title.value=existing||'';p.presetFeedback.textContent=''; p.title.focus();
    }
    function show(parent, rawTarget) {
      const target=installedTarget(rawTarget);
      if (state.target?.pkg!==target?.pkg) {
        invalidate(); state.current=null; status('');modeError='';
        if (p && state.builtin) p.goal.value=P.text(state.builtin,mode(),target);
      }
      state.target=target;
      if (!p) {
        const wrap=el('div','sf-ai-layout');
        const overview=el('section','card sf-feature sf-ai-config');
        const top=el('div','sf-ai-head'), cfgTitle=el('h3',null,'当前配置参数'), badge=el('span','sf-ai-mode');
        const targetText=el('p'), device=el('p'), values=el('dl','sf-ai-values'), measure=el('p');
        const refresh=button('刷新');refresh.onclick=()=>refreshMode(true);
        top.append(cfgTitle,refresh); overview.append(top,badge,targetText,device,values,measure);
        const card=el('section','card sf-feature sf-ai-compose');
        const presets=el('div','sf-ai-presets'), standard=el('div','sf-ai-chips'), customs=el('div','sf-ai-chips');
        presets.append(standard);
        const goal=el('textarea');goal.id='sfAiGoal';goal.rows=4;goal.maxLength=640;
        goal.placeholder='例如：主要刷视频，希望滑动顺畅，同时减少发热。';
        goal.setAttribute('aria-describedby','sfAiGoalHint');goal.value=P.text(state.builtin,mode(),target);
        const hint=el('p');hint.id='sfAiGoalHint';const count=el('span','sf-ai-counter');
        const tip=el('div','sf-ai-hints');tip.append(hint,count);
        const save=button('保存为预设'), rename=button('编辑预设'), remove=button('删除自定义预设');
        const presetActions=el('div','sf-ai-preset-actions'); presetActions.append(save,rename,remove);
        const editor=el('form','sf-ai-editor'); editor.hidden=true;
        const title=el('input');title.id='sfAiPresetName';title.type='text';title.autocomplete='off';title.maxLength=36;
        const confirm=button('保存预设',true), close=button('取消保存'), controls=el('div','sf-actions');confirm.type='submit';
        controls.append(confirm,close);editor.append(field('预设名称',title),controls);
        const presetFeedback=el('p','sf-ai-feedback');presetFeedback.setAttribute('role','status');
        const generate=button('AI 调节',true), cancel=button('放弃重试');
        const actions=el('div','sf-actions sf-ai-main-action'); actions.append(generate,cancel);
        const usage=el('p'), notice=el('p'), stateLine=live();
        const preview=el('section','card sf-feature sf-preview');preview.hidden=true;
        const survey=makeSurvey();
        card.append(el('h3',null,'预设推荐提示词'),presets,field('调节提示词',goal),tip,el('b',null,'本机提示词'),customs,
          presetActions,editor,presetFeedback,usage,actions,notice,stateLine);
        wrap.append(overview,card,survey.card,preview);
        p={wrap,mode:badge,refresh,survey,target:targetText,device,values,measure,presets,customs,goal,hint,count,save,rename,remove,
            editor,title,presetFeedback,generate,cancel,usage,notice,status:stateLine,preview};
        for (const item of P.builtins) standard.append(presetButton(item,false));
        renderPresetButtons();
        goal.oninput=()=>{state.builtin=null;state.draft=state.cloudDraft=null;sync();};
        save.onclick=()=>presetEditor('');
        rename.onclick=()=>presetEditor(state.custom);
        remove.onclick=()=>{
          if (!state.custom) return;
          if (P.remove(state.custom)) {state.custom=null;state.rows=P.list();p.editor.hidden=true;renderPresetButtons();p.presetFeedback.textContent='已删除本机预设。';}
          else p.presetFeedback.textContent='未能删除本机预设。';
          sync();
        };
        editor.onsubmit=e=>{e.preventDefault();savePreset(title.value,editor.dataset.original);};
        close.onclick=()=>{editor.hidden=true;p.save.focus();};
        generate.onclick=generateDraft;
        cancel.onclick=()=>{state.pending=null;status('已放弃重试。若建议已生成，仍按当次计入额度。');sync();};
      }
      if (p.wrap.parentNode!==parent) parent.append(p.wrap);
      sync();refreshMode(true);
    }
    function savePreset(name,old) {
      const result=P.save(name,p.goal.value,old);
      if (result.error) {p.presetFeedback.textContent=result.error;return;}
      state.rows=P.list();state.custom=result.item.name;state.builtin=null;
      p.editor.hidden=true; p.presetFeedback.textContent='已保存在本机：'+result.item.name;
      renderPresetButtons(); sync();
      Array.from(p.customs.children).find(b=>b.textContent===state.custom)?.focus();
    }
    async function prepare(m,gen) {
      const text=P.inspect(p.goal.value);
      if (!text?.valid) throw new Error('GOAL');
      const builtin=state.builtin || (!text.text?P.defaultPreset:null);
      const goal=text.text || P.text(P.defaultPreset,m,state.target);
      const target=state.target;
      let snapshot=await collect(m,target);
      guard(m,gen);
      let telemetry;
      if (target) {
        status('请切到「'+target.label+'」并保持在前台约 10 秒，再回来查看建议。');sync();
        const r=await adapter.workload(target.pkg);
        if (!r || r.code!==0) throw new Error(r?.code===78?'MODULE':'APP_FOCUS');
        telemetry=C.workload(r.stdout,target.pkg);
        const checked=await collect(m,target);
        if (checked.local.token!==snapshot.local.token) throw new Error('AI_STALE');
        snapshot=checked;
      } else {
        telemetry=readSnapshot(await adapter.api('ai_snapshot'));
        // Re-read setting values after sampling as the user may have edited a slider elsewhere.
        snapshot=await collect(m,target);
      }
      guard(m,gen);
      if (!target && m==='smart') {
        if (snapshot.blocked) throw new Error('AI_STALE');
        telemetry.current={};
        for (const [k,range] of Object.entries(smart)) {
          const n=C.integer(snapshot.baseline[k],range[0],range[1]);
          if (n!==null) telemetry.current[k]=n;
        }
      }
      state.current=snapshot;state.telemetry=telemetry;
      return {...snapshot,mode:m,request:{requestId:session.requestId(),preference:builtin?.preference||'balanced',
        telemetry,context:snapshot.context,goal}};
    }
    async function generateDraft() {
      const m=mode(), gen=epoch;
      if (!m||!state.current||state.current.blocked||!adapter.available()||adapter.localBusy()||state.busy||session.busy()||
          (session.exhausted()&&!state.pending)||!P.inspect(p.goal.value)?.valid) return;
      state.busy=true;state.draft=state.cloudDraft=null;
      status('读取设备实际配置与当前模式…');session.update();sync();
      try {
        const retry=state.pending;
        const req=retry||await prepare(m,gen);
        if (retry) {
          const now=await collect(m,state.target);
          if (now.blocked || retry.token!==now.token || retry.local?.token!==now.local?.token || Object.keys(retry.allowed).some(k=>
            !own(now.allowed,k) || now.baseline[k]!==retry.baseline[k])) throw new Error('AI_STALE');
        }
        guard(req.mode,gen);state.pending=req;
        status('正在请求建议，本机尚未写入。');sync();
        const r=await session.tune(req.request);
        guard(req.mode,gen);
        if (!r.ok) {
          if (!session.retryable(r.error)) state.pending=null;
          status(req.token&&r.error==='INVALID_TUNE_REQUEST'?'云端未接受三项智能参数，请检查服务端版本。可先使用本机问答。':session.error(r),true);return;
        }
        state.pending=null;
        const d=r.recommendation;
        if (!d || d.strategy!==req.mode || typeof d.summary!=='string' || (req.local?
            d.scope!=='app'||d.target!==req.local.pkg : d.scope!=='device'||own(d,'target'))) throw new Error('schema');
        const changes=validChanges(d.changes,req.allowed);
        if (own(changes,'FSM_BATTERY_BIAS') && Math.abs(changes.FSM_BATTERY_BIAS-Number(req.baseline.FSM_BATTERY_BIAS))>500) throw new Error('schema');
        for (const [key,value] of Object.entries(changes)) if (String(req.baseline[key])===String(value)) delete changes[key];
        if (!Object.keys(changes).length) {status('建议与当前参数相同，无需应用。');return;}
        state.draft={...req,summary:d.summary,changes};
        if (req.token) state.cloudDraft=state.draft;
        status('建议已生成，确认后才会应用。');
      } catch(e) {
        if (gen===epoch && adapter.aiOpen()) {
          if (/AI_STALE|AI_MODE|^MODE$|AI_POLICY|APP_EXEMPT/.test(String(e.message))) state.pending=null;
          status(e.message==='GOAL'?'请检查提示词长度和格式。':localError(e),true);
        }
      } finally {state.busy=false;session.update();sync();if (!state.current) refreshMode(true);}
    }
    async function applyDraft(d) {
      if (state.draft!==d||d.mode!==mode()||!adapter.available()||state.busy||session.busy()) return;
      state.busy=true;status('正在核对当前参数并应用…');session.update();sync();
      try {
        await adapter.apply(d,validChanges(d.changes,d.allowed));
        state.draft=state.cloudDraft=null;
        state.current=null;
        if (d.survey) {
          answers.fill(null);
          for (const group of p.survey.card.querySelectorAll('.sf-ai-chips')) {
            for (const b of group.children) b.setAttribute('aria-pressed',String(b===group.firstElementChild));
          }
        }
        status(d.local?'已保存该应用的 '+modes[d.mode]+' 上限，在目标应用前台时生效。':
          d.token?'已保存并回读，加载状态以守护返回为准。':'已保存并回读 '+modes[d.mode]+' 的配置。');
      } catch(e) {
        if (/AI_STALE|AI_MODE|AI_EXEMPT|NOT_INSTALLED|AI_CHANGED/.test(String(e.message))) state.draft=state.cloudDraft=null;
        status(localError(e),true);
      } finally {state.busy=false;session.update();sync();refreshMode(true);}
    }
    function leave() {
      if (!p) return;
      // Permit recovering a request that may have succeeded upstream when leaving temporarily.
      state.draft=state.cloudDraft=null; state.current=null; state.telemetry=null; p.editor.hidden=true; epoch++;
    }
    return {show,sync,refreshMode,leave,busy:()=>state.busy};
  }
  global.SocAiPanel={mount};
})(window);
