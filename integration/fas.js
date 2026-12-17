function fasPending(s) { return s.fas_pending === '1' || s.fas_state === 'pending'; }
function fasGame(s) {
  return s.alive === '1' && s.state === 'game' && s.reason === 'game' && s.screen === 'on' &&
    s.strat !== '1' && s.disabled !== '1' && s.safemode !== '1' && s.paused !== '1';
}
function fasFps(v) { return /^[1-9]\d{1,2}$/.test(v) && +v >= 24 && +v <= 240; }
function fasActive(s) {
  if (!fasGame(s) || s.fas_api !== '2' || s.fas_mode !== '1' || s.fas_effective !== '1' ||
      s.fas_pending !== '0' || s.fas_exclusive !== '1' || s.handoff_pending !== '0' ||
      !['trial','hold'].includes(s.fas_state) || !fasFps(s.fas_fps) || !/^policy(0|[1-9]\d*)$/.test(s.fas_policy) ||
      !/^[1-9]\d{0,9}$/.test(s.fas_base) || !/^[1-9]\d{0,9}$/.test(s.fas_target) ||
      s.fas_actual !== s.fas_target || +s.fas_target >= +s.fas_base) return false;
  /* 不能用其他频域的回读来证明这次调频。 */
  var caps = Object.keys(s).filter(function (k) { return /^cpu_cap\d+$/.test(k) && String(s[k]).split(',')[4] === 'fas'; });
  if (caps.length !== 1) return false;
  var v = String(s[caps[0]]).split(','), t = s.fas_target, cur = s['cpucur_' + s.fas_policy.slice(6)];
  return cur === t && v.length === 7 && /^[0-3]$/.test(v[0]) && v[1] === t && v[2] === t &&
    v[3] === t && v[5] === '0' && +v[6] >= +s.fas_base;
}
/* 总开关走共享配置队列；游戏只改参与标记，不改名单、线程分配或总开关。 */
var fasPage = null, fasWriting = null, fasBefore = null, fasDemo = new Map();
function fasSupported() {
  return DEMO || (IS_APP && store.ready && store.status.fas_api === '2' && ['0','1'].includes(store.conf.FAS_ENABLED));
}
function fasSmart() { return store.conf.STRATEGY === 'smart' || (!DEMO && store.status.strat === '1'); }
function fasBusy() { return saving || configAction || !!uncertain || !!fasWriting || Object.keys(pending).length > 0; }
function fasOpen(p) { return !!p && p === fasPage && route.tab === 'adv' && route.adv === 'fas'; }
function fasPackage(pkg) {
  return typeof pkg === 'string' && pkg.length <= 160 && /^[A-Za-z][A-Za-z0-9_]*(?:\.[A-Za-z][A-Za-z0-9_]*)+$/.test(pkg);
}
function fasReason(key) {
  var why = {off:'功能已关闭', smart:'智能模式下暂停', not_game:'等待游戏进入前台', no_profile:'未找到游戏设置',
    excluded:'本游戏已排除', learning:'正在识别帧档', profile:'正在核对游戏设置', screen:'屏幕未点亮',
    foreground:'前台不稳定', identity:'无法核实游戏身份', overlay:'存在遮挡窗口', layer:'游戏画面未确认',
    no_frames:'没有有效帧', sequence:'帧序列不连续', timeout:'采样超时', thermal:'温控保护', battery:'电量保护',
    charging:'充电保护', pressure:'CPU 压力过高或无法读取', topology:'无法核实调频域', activity:'等待主调频域稳定',
    residency:'无法核实线程驻留，暂不调频', low_target:'低帧目标高于当前均帧保护线', observe:'只采集呈现帧，不写频率',
    protected:'满血或开机保护，交还系统', unconfirmed:'未能确认稳定帧档', shift:'帧档变化，等待重新识别',
    refresh:'当前刷新率不足以支持目标帧率', fps_mismatch:'实测帧档与手动目标不符，未试降',
    frequency:'没有可安全降低的频率', handoff:'等待日常限频交权', thread:'等待线程恢复', target:'帧率不稳定',
    drop:'检测到掉帧，撤回调频', external:'其他策略已接管', readback:'频率回读未确认', config:'设置变更或不可用',
    ok:'', cooldown:'冷却中，暂不调频'};
  return Object.prototype.hasOwnProperty.call(why,key) ? why[key] : '等待确认';
}
function fasReport(p) {
  var s = store.status, enabled = store.conf.FAS_ENABLED, valid = fasSupported();
  var live = valid && !DEMO && s.alive === '1' && s.disabled !== '1' && s.paused !== '1' && s.safemode !== '1';
  var states = {off:'已关闭',smart:'已暂停',waiting:'等待中',warmup:'采样中',baseline:'采样中',observe:'仅观察',
    trial:'待复核',hold:'待复核',cooldown:'冷却中',blocked:'暂不调频',pending:'等待恢复'};
  function sample(fps,avg,low,frames) {
    var a = [];
    if (fasFps(fps)) a.push(fps + ' 帧档');
    if (/^\d{1,4}(?:\.\d+)?$/.test(avg) && +avg > 0) a.push('平均 ' + avg + ' FPS');
    if (+frames >= 100 && /^\d{1,4}(?:\.\d+)?$/.test(low) && +low > 0) a.push('1% Low ' + low + ' FPS');
    return a.join(' · ');
  }
  var state, detail = '';
  if (!valid) { state = '不支持'; detail = '当前模块不支持 FAS，请更新配套模块。'; }
  else if (DEMO) { state = '本地预览'; detail = '不会写入模块'; }
  else if (live && fasPending(s)) { state = '等待恢复'; detail = '正在恢复 CPU 上限 · ' + (fasReason(s.fas_reason) || '等待回读'); }
  else if (fasSmart()) { state = '已暂停'; detail = '智能模式下暂停，切回固定封顶后可用。'; }
  else if (fasBefore != null || (uncertain && uncertain.patch.FAS_ENABLED != null)) state = '开关待确认';
  else if (!live) state = '守护未运行或已暂停';
  else if (s.fas_mode !== enabled) state = '等待守护确认';
  else if (enabled === '0') { state = '已关闭'; detail = '可提前选择参与的游戏'; }
  else if (s.fas_state === 'observe' && (!fasGame(s) || !['2','3'].includes(s.fas_tune_api) || s.fas_exclusive !== '0' ||
           s.fas_effective !== '0' || s.fas_pending !== '0' || s.handoff_pending !== '0' || s.fas_target !== '0' ||
           s.fas_actual !== '0' || s.fas_base !== '0' || s.fas_policy !== '-')) state = '等待守护确认';
  else {
    state = fasActive(s) ? '调频生效' : Object.prototype.hasOwnProperty.call(states,s.fas_state) ? states[s.fas_state] : '等待确认';
    var game = fasGame(s);
    detail = [game && /^(warmup|baseline|trial|hold|observe)$/.test(s.fas_state) && sample(s.fas_fps,s.fas_avg,s.fas_low,s.fas_frames), fasReason(s.fas_reason),
      game && s.fas_exclusive === '1' && '本游戏线程分配暂停'].filter(Boolean).join(' · ');
  }
  function set(n,v) { if (n.textContent !== v) n.textContent = v; }
  set(p.state,state); set(p.detail,detail);
  var last = live && fasPackage(s.fas_last_pkg), summary = '';
  if (last) {
    summary = '上次游戏 · ' + appName(s.fas_last_pkg) + '\n' + [sample(s.fas_last_fps,s.fas_last_avg,s.fas_last_low,s.fas_last_frames),
      s.fas_last_applied === '1' ? '曾调频' : '未调频', fasReason(s.fas_last_reason)].filter(Boolean).join(' · ');
  }
  p.last.hidden = !last; set(p.last,summary);
}

function fasNode(to,tag,cls,text,id) {
  var node = el(tag,cls,text);
  if (id) node.id = id;
  if (tag === 'button') node.type = 'button';
  return to.appendChild(node);
}
function renderFas(body) {
  var p = fasPage = { games:new Map(), rows:new Map(), seq:0, loaded:false };
  var add = fasNode, top = add(body,'div','card list fas-card');
  var row = add(top,'div','row');
  add(row,'span','thread-mark').innerHTML = FUNC_ICONS.fas;
  var label = add(row,'div','lbl');
  add(label,'b',null,'FAS 帧感调频');
  p.targetLabel=add(label,'span',null,'自动识别帧档，掉帧时撤回调频');
  var master = makeSwitch(false,function (on) {
    if (!fasOpen(p) || !fasSupported() || fasSmart() || fasBusy()) return;
    if (on === (store.conf.FAS_ENABLED === '1')) return;
    if (!DEMO) fasBefore = store.conf.FAS_ENABLED;
    var work = commit({FAS_ENABLED:on?'1':'0'},{now:true});
    updateFas();
    return work.then(function () { fasBefore = null; updateFas(); });
  },true,'FAS 帧感调频总开关');
  p.master = row.appendChild(master).firstChild; p.master.id = 'fasEnabled';
  var report = add(top,'div','thread-info'); report.setAttribute('aria-live','polite');
  p.state = add(report,'span',null,null,'fasState');
  p.detail = add(report,'span',null,null,'fasDetail');
  p.tuneSlot = add(body,'div','card list fas-card',null,'fasTune');
  p.card = add(body,'div','card list fas-card');
  var head = add(p.card,'div','thread-head');
  p.count = add(head,'b',null,null,'fasCount');
  p.retry = add(head,'button',null,'重新扫描','fasRescan');
  p.retry.onclick = function () { if (!p.retry.disabled) return loadFas(p); };
  p.note = add(p.card,'p','thread-info',null,'fasNote'); p.note.setAttribute('aria-live','polite');
  p.list = add(p.card,'div',null,null,'fasGames');
  p.help = add(body,'div','fas-help');
  add(p.help,'span',null,'仅显示主用户已安装且设为游戏的应用。');
  add(p.help,'button',null,'去「应用」补录','fasApps').onclick = function () {
    if (fasOpen(p)) { appTab = 'apps'; go('apps'); }
  };
  p.last = add(body,'p',null,null,'fasLast');
  updateFas();
}

/* 高级调节仅在独立端确认能力后开放；预览使用同一套参数定义。 */
var fasTargetField={key:'FAS_TARGET_FPS',id:'fasTarget',label:'目标帧率',min:0,max:240,rec:0,auto:24,unit:' FPS',
  hint:'按游戏实际帧档选择，非屏幕刷新率。可选自动或 24–240 FPS。未匹配时不试降，不解锁游戏帧率。'};
var fasExamples=[60,90,120,144,165,180,185,200,240];
function fasManual() { return DEMO || store.status.fas_tune_api==='3'; }
function fasFields() { return fasManual() ? [fasTargetField].concat(fasTuneFields) : fasTuneFields; }
var fasTuneFields = [
  {key:'FAS_MARGIN_60_X10', id:'fasMargin', label:'帧率余量', min:0, max:30, rec:10,
    hint:'以 60 帧为基准。余量 1.0 在 90 帧时放宽 1.5 FPS，在 120 帧时放宽 2 FPS。', unit:' FPS'},
  {key:'FAS_TARGET_PM', id:'fasTrim', label:'目标帧率微调', min:-50, max:10, rec:0,
    hint:'正值收紧，负值放宽。每 1‰ 对应 60 帧档的 0.060 FPS。', unit:'‰', signed:true},
  {key:'FAS_CORRECT', id:'fasCorrect', label:'实时修正', min:0, max:1, rec:1, flag:true,
    hint:'试降后按短窗均帧和较慢的 10% 帧判断是否提前撤回。关闭后仍保留严重掉帧保护。'},
  {key:'FAS_LOW_FPS', id:'fasLow', label:'1% Low 目标', min:0, max:240, rec:0, auto:5, unit:' FPS',
    hint:'自动适配帧档与非整数节拍。手动可选 5–240 FPS；目标高于当前均帧保护线时不试降。'},
  {key:'FAS_OBSERVE', id:'fasObserve', label:'仅观察', min:0, max:1, rec:0, flag:true,
    hint:'打开总开关后只测呈现帧，不改 CPU 上限，不暂停游戏线程分配。关闭此项才允许 FAS 试降。'}
];
var fasTuneDraft = {};
function fasTuneValid(f,v) {
  return typeof v === 'string' && /^(0|-?[1-9]\d*)$/.test(v) && +v >= f.min && +v <= f.max && (!f.auto || !+v || +v>=f.auto);
}
function fasTuneSupported() {
  return fasSupported() && (fasManual() || store.status.fas_tune_api === '2') &&
    fasFields().every(function (f) { return fasTuneValid(f,store.conf[f.key]); });
}
function fasTuneFormat(f,v) {
  if (f.flag) return +v ? '开启' : '关闭';
  if (f.auto && !+v) return '自动';
  return (f.signed && +v > 0 ? '+' : '') + (f.key === 'FAS_MARGIN_60_X10' ? (+v / 10).toFixed(1) : v) + f.unit;
}
/* 只覆盖改过的字段；刷新、折叠、返回时保留未提交值，其他项始终跟随配置。 */
function fasTuneValues(defaults) {
  var values = {};
  fasFields().forEach(function (f) {
    var k = f.key;
    values[k] = defaults ? String(f.rec) : fasTuneDraft[k] != null ? fasTuneDraft[k] : store.conf[k];
  });
  return values;
}
function fasTuneEditable(p) {
  return fasOpen(p) && !p.tunePanel.hidden && fasTuneSupported() && !fasSmart() && !fasBusy();
}
function finishFasTune(owner,patch,ok) {
  if (ok) {
    Object.keys(patch).forEach(function (k) { if (fasTuneDraft[k] === patch[k]) delete fasTuneDraft[k]; });
  } else {
    /* 保留送出的一整组，不能用不一致的回读静默替换用户选择。 */
    fasTuneDraft = Object.assign({},patch,fasTuneDraft);
  }
  if (fasOpen(owner)) toast(ok ? '高级调节已保存' : humanize('E/VERIFY'),{bad:!ok});
}
function fasTuneEntry(p) {
  var add = fasNode, btn = p.tuneToggle = add(p.tuneSlot,'button','row tap',null,'fasTuneToggle');
  add(add(btn,'span','lbl'),'b',null,'高级调节');
  p.tuneState = add(btn,'span',null,null,'fasTuneState');
  add(btn,'i','chev','›').setAttribute('aria-hidden','true');
  btn.setAttribute('aria-controls','fasTunePanel');
  btn.setAttribute('aria-expanded','false');
  p.tunePanel = add(p.tuneSlot,'div',null,null,'fasTunePanel');
  p.tunePanel.hidden = true;
  btn.onclick = function () {
    if (!fasOpen(p) || !fasTuneSupported()) return;
    if (!p.tuneUI) buildFasTune(p);
    p.tunePanel.hidden = !p.tunePanel.hidden;
    btn.setAttribute('aria-expanded',String(!p.tunePanel.hidden));
    updateFasTune(p);
  };
}

function buildFasTune(p) {
  var add = fasNode, panel = p.tunePanel, ui = p.tuneUI = {};
  add(panel,'p','thread-info','对所有参与的游戏生效。FAS 关闭时也可预调，不会改变总开关或游戏选择。');
  ui.manual=fasManual();
  fasFields().forEach(function (f) {
    var item = add(panel,'div','fas-tune-item'), head = add(item,'div','fas-tune-head');
    add(head,'b',null,f.label);
    var ctl = ui[f.key] = {};
    function edit(v) {
      if (!fasTuneEditable(p) || !fasTuneValid(f,String(v))) return;
      if (String(v) === store.conf[f.key]) delete fasTuneDraft[f.key];
      else fasTuneDraft[f.key] = String(v);
      updateFasTune(p);
    }
    if (f.flag) {
      var sw = makeSwitch(false,function (on) { edit(on ? 1 : 0); },false,f.label);
      sw.style.marginLeft = 'auto';
      ctl.input = head.appendChild(sw).firstChild;
    } else {
      ctl.value = add(head,'output',null,null,f.id+'Value');
      ctl.value.setAttribute('for',f.id);
    }
    var range = f.flag ? '' : fasTuneFormat(f,f.min) + ' 至 ' + fasTuneFormat(f,f.max) + ' · ';
    add(item,'div','fas-tune-rec',range+'推荐 '+fasTuneFormat(f,f.rec));
    if (!f.flag) {
      var bar = add(item,'div','fas-tune-bar');
      function step(delta) {
        var b = add(bar,'button',null,delta < 0 ? '−' : '+',f.id+(delta < 0 ? 'Minus' : 'Plus'));
        b.setAttribute('aria-label',f.label+(delta < 0 ? '减少' : '增加')+(f.auto ? '一档' : fasTuneFormat(f,1).replace(/^\+/,'')));
        b.onclick = function () {
          if (!b.disabled) edit(f.auto && +ctl.input.value===0 ? f.auto : f.auto && +ctl.input.value===f.auto && delta<0 ? 0 : +ctl.input.value + delta);
        };
        return b;
      }
      ctl.minus = step(-1);
      var input = ctl.input = add(bar,'input','slider');
      input.type = 'range'; input.min = f.min; input.max = f.max; input.step = 1;
      input.setAttribute('aria-label',f.label);
      input.addEventListener('input',function () {
        if (f.auto && +input.value>0 && +input.value<f.auto) input.value=+input.value<f.auto/2?'0':String(f.auto);
        edit(input.value);
      });
      ctl.plus = step(1);
    }
    if (f===fasTargetField) {
      var presets=add(item,'div','fas-targets');
      ctl.presets=[0].concat(fasExamples).map(function(fps){
        var btn=add(presets,'button',null,fps?String(fps):'自动','fasPick'+fps);
        btn.setAttribute('aria-label',fps?fps+' FPS':'自动识别');
        btn.onclick=function(){if(!btn.disabled) edit(fps);};
        return {fps:fps,btn:btn};
      });
    }
    ctl.input.id = f.id;
    add(item,'p',null,f.hint,f.id+'Hint');
    ctl.input.setAttribute('aria-describedby',f.id+'Hint');
    if (f.key === 'FAS_TARGET_PM') {
      var box = add(panel,'div',null,null,'fasTunePreview');
      ui.caption=add(box,'p',null,'静态均帧保护线示例，并非锁帧');
      var samples = add(box,'div','fas-tune-samples');
      fasExamples.forEach(function (fps) { ui[fps] = add(samples,'b',null,null,'fasLine'+fps); });
      ui.custom=add(samples,'b',null,null,'fasLineCustom');
      ui.limit = add(box,'p',null,null,'fasTuneLimit');
    }
  });
  var note = add(panel,'div','fas-tune-foot');
  ui.msg = add(note,'p',null,null,'fasTuneMsg'); ui.msg.setAttribute('aria-live','polite');
  ui.discard = add(note,'button',null,'放弃改动','fasTuneDiscard');
  ui.discard.onclick = function () {
    if (fasTuneEditable(p)) { fasTuneDraft = {}; updateFasTune(p); }
  };
  var actions = add(panel,'div','fas-tune-foot');
  ui.reset = add(actions,'button','btn ghost','恢复推荐值','fasTuneReset');
  ui.reset.onclick = function () {
    if (!fasTuneEditable(p)) return;
    var rec = fasTuneValues(true);
    fasTuneDraft = fasFields().some(function (f) { return rec[f.key] !== store.conf[f.key]; }) ? rec : {};
    updateFasTune(p);
  };
  ui.save = add(actions,'button','btn primary','保存调节','fasTuneSave');
  ui.save.onclick = function () {
    if (!fasTuneEditable(p) || ui.save.disabled) return;
    var values = fasTuneValues();
    if (!fasFields().every(function (f) { return fasTuneValid(f,values[f.key]); })) return;
    var work = commit(values,{now:true});
    updateFas();
    return work;
  };
}

/* 保持原节点与输入焦点；只在展开时刷新数值，不把轮询当作重新进入页面。 */
function updateFasTune(p) {
  var supported = fasTuneSupported(), ui = p.tuneUI;
  p.targetLabel.textContent=supported && fasManual() ? '目标帧率：'+fasTuneFormat(fasTargetField,store.conf.FAS_TARGET_FPS)+' · 在高级调节中设置' : '自动识别帧档，掉帧时撤回调频';
  if (ui && ui.manual!==fasManual()) {
    p.tunePanel.innerHTML=''; p.tunePanel.hidden=true; p.tuneToggle.setAttribute('aria-expanded','false');
    ui=p.tuneUI=null; delete fasTuneDraft.FAS_TARGET_FPS;
  }
  p.tuneSlot.hidden = !supported;
  if (!supported) return;
  if (!p.tuneToggle) fasTuneEntry(p);
  var values = fasTuneValues(), smart = fasSmart(), busy = fasBusy();
  var waiting = uncertain && uncertain.patch.FAS_MARGIN_60_X10 != null;
  var writing = saving && inFlight.FAS_MARGIN_60_X10 != null;
  var dirty = fasFields().some(function (f) { return values[f.key] !== store.conf[f.key]; });
  var state = waiting ? '待确认' : writing ? '核验中…' : smart ? '只读' : dirty ? '未保存' : values.FAS_OBSERVE === '1' ? '仅观察' : '';
  if (p.tuneState.textContent !== state) p.tuneState.textContent = state;
  if (!ui || p.tunePanel.hidden) return;
  var locked = smart || busy;
  fasFields().forEach(function (f) {
    var ctl = ui[f.key], input = ctl.input, v = values[f.key];
    input.disabled = locked;
    if (ctl.presets) ctl.presets.forEach(function(x){
      x.btn.disabled=locked; x.btn.setAttribute('aria-pressed',String(+v===x.fps));
    });
    if (f.flag) { input.checked = v === '1'; return; }
    ctl.minus.disabled = locked || +v === f.min;
    ctl.plus.disabled = locked || +v === f.max;
    if (String(input.value) !== v) input.value = v;
    var text = fasTuneFormat(f,v);
    if (ctl.value.textContent !== text) {
      ctl.value.textContent = text;
      input.setAttribute('aria-valuetext',text);
      input.style.setProperty('--p',((+v-f.min)*100/(f.max-f.min))+'%');
    }
  });
  /* 和守护一样先算比例，再夹紧；显示值不参与控制。 */
  var scale = 3 * (1000 + +values.FAS_TARGET_PM) - 5 * +values.FAS_MARGIN_60_X10;
  var notes = [], blocked = [];
  var target=+values.FAS_TARGET_FPS || 0;
  ui.caption.textContent=target?'所选目标的均帧保护线，并非锁帧':'自动识别 · 常见帧档保护线示例，并非锁帧';
  fasExamples.forEach(function(fps){ui[fps].hidden=!!target && target!==fps;});
  ui.custom.hidden=!target || fasExamples.includes(target);
  (target?[target]:fasExamples).forEach(function (fps) {
    var line = fps * clamp(scale,2850,3000) / 3000;
    var text = fps+' 帧档 → '+line.toFixed(3)+' FPS';
    var output=ui[fps] || ui.custom;
    if (output.textContent !== text) output.textContent = text;
    if (+values.FAS_LOW_FPS > line) blocked.push(fps);
  });
  if (scale <= 2850 || scale >= 3000) notes.push(scale <= 2850 ? '已达帧档的 95% 下限。' : '已达原帧档上限。');
  if (blocked.length) notes.push('低帧目标过高，'+blocked.join('、')+' 帧档不会试降。');
  if (values.FAS_OBSERVE === '1') notes.push('仅观察时不按保护线调频。');
  ui.limit.hidden = !notes.length;
  ui.limit.textContent = notes.join(' ');
  ui.save.disabled = locked || !dirty;
  ui.reset.disabled = locked;
  ui.discard.hidden = !dirty || locked;
  var msg = smart ? '智能模式下只读' : waiting ? '正在确认调节结果…' : busy ? '正在核验配置…' :
    dirty ? '有改动，保存后生效' : '调节或恢复推荐值后，请点「保存调节」。';
  if (ui.msg.textContent !== msg) ui.msg.textContent = msg;
}

function fasGames(text) {
  var games = new Map();
  String(text).split(/\r?\n/).filter(Boolean).forEach(function (line) {
    var v = /^([^=]+)=([01])$/.exec(line);
    if (!v || !fasPackage(v[1]) || games.has(v[1])) throw new Error('游戏列表格式异常');
    games.set(v[1],v[2]);
  });
  return games;
}
function readFas() {
  if (!DEMO) return api('fas_games').then(fasGames);
  return Promise.resolve(new Map(appData.games.map(function (pkg) { return [pkg,fasDemo.get(pkg) || '1']; })));
}

/* 图标优先取本地缓存和原生桥。长列表只同步取首屏，其余按可见范围排队。 */
function fasIcon(row,pkg,index) {
  if (!DEMO && !store.icons[pkg] && index < 8 && nativeBridge && nativeBridge.iconOf) {
    try {
      var uri = String(nativeBridge.iconOf(pkg) || '');
      if (/^data:image\//.test(uri)) store.icons[pkg] = uri;
    } catch (e) {}
  }
  var icon = row.appendChild(appIcon(pkg));
  icon.setAttribute('aria-hidden','true');
  if (DEMO) icon.classList.add('fas-stamp');
  else if (store.icons[pkg]) {
    /* 已缓存的图标不经过队列，不能让隐藏的懒加载图片一直等不到首次显示。 */
    var img = icon.children[1];
    img.loading = 'eager'; img.hidden = false; icon.firstChild.hidden = true;
  } else queueIcon(pkg,row);
  return icon.firstChild;
}
function fasNames(p) {
  p.rows.forEach(function (item,pkg) {
    var name = appName(pkg);
    item.title.textContent = name;
    item.letter.textContent = Array.from(name)[0];
    item.input.setAttribute('aria-label',name + '参与 FAS');
  });
  fasReport(p);
}
function listFas(p,games,scan) {
  var keys = Array.from(games.keys()), old = Array.from(p.games.keys());
  p.games = games; p.loaded = true;
  /* 同一名单回读时保留滚动、焦点与图标，轮询不重建列表。 */
  if (keys.length !== old.length || keys.some(function (pkg,i) { return pkg !== old[i]; })) {
    p.list.innerHTML = ''; p.rows.clear();
    keys.forEach(function (pkg,i) {
      var row = p.list.appendChild(el('div','row'));
      var letter = fasIcon(row,pkg,i);
      var label = row.appendChild(el('div','lbl'));
      var item = { title:label.appendChild(el('b')), letter:letter, hint:label.appendChild(el('span',null,'已排除')) };
      item.input = row.appendChild(makeSwitch(false,function (on) {
        if (p.rows.get(pkg) === item) return writeFas(p,pkg,on);
      },true)).firstChild;
      item.input.setAttribute('data-pkg',pkg);
      p.rows.set(pkg,item);
    });
  }
  if (!DEMO && fasPackage(store.status.fas_last_pkg)) keys.push(store.status.fas_last_pkg);
  if (!DEMO && keys.length) {
    if (scan || !p.labels) p.labels = nativeAppLabels();
    keys.forEach(function (pkg) {
      if (p.labels[pkg] && p.labels[pkg] !== pkg) store.labels[pkg] = p.labels[pkg];
      else if (store.labels[pkg] === pkg) delete store.labels[pkg];
    });
    var seq = p.seq;
    loadLabels(Array.from(new Set(keys)),function () { fasNames(p); },
      function () { return fasOpen(p) && seq === p.seq; });
  }
  fasNames(p);
}

/* 路由实例和读取序号都匹配时才更新。读取失败保留旧行，但不允许按旧名单写入。 */
function loadFas(p) {
  if (!fasOpen(p) || !fasSupported() || fasWriting) return;
  var seq = ++p.seq;
  p.loading = true; p.failed = ''; p.error = ''; fasControls(p);
  return readFas().then(function (games) {
    if (!fasOpen(p) || seq !== p.seq || !fasSupported()) return;
    p.loading = false; listFas(p,games,true); fasControls(p);
  }).catch(function (e) {
    if (!fasOpen(p) || seq !== p.seq) return;
    p.loading = false; p.failed = '读取失败：' + humanize(e); fasControls(p);
  });
}
function fasControls(p) {
  var count = 0, busy = fasBusy();
  p.rows.forEach(function (item,pkg) {
    var on = p.games.get(pkg) === '1';
    if (on) count++;
    item.input.checked = on;
    item.hint.hidden = on;
    item.input.disabled = !!(busy || fasSmart() || p.loading || p.failed);
  });
  p.count.textContent = p.loaded ? '共 ' + p.games.size + ' 款 · ' + count + ' 款参与' : '游戏';
  p.retry.disabled = !!(p.loading || fasWriting);
  p.retry.textContent = fasWriting ? '核验中…' : p.loading ? '扫描中…' : '重新扫描';
  var note = p.failed || p.error || (p.loaded && !p.games.size ? '没有检测到游戏，可在「应用」页设置游戏场景。' : '');
  p.note.classList.toggle('bad',!!(p.error || p.failed));
  p.note.hidden = !note; p.note.textContent = note;
}
function updateFas() {
  var p = fasPage;
  if (!fasOpen(p)) return;
  var supported = fasSupported();
  p.master.checked = supported && (fasBefore != null ? fasBefore : store.conf.FAS_ENABLED) === '1';
  p.master.disabled = !supported || fasSmart() || fasBusy();
  p.card.hidden = p.help.hidden = !supported;
  updateFasTune(p);
  fasReport(p);
  if (!supported) { ++p.seq; p.loaded = false; p.loading = false; p.failed = ''; return; }
  if (!p.loaded && !p.failed && !p.loading && !fasWriting) loadFas(p);
  else fasControls(p);
}
function writeFas(p,pkg,on) {
  if (!fasOpen(p) || !fasSupported() || fasSmart() || fasBusy() || !p.loaded || p.loading || p.failed ||
      !fasPackage(pkg) || !p.games.has(pkg) || on === (p.games.get(pkg) === '1')) return;
  var value = on ? '1' : '0', seq = ++p.seq, error = '';
  p.error = ''; fasWriting = p; updateFas();
  var action;
  if (DEMO) {
    fasDemo.set(pkg,value); action = Promise.resolve();
  } else {
    action = api('fas_game',pkg,value).then(function (ack) {
      if (String(ack).trim() !== 'OK ' + pkg + '=' + value) throw new Error('未收到匹配的写入确认');
    }).catch(function (e) { error = humanize(e); });
  }
  /* 即使超时也只补读，不重发。按真实快照显示，不把缺行、拒绝或错包当成成功。 */
  function current() { return fasOpen(p) && seq === p.seq && fasSupported(); }
  return action.then(readFas).then(function (games) {
    if (!current()) return;
    listFas(p,games,false);
    if (error || games.get(pkg) !== value) p.error = '写入未确认：' + (error || humanize('E/VERIFY'));
    else pollStatus();
  }).catch(function (e) {
    if (current()) p.failed = '写入未确认：' + (error || humanize(e)) + '，请重新扫描。';
  }).then(function () {
    /* 返回再进入时，新页等旧写入结束后自行读取。 */
    fasWriting = null; updateFas();
  });
}
