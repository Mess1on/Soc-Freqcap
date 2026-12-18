// Run the actual inline page JS, supplying a small DOM and fake root bridges.
// node src/test_ui_parity.js [webroot/index.html]
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const html = fs.readFileSync(process.argv[2] || path.join(__dirname, '../webroot/index.html'), 'utf8');
const scripts = [...html.matchAll(/<script>([\s\S]*?)<\/script>/g)];
const ui = scripts.find(m => m[1].includes('function rawExec'))[1];
const hook = `window.testUI = {
  rawExec, findRoot, api, boot, refreshConf, commit, reconcileUncertain, stateInfo,
  applyScene, loadAllApps, loadApps, loadCat, applyMode, route, go, openAdv,
  renderMisc, exportConf, openSheet, store, appData, appScene, renderApps, refreshApps,
  pickBulkMode, getSceneBusy() { return sceneBusy; },
  sceneOf, renderStrength, setAppTab(tab) { appTab = tab; },
  applyStrength, flush, openCatEdit, importConf, catLine, boostStatus, boostSummary, boostRows, renderModeStatus,
  saveSliders, stageSliders, stageCap, discardSliders, refreshPreset, bindEvents,
  limiterStatus, renderCapStrategy, renderFuncGrid, renderEnergyStats, renderCapReadback, pollStatus, renderAll,
  setApi(f) { api = f; }, setDemo() { DEMO = true; },
  setRender(f) { renderAll = f; },
  get uncertain() { return uncertain; }
};`;

function context(extra = {}) {
  const nodes = {};
  function node(id = '') {
    const attrs = new Map(), classes = new Set(), listeners = {};
    return {
      id, hidden: true, style: { setProperty() {} }, children: [], listeners,
      classList: {
        add(c) { classes.add(c); }, remove(c) { classes.delete(c); },
        contains(c) { return classes.has(c); },
        toggle(c, on) { if (on ?? !classes.has(c)) classes.add(c); else classes.delete(c); }
      },
      setAttribute(k,v) { attrs.set(k, v); }, getAttribute(k) { return attrs.get(k); },
      get isConnected() { return !!this.parentNode; },
      get firstChild() { return this.children[0]; },
      // 复现真实二级路由的容器清空操作，避免误点上次进入时遗留的按钮。
      get innerHTML() { return this.markup || ''; },
      set innerHTML(value) {
        this.markup = value;
        while (this.firstChild) this.removeChild(this.firstChild);
      },
      addEventListener(k,f) { (listeners[k] ??= []).push(f); },
      appendChild(child) { child.parentNode = this; this.children.push(child); return child; },
      removeChild(child) { this.children.splice(this.children.indexOf(child), 1); child.parentNode = null; },
      querySelector() { return null; }, querySelectorAll(s) {
        const all = [];
        function visit(parent) {
          for (const child of parent.children) {
            if (s === 'input[type=range]' && child.tagName === 'INPUT' && child.type === 'range') all.push(child);
            if (s === 'input' && child.tagName === 'INPUT') all.push(child);
            visit(child);
          }
        }
        visit(this);
        return all;
      }
    };
  }
  const get = id => nodes[id] ??= node(id);
  get('p-home').classList.add('on');
  for (const id of ['p-tune','p-apps','p-me','p-monitor','p-misc','p-perf','p-adv']) get(id);
  const timers = new Map(); let ticks = 0;
  const dom = {
    body: node(), documentElement: node(), readyState: 'loading', hidden: false,
    createElement: tag => Object.assign(node(), { tagName: tag.toUpperCase() }),
    getElementById: get,
    querySelector(s) {
      if (s.startsWith('#') && !s.includes(' ')) return get(s.slice(1));
      if (s === '.page.on') return Object.values(nodes).find(n => n.id?.startsWith('p-') && n.classList.contains('on'));
      return null;
    },
    querySelectorAll(s) { return s === '.page' ? Object.values(nodes).filter(n => n.id?.startsWith('p-')) : []; },
    listeners: {}, addEventListener(k,f) { (this.listeners[k] ??= []).push(f); }
  };
  const bag = new Map();
  const s = {
    URLSearchParams, location: { search: '' },
    document: dom, console: { log() {}, warn() {} }, history: { pushState() {}, replaceState() {} },
    addEventListener() {}, removeEventListener() {}, scrollTo() {}, innerHeight: 760,
    localStorage: { getItem: k => bag.get(k), setItem: (k,v) => bag.set(k,v), removeItem: k => bag.delete(k) },
    setTimeout(f, ms) { timers.set(++ticks, { f, ms }); return ticks; },
    clearTimeout(id) { timers.delete(id); }, setInterval() {}, clearInterval() {},
    ...extra
  };
  s.window = s;
  vm.runInNewContext(ui.replace(/\}\)\(\);\s*$/, hook+'\n})();'), s);
  return { s, get, timers, t: s.testUI };
}

const tick = () => new Promise(resolve => setImmediate(resolve));
const tests = [];
function test(name, fn) { tests.push([name, fn]); }

test('Game and sampler states distinguish actual handback, pause and missing samples', () => {
  const {t} = context();
  assert.match(t.stateInfo({state:'game',reason:'game',handoff_pending:'1'}).t, /正在交还/);
  assert.match(t.stateInfo({state:'game',reason:'game',handoff_pending:'0'}).t, /模块限制已交还/);
  assert.match(t.stateInfo({state:'game',reason:'camera',screen:'on',handoff_pending:'0'}).t, /扫码相机.*系统调度/);
  assert.doesNotMatch(t.stateInfo({state:'game',reason:'camera',screen:'off',handoff_pending:'0'}).t, /游戏中|扫码相机/);
  assert.match(t.stateInfo({state:'game',reason:'game',handoff_pending:'1',cpu_cap0:'3,1996800,0,1785600,handback,2,3532800'}).t, /系统上限更低，等待复核/);
  assert.match(t.stateInfo({state:'game',reason:'game'}).t, /未确认/);
  assert.doesNotMatch(t.stateInfo({state:'game',reason:'game',screen:'off',handoff_pending:'0'}).t, /游戏中/);
  assert.match(t.stateInfo({state:'game',reason:'game',screen:'deep',handoff_pending:'1'}).t, /熄屏.*正在交还/);
  assert.doesNotMatch(t.stateInfo({state:'full',screen:'deep',stat_power:'off'}).t, /深睡/);
  assert.match(t.stateInfo({state:'normal',screen:'deep',stat_power:'idle',soff_keep:'1'}).t, /系统深睡/);
  const c = {LIMITER:'1',LIMITER_SAMPLE:'3'};
  for (const [why, label] of [['charging','充电时暂停'],['smart','智能模式下暂停'],['screen-off','熄屏时暂停'],
    ['handback','系统接管期间暂停'],['dynamic','动态封顶运行中，辅助调速器暂停']])
    assert.equal(t.limiterStatus({alive:'1',lmwhy:why,lmsrc:'off'},c),label);
  assert.match(t.limiterStatus({alive:'1',lmwhy:'active',lmsrc:'no-data'},c), /未追加限频/);
  assert.match(t.limiterStatus({alive:'1',lmwhy:'active',lmsrc:'perf-fallback'},c), /最忙单核/);
});

test('Fixed-cap page explains grey controls and offers a working strategy switch', async () => {
  const {t,s} = context();
  t.store.ready = true;
  t.store.conf = {STRATEGY:'smart'};
  t.setRender(() => {});
  const writes = [];
  t.setApi((cmd,...args) => { if (cmd === 'conf_set_many') writes.push(args); return Promise.resolve(''); });
  const page = s.document.createElement('div');
  t.renderCapStrategy(page);
  function walk(n) { return [n].concat(n.children.flatMap(walk)); }
  const btn = walk(page).find(n => n.textContent === '切换到固定封顶');
  assert(btn);
  await btn.onclick();
  assert.deepEqual(writes,[['STRATEGY=cap']]);
});

function dynamicCapContext(app = true) {
  const {t,get,s} = context(app ? {SOC_APP_NATIVE:{}} : {}), calls = [];
  const conf = {STRATEGY:'cap', DYNAMIC_CAP:'0', LIMITER:'0', KERNEL_TUNE:'2', CHG_UNCAP:'1'};
  const status = {alive:'1', state:'normal', screen:'on', strat:'0', dc_api:'1', dc_state:'off', dc_why:'off'};
  const kv = data => Object.entries(data).map(([k,v])=>k+'='+v).join('\n');
  const api = async (cmd,...args) => {
    calls.push([cmd,...args]);
    if (cmd==='conf_set_many') { conf.DYNAMIC_CAP=args[0].split('=')[1]; return 'OK'; }
    if (cmd==='conf_get' || cmd==='conf_sync') return kv(conf);
    if (cmd==='status') return kv(status);
    throw Error(cmd);
  };
  t.store.ready = true; t.store.conf = {...conf}; t.store.status = {...status}; t.setApi(api);
  const walk = n => [n,...n.children.flatMap(walk)];
  const find = id => walk(get('advBody')).find(n=>n.id===id);
  // 状态轮询按 ID 更新已挂载的开关和报告，不能另建同名空节点。
  s.document.getElementById = id => find(id) || get(id);
  const text = (n=find('dynamicCapStatus')) => walk(n).map(x=>x.textContent).filter(Boolean).join(' ');
  const change = (on, input=find('dynamicCapEnabled')) => { input.checked=on; input.listeners.change[0](); };
  t.go('tune');
  get('funcGrid').children[3].children.find(n=>n.children[1].textContent==='限频策略').onclick();
  return {t,get,s,conf,status,api,calls,find,text,change};
}

test('动态封顶在限频策略内；旧守护、无效配置、非独立端及智能模式均不可写', () => {
  const {t,get,s,find,text,change,calls} = dynamicCapContext();
  const input = find('dynamicCapEnabled'), c=t.store.conf, st=t.store.status;
  assert.equal(t.route.adv,'capstrategy'); assert.equal(input.getAttribute('role'),'switch');
  assert.equal(input.getAttribute('aria-label'),'动态封顶'); assert(!input.disabled && !input.checked);
  assert.match(text(get('advBody')), /日常亮屏.*交互.*高负载.*超时.*每簇真实频表.*基础上限.*实际下限.*不强锁频.*内核参数调优/);
  assert.doesNotMatch(text(get('advBody')), /约\s*960\s*MHz/);
  assert.match(html, /id="verPill">V2\.6 Beta5<\/span>/);
  delete st.dc_api; change(true); assert(!input.checked && input.disabled);
  for (const api of [undefined, '0','01','2',1]) {
    st.dc_api=api; t.renderModeStatus(); assert(input.disabled); change(true); assert.match(text(),/不支持动态封顶/);
  }
  st.dc_api='1';
  for (const key of [undefined,'2','01']) {
    c.DYNAMIC_CAP=key; t.renderModeStatus(); assert(input.disabled && !input.checked); change(true);
  }
  c.DYNAMIC_CAP='1'; c.STRATEGY='smart'; t.renderModeStatus();
  assert(input.disabled && input.checked); assert.match(text(),/智能模式下只读/); change(false);
  c.STRATEGY='cap'; st.strat='1'; t.renderModeStatus(); assert(input.disabled && input.checked); change(false);
  st.strat='0'; t.renderModeStatus(); assert(!input.disabled && input.checked);
  assert(s.sfBack()); change(false); assert.equal(t.route.tab,'tune'); assert.deepEqual(calls,[]);
  const manager=dynamicCapContext(false); assert(manager.find('dynamicCapEnabled').disabled);
  manager.change(true); assert.deepEqual(manager.calls,[]);
});

test('动态封顶本地预览默认关闭，切换不读写设备', () => {
  const {t,find,change,calls,text}=dynamicCapContext();
  t.go('tune'); t.boot(); t.openAdv('capstrategy');
  assert.equal(t.store.conf.DYNAMIC_CAP,'0'); assert(!find('dynamicCapEnabled').checked);
  change(true); assert(find('dynamicCapEnabled').checked); assert.match(text(),/本地预览/);
  change(false); assert(!find('dynamicCapEnabled').checked); assert.deepEqual(calls,[]);
});

test('动态封顶只写一个键，配置回读不一致按实际值恢复，不更改辅助调速、充电和内核调优', async () => {
  const {t,get,find,change,api,calls,conf,text} = dynamicCapContext();
  conf.LIMITER='1'; await t.refreshConf(); calls.length=0;
  const input = find('dynamicCapEnabled');
  change(true); assert(input.disabled && !input.checked); assert.match(text(),/开关待确认/);
  await tick(); assert.deepEqual(calls,[['conf_set_many','DYNAMIC_CAP=1'],['conf_get'],['status']]);
  assert(input.checked && !input.disabled); assert.match(text(),/已暂停 · 辅助调速器已开启/);
  assert.deepEqual({...t.store.conf},{STRATEGY:'cap', DYNAMIC_CAP:'1', LIMITER:'1', KERNEL_TUNE:'2', CHG_UNCAP:'1'});
  t.setApi(async (cmd,...args)=>cmd==='conf_set_many'?'OK':api(cmd,...args));
  change(false); await tick(); assert(input.checked && !input.disabled); assert.equal(t.store.conf.DYNAMIC_CAP,'1');
  assert.match(get('toast').children.at(-1).textContent,/回读不一致/);
  t.setApi(api); change(false); await tick(); assert(!input.checked); assert.match(text(),/未开启/);
  assert.deepEqual(calls.slice(-3),[['conf_set_many','DYNAMIC_CAP=0'],['conf_get'],['status']]);
});

test('动态封顶等待配置回读期间，轮询不提前报成功，不重复提交、不丢滑条草稿', async () => {
  const {t,get,find,api,change,text,calls}=dynamicCapContext();
  await t.refreshConf(); let reply;
  t.setApi((cmd,...args)=>cmd==='conf_get' ? new Promise(resolve=>{reply=resolve;}) : api(cmd,...args));
  t.stageSliders({GPU_PCT:45}); change(true); await tick();
  t.pollStatus(); await tick();
  const input=find('dynamicCapEnabled'); assert(input.disabled && !input.checked); assert.match(text(),/开关待确认/);
  change(true); reply(await api('conf_get')); await tick();
  assert(input.checked && !input.disabled); assert.match(text(),/等待守护确认/);
  assert.deepEqual(calls.filter(([cmd])=>cmd==='conf_set_many'),[['conf_set_many','DYNAMIC_CAP=1']]);
  assert.equal(get('draftBar').hidden,false);
});

test('动态封顶保存或回读超时只对账不重发，离开页面后不重绘其他设置', async () => {
  for (const fail of ['conf_set_many','conf_get']) {
    const {t,api,find,get,text,change} = dynamicCapContext();
    await t.refreshConf(); let writes=0;
    t.setApi(async (cmd,...args)=>{
      if (cmd==='conf_set_many') writes++;
      if (cmd===fail) throw Error('调用超时');
      return api(cmd,...args);
    });
    change(true); await tick(); const input=find('dynamicCapEnabled');
    assert(t.uncertain && input.disabled && !input.checked); assert.match(text(),/待确认/);
    t.openAdv('global'); const first=get('advBody').firstChild;
    await t.reconcileUncertain(); await tick(); assert.equal(writes,1); assert.equal(t.uncertain,null);
    assert.equal(t.route.adv,'global'); assert.equal(get('advBody').firstChild,first);
    t.openAdv('capstrategy'); assert.equal(find('dynamicCapEnabled').checked, fail==='conf_get');
  }
});

test('动态封顶轮询更新负载与各簇上限，按同下标核验归属，缺测或读回不符不报生效', async () => {
  const {t,status,find,text,get}=dynamicCapContext();
  t.store.conf.DYNAMIC_CAP='1';
  const input=find('dynamicCapEnabled');
  Object.assign(status,{dc_state:'idle',dc_why:'low',dc_load:'0,18,-1',
    cpu_cap0:'3,1996800,960000,960000,base,0', dc_cpu0:'1996800,960000,960000,1',
    cpu_cap1:'0,2649600,2649600,2649600,base,0', dc_cpu1:'2649600,0,2649600,0',
    cpu_cap3:'2,2100000,1400000,1400000,base,0', dc_cpu3:'2100000,1400000,1400000,0'});
  t.pollStatus(); await tick();
  assert.equal(find('dynamicCapEnabled'),input); assert(input.checked);
  assert.match(text(),/静置档 · 持续低载.*整机平均忙碌 0% · 最忙核 18% · PSI —/);
  assert.match(text(),/基础上限 \/ 动态请求 \/ 系统回读（MHz）.*小核 1996.8 \/ 960 \/ 960 · 动态已确认/);
  assert.match(text(),/超大核 2649.6 \/ 无 \/ 2649.6.*大核 2100 \/ 1400 \/ 1400 · 归属未确认/);
  assert.match(text(get('policyList')),/动态封顶 静置档/);
  assert.match(get('capReadbackRows').textContent,/小核.*动态请求 960 MHz，动态已确认/);
  const title=find('dynamicCapStatus').firstChild; t.renderModeStatus(); assert.equal(find('dynamicCapStatus').firstChild,title);
  for (const bad of [{dc_cpu0:'1996800,960000,960000,0'},{dc_cpu0:'1996800,960000,800000,1'},
      {dc_cpu0:'900000,960000,960000,1'},{dc_cpu0:'1996800,960000,960000,2'},{dc_cpu0:'1996800,960000,960000'},
      {cpu_cap0:'3,1996800,960000,960000,base,1'},{cpu_cap0:'9,1996800,960000,960000,base,0'},
      {dc_why:'pending'},{cpu_cap0:status.cpu_cap1,cpu_cap1:status.cpu_cap0}]) {
    t.store.status={...status,...bad}; t.renderModeStatus();
    assert.match(text(),/静置档待确认/); assert.doesNotMatch(text(),/动态已确认/);
  }
  Object.assign(status,{dc_state:'mid',dc_load:'100,101,3'}); t.pollStatus(); await tick();
  assert.match(text(),/中档.*整机平均忙碌 100% · 最忙核 — · PSI 3%/);
  Object.assign(status,{dc_state:'restore',dc_why:'timeout'}); t.pollStatus(); await tick();
  assert.match(text(),/等待恢复 · 本轮降档超时/); assert.doesNotMatch(text(),/动态已确认/);
  delete status.dc_api; t.pollStatus(); await tick(); assert(input.disabled);
  assert.doesNotMatch(text(),/960|动态已确认|整机平均/); assert.doesNotMatch(text(get('policyList')),/动态封顶/);
});

test('动态封顶遵循守护实际充电放宽状态，不把旧 CHG_UNCAP 当成暂停证据', () => {
  const {t,text,calls} = dynamicCapContext(); t.store.conf.DYNAMIC_CAP='1';
  const watch={...t.store.status,dc_state:'watch',dc_why:'sample',dc_load:'-1,-1,-1'};
  function show(patch={}) { t.store.status={...watch,...patch}; t.renderModeStatus(); return text(); }
  assert.match(show(),/观察中.*等待有效采样.*整机平均忙碌 — · 最忙核 — · PSI —/);
  for (const [why,label] of [['touch','触控'],['interactive','交互'],['load','负载升高'],['pressure','排队压力'],
      ['wait','等待负载'],['vendor','系统限制'],['cooldown','冷却'],['target','目标频点'],['unsupported','不支持'],
      ['pending','回读确认'],['config','设置变化'],['limiter','辅助调速器'],['charging','充电'],['camera','相机']])
    assert(show({dc_why:why}).includes(label),why);
  for (const [patch,label] of [[{screen:'off'},/熄屏/],[{state:'game'},/不是日常/],[{state:'game',reason:'camera'},/相机/],
      [{alive:'0'},/守护未运行/],[{paused:'1'},/已暂停/],[{chg:'1',dc_why:'charging'},/充电/],[{strat:'1'},/智能模式/]]) {
    const msg=show(patch); assert.match(msg,label); assert.doesNotMatch(msg,/观察中|整机平均/);
  }
  assert.match(show({chg:'1'}),/观察中/);
  t.store.conf.CHG_UNCAP='0'; assert.match(show({chg:'1'}),/观察中/);
  t.store.conf.LIMITER='1'; t.store.conf.LIMITER_APPS='0'; assert.match(show(),/已暂停 · 辅助调速器已开启/);
  assert.match(t.limiterStatus({...watch,lmwhy:'dynamic'},t.store.conf),/动态封顶暂停/);
  assert.deepEqual(calls,[]);
});

test('限频模式首页只有同级入口，线程二级页独立保存、兼容旧后端且能返回', async () => {
  const {t,get,s} = context(), writes = [];
  t.store.ready = true;
  t.setRender(() => {});
  t.setApi((cmd,...args) => { if (cmd === 'conf_set_many') writes.push(args); return Promise.resolve(''); });
  function walk(n) { return [n].concat(n.children.flatMap(walk)); }
  function controls(conf) {
    t.store.conf = conf; get('funcGrid').children.length = 0; t.renderFuncGrid();
    const group = get('funcGrid').children[3];
    assert(!walk(group).some(n => n.id === 'threadCard' || n.getAttribute('role') === 'switch'));
    const entries = group.children.filter(n => n.children[1]?.textContent === '线程分配');
    assert.equal(entries.length,1);
    assert.equal(entries[0].tagName,'BUTTON');
    get('advBody').children.length=0;
    entries[0].onclick();
    assert.equal(t.route.adv,'threads'); assert.equal(t.route.advParent,'tune');
    assert.equal(get('p-adv').getAttribute('data-title'),'线程分配');
    const cards = get('advBody').children.filter(n => n.id === 'threadCard');
    assert.equal(cards.length, 1);
    const pair = walk(cards[0]).filter(n => n.getAttribute('role') === 'switch');
    assert.deepEqual(pair.map(n=>n.getAttribute('aria-label')), ['日常应用','游戏应用']);
    return pair;
  }
  const daily = {STRATEGY:'cap', THREAD_ALLOC:'0', THREAD_ALLOC_GAME:'0'};
  const [a,b] = controls(daily);
  assert(!a.disabled && !b.disabled && !a.checked && !b.checked);
  a.checked = true; a.listeners.change[0](); await t.flush();
  b.checked = true; b.listeners.change[0](); await t.flush();
  a.checked = false; a.listeners.change[0](); await t.flush();
  const pair = controls({STRATEGY:'smart', THREAD_ALLOC:'1', THREAD_ALLOC_GAME:'1'});
  for (const ctl of pair) { assert(ctl.checked && ctl.disabled); ctl.listeners.change[0](); }
  const legacy = controls({STRATEGY:'cap',THREAD_ALLOC:'1'});
  assert(legacy[0].checked && !legacy[0].disabled && legacy[1].disabled && !legacy[1].checked);
  legacy[1].listeners.change[0](); await t.flush();
  assert.deepEqual(writes, [['THREAD_ALLOC=1'],['THREAD_ALLOC_GAME=1'],['THREAD_ALLOC=0']]);
  const sub = s.document.createElement('div'); t.renderCapStrategy(sub);
  assert(!walk(sub).some(n=>n.id==='threadAllocStatus'));
  get('advBody').children[0].onclick();
  assert.equal(t.route.tab,'tune'); assert.equal(t.route.adv,null);
});

// 只用模拟接口驱动真实页面按钮，操作路径与触摸、原生返回一致。
function fasContext(native={}) {
  const icons=[], visits=[];
  const bridge = {
    apps() { visits.push('apps'); return 'com.test.one\t星河\ncom.test.two\t飞跃\ncom.test.other\t未设游戏\n'; },
    iconOf(pkg) { icons.push(pkg); return 'data:image/png;base64,YQ=='; }, ...native
  };
  const env = context(native===null ? {} : {SOC_APP_NATIVE:bridge}), {t,get}=env, calls=[];
  const db = {games:'com.test.one=1\r\ncom.test.two=0\n',enabled:'0'};
  t.store.ready = true;
  t.store.conf = { STRATEGY:'cap',FAS_ENABLED:'0',THREAD_ALLOC_GAME:'1' };
  t.store.status = { alive:'1',fas_api:'2',screen:'on',state:'game',reason:'game',handoff_pending:'0',
    fas_mode:'0',fas_state:'off',fas_reason:'off',fas_pending:'0',fas_effective:'0' };
  const api = async (cmd,...args) => {
    calls.push([cmd,...args]);
    if (cmd === 'fas_games') return db.games;
    if (cmd === 'conf_get' || cmd === 'conf_sync') return 'STRATEGY=cap\nFAS_ENABLED='+db.enabled+'\nTHREAD_ALLOC_GAME=1';
    if (cmd === 'status') return Object.entries(t.store.status).map(([k,v])=>k+'='+v).join('\n');
    if (cmd === 'conf_set_many') { db.enabled = args[0].split('=')[1]; return 'OK'; }
    if (cmd === 'fas_game') {
      const [pkg,value]=args;
      db.games=db.games.split(/\r?\n/).map(x=>x.startsWith(pkg+'=') ? pkg+'='+value : x).join('\n');
      return 'OK '+pkg+'='+value+'\n';
    }
    if (cmd === 'labels') return args.map(pkg=>pkg+'\t备用'+pkg.split('.').pop()).join('\n');
    return '';
  };
  t.setApi(api);
  function walk(n) { return [n,...n.children.flatMap(walk)]; }
  const all = () => walk(get('advBody'));
  const find = id => all().find(n=>n.id===id);
  const game = pkg => all().find(n=>n.tagName==='INPUT' && n.getAttribute('data-pkg')===pkg);
  const text = () => all().map(n=>n.textContent).join(' ');
  const change = (ctl,on) => { ctl.checked=on; ctl.listeners.change[0](); };
  return {...env,api,db,calls,find,text,game,change,all,icons,visits};
}

test('FAS 与线程同级 2×2，旧模块、能力缺失或非独立端不读写，智能模式只读', async () => {
  for (const missing of ['api','old','key','invalid','smart','manager']) {
    const {t,get,s,calls,find,text,game,change} = fasContext(missing==='manager' ? null : {});
    if (missing==='api') delete t.store.status.fas_api;
    if (missing==='old') t.store.status.fas_api='1';
    if (missing==='key') delete t.store.conf.FAS_ENABLED;
    if (missing==='invalid') t.store.conf.FAS_ENABLED='2';
    if (missing==='smart') t.store.conf.STRATEGY='smart';
    t.go('tune'); const group = get('funcGrid').children[3];
    assert.equal(group.children.length,4);
    assert(group.children.every(n=>n.tagName==='BUTTON' && !n.classList.contains('wide') && n.children.length===3));
    assert.equal(calls.length,0);
    group.children.find(n=>n.id==='fasEntry').onclick(); await tick();
    assert.equal(t.route.adv,'fas'); assert.equal(get('p-adv').getAttribute('data-title'),'FAS 帧感调频');
    assert(find('fasEnabled').disabled); change(find('fasEnabled'),true);
    if (missing==='smart') {
      assert.match(text(),/智能模式下暂停/); assert(game('com.test.one').disabled);
      change(game('com.test.one'),false); assert.deepEqual(calls,[['fas_games']]);
    } else { assert.match(text(),/不支持 FAS/); assert.deepEqual(calls,[]); }
    assert(s.sfBack()); assert.equal(t.route.tab,'tune'); assert.equal(t.route.adv,null);
  }
});

test('FAS 首次直达显示真实游戏名和图标，只有一个总开关和逐款参与开关', async () => {
  const {t,icons,visits,calls,all,text,find,game} = fasContext();
  t.openAdv('fas'); await tick();
  assert.deepEqual(calls,[['fas_games']]); assert.deepEqual(visits,['apps']);
  assert.deepEqual(icons,['com.test.one','com.test.two']);
  const images=all().filter(n=>n.tagName==='IMG' && n.src==='data:image/png;base64,YQ==');
  assert.equal(images.length,2); assert(images.every(n=>!n.hidden && n.loading==='eager'));
  images[0].onerror(); assert(images[0].hidden && !images[0].parentNode.firstChild.hidden);
  images[0].onload(); assert(!images[0].hidden && images[0].parentNode.firstChild.hidden);
  assert.deepEqual(all().filter(n=>n.tagName==='INPUT' || n.tagName==='SELECT').map(n=>[n.type,n.getAttribute('role')]),
    Array(3).fill(['checkbox','switch']));
  assert.match(text(),/自动识别帧档.*共 2 款 · 1 款参与.*星河.*飞跃.*主用户/s);
  assert.doesNotMatch(text(),/未设游戏|com\.test|仅观察|帧率目标|保存|1% Low|占位/);
  assert.equal(game('com.test.one').getAttribute('aria-label'),'星河参与 FAS');
  assert(find('fasLast').hidden); assert(find('fasNote').hidden);
  assert(!find('fasEnabled').checked && game('com.test.one').checked && !game('com.test.two').checked);
  t.renderModeStatus(); t.renderAll(); await tick();
  assert.deepEqual(visits,['apps']); assert.deepEqual(calls,[['fas_games']]);
});

// 高级调节共用一键版的模拟游戏桥；另存模块配置，避免用界面草稿给自身作证。
const fasRecommended = {FAS_MARGIN_60_X10:'10',FAS_TARGET_PM:'0',FAS_CORRECT:'1',FAS_LOW_FPS:'0',FAS_OBSERVE:'0'};
const confLines = obj => Object.entries(obj).map(([k,v])=>k+'='+v);
function fasTuneContext(native) {
  const env = fasContext(native), {t,calls,api,find} = env;
  t.store.status.fas_tune_api = '2';
  const config = {...t.store.conf, ...fasRecommended, GPU_PCT:'60'};
  t.store.conf = {...config};
  const mock = async (cmd,...args) => {
    if (!['conf_set_many','conf_get','conf_sync'].includes(cmd)) return api(cmd,...args);
    calls.push([cmd,...args]);
    if (cmd !== 'conf_set_many') return confLines(config).join('\n');
    for (const arg of args) { const [k,v] = arg.split('='); config[k]=v; }
    return 'OK '+args.length;
  };
  t.setApi(mock);
  const slide = (id,v) => { const input=find(id); input.value=String(v); input.listeners.input[0](); };
  const writes = () => calls.filter(([cmd])=>cmd==='conf_set_many');
  return {...env, config, mock, slide, writes};
}

const threadRec={THREAD_MAINT:'0',THREAD_IO:'0',THREAD_RENDER:'0',THREAD_WORK:'0',THREAD_SCAN_SEC:'8',THREAD_DELAY_SEC:'0'};
function threadContext() {
  const e=fasTuneContext();
  Object.assign(e.config,threadRec,{THREAD_ALLOC:'0'});
  e.t.store.conf={...e.config};e.t.store.status.ta_tune_api='1';e.t.openAdv('threads');
  return e;
}
test('线程开关卡与唯一的高级调节卡保留独立间距',()=>{
  const {t,find,all}=threadContext();
  t.renderModeStatus(); t.renderModeStatus();
  const card=find('threadCard'), tune=find('taTuneToggle').parentNode;
  assert.equal(all().filter(n=>n.id==='taTuneToggle').length,1);
  assert.equal(tune.parentNode,card.parentNode);
  assert.equal(card.parentNode.children[card.parentNode.children.indexOf(card)+1],tune);
  assert(card.classList.contains('thread-card'));
  assert.match(html,/\.thread-card\s*\{[^}]*margin:\s*0 0 12px;/);
});
test('线程高级项默认折叠，能力与六项配置齐全才开放，智能模式只读',()=>{
  const {t,find,writes,all}=threadContext();
  const show=()=>t.renderModeStatus();
  assert(find('taTunePanel').hidden && !find('ta_THREAD_SCAN_SEC'));
  for(const value of ['0','01',undefined,1]) {
    t.store.status.ta_tune_api=value; show();assert(find('taTuneToggle').parentNode.hidden);
  }
  t.store.status.ta_tune_api='1';
  for (const [key,val] of Object.entries({...threadRec,THREAD_SCAN_SEC:'1',THREAD_DELAY_SEC:'11'})) {
    t.store.conf[key]=key.endsWith('_SEC')?val:'3';show();assert(find('taTuneToggle').parentNode.hidden);
    t.store.conf[key]=threadRec[key];
  }
  show();find('taTuneToggle').onclick();assert.equal(find('taTuneState').textContent,'推荐');
  assert.equal(all().filter(n=>n.type==='range').length,2);
  assert.equal(find('ta_THREAD_SCAN_SEC').value,'8');assert.equal(find('ta_THREAD_DELAY_SEC').value,'0');
  t.store.status.strat='1';show();find('ta_THREAD_MAINT_2').onclick();find('taTuneSave').onclick();
  assert(all().filter(n=>n.tagName==='INPUT').every(n=>n.disabled));assert.deepEqual(writes(),[]);
  assert.equal(find('ta_THREAD_MAINT_0').getAttribute('aria-pressed'),'true');
});
test('线程角色、扫描间隔和延迟分别预调，保存与推荐只写六键并核验回读',async()=>{
  const {t,find,writes,slide,config,all,calls}=threadContext();
  await t.refreshConf();find('taTuneToggle').onclick();
  find('ta_THREAD_MAINT_1').onclick();find('ta_THREAD_IO_2').onclick();find('ta_THREAD_RENDER_1').onclick();
  slide('ta_THREAD_SCAN_SEC',2);slide('ta_THREAD_DELAY_SEC',10);
  assert(find('ta_THREAD_SCAN_SEC_minus').disabled && find('ta_THREAD_DELAY_SEC_plus').disabled);
  t.renderModeStatus(); assert.equal(find('taTuneState').textContent,'未保存');assert.deepEqual(writes(),[]);
  const save=find('taTuneSave');const work=save.onclick();
  assert(save.disabled && all().filter(n=>n.type==='checkbox').every(n=>n.disabled));
  assert.equal(t.store.conf.THREAD_SCAN_SEC,'8');save.onclick();await work;await tick();
  const custom={...threadRec,THREAD_MAINT:'1',THREAD_IO:'2',THREAD_RENDER:'1',THREAD_SCAN_SEC:'2',THREAD_DELAY_SEC:'10'};
  assert.deepEqual(writes(),[['conf_set_many',...confLines(custom)]]);assert.deepEqual(calls[2],['conf_get']);
  assert.equal(find('taTuneState').textContent,'自定义');find('taTuneReset').onclick();assert.equal(writes().length,1);
  await find('taTuneSave').onclick();assert.deepEqual(writes()[1],['conf_set_many',...confLines(threadRec)]);
  assert.equal(config.THREAD_ALLOC,'0');assert.equal(config.THREAD_ALLOC_GAME,'1');assert.equal(config.FAS_ENABLED,'0');
  assert.equal(find('taTuneState').textContent,'推荐');
});
test('线程调节跨页面草稿保留，错误回读不误报，超时只对账不重发',async()=>{
  const {t,find,mock,get,config}=threadContext();await t.refreshConf();find('taTuneToggle').onclick();
  find('ta_THREAD_DELAY_SEC_plus').onclick();const old=find('taTuneSave');
  t.go('tune');old.onclick();t.openAdv('threads');assert(find('taTunePanel').hidden);find('taTuneToggle').onclick();
  assert.equal(find('ta_THREAD_DELAY_SEC').value,'1');let writes=0;
  t.setApi((cmd,...a)=>{if(cmd==='conf_set_many'){writes++;return Promise.resolve('OK 6');}return mock(cmd,...a);});
  await find('taTuneSave').onclick();assert.equal(writes,1);assert.match(get('toast').children.at(-1).textContent,/回读不一致/);
  assert.equal(find('ta_THREAD_DELAY_SEC').value,'1');assert(!find('taTuneSave').disabled);
  t.setApi(async(cmd,...a)=>{if(cmd==='conf_set_many'){writes++;config.THREAD_DELAY_SEC='1';throw Error('超时');}return mock(cmd,...a);});
  await find('taTuneSave').onclick();assert(t.uncertain && find('taTuneSave').disabled);
  find('taTuneSave').onclick();await t.reconcileUncertain();assert.equal(writes,2);assert(!t.uncertain);
  assert.equal(t.store.conf.THREAD_DELAY_SEC,'1');assert(find('taTuneSave').disabled);
});

function threadRuleContext() {
  const e=threadContext(), {t,s,find,all,calls,mock}=e;
  const db=new Map([['com.test.two','--01,-']]);
  const bridge=async(cmd,...args)=>{
    if (!cmd.startsWith('thread_')) return mock(cmd,...args);
    calls.push([cmd,...args]);
    const [pkg,old,value]=args;
    if (cmd==='thread_apps') return ['com.test.one','com.test.two','com.test.other'].map(k=>k+'='+(+db.has(k))).join('\n')+'\n';
    if (cmd==='thread_rule_get') return pkg+'='+(db.get(pkg)||'default')+'\n';
    assert.equal(cmd,'thread_rule_set');
    if ((db.get(pkg)||'default')!==old) throw Error('E/CONFLICT');
    if (value==='default') db.delete(pkg); else db.set(pkg,value);
    return 'OK '+pkg+'='+value+'\n';
  };
  t.setApi(bridge); Object.assign(t.store.status,{ta_rule_api:'1',ta_topology:'capacity'}); t.renderModeStatus();
  const walk=n=>[n,...n.children.flatMap(walk)];
  const field=id=>walk(s.document.body).find(n=>n.id==='taRule'+id);
  const row=(pkg='com.test.one')=>all().find(n=>n.getAttribute('data-thread-pkg')===pkg);
  const expand=()=>find('taAppsToggle').onclick();
  const delay=value=>{const n=field('Delay');n.value=value;n.listeners.change[0]();};
  return {...e,db,bridge,row,field,expand,delay};
}
test('按应用偏好单独声明能力，按需加载、搜索、分页，损坏列表不部分显示',async()=>{
  const {t,calls,find,row,expand}=threadRuleContext();
  for (const value of [undefined,'01',1,'0']) {
    t.store.status.ta_rule_api=value;t.renderModeStatus();assert(find('taAppsCard').hidden);await expand();
  }
  assert.deepEqual(calls,[]);t.store.status.ta_rule_api='1';t.renderModeStatus();
  assert(!find('taAppsCard').hidden && find('taAppsPanel').hidden);assert.match(find('taAppsHint').textContent,/逐核算力/);
  await expand();assert(row() && row('com.test.other'));assert.equal(row('com.test.two').children[1].textContent,'专属');
  const search=find('taAppsSearch');search.value='星河';search.listeners.input[0]();assert(row() && !row('com.test.two'));
  search.value='';search.listeners.input[0]();
  for (const tail of ['com.test.one=0','com.*=1','com.x=2','a.1=0']) {
    t.setApi(async()=>`com.test.one=1\n${tail}`);await find('taAppsRefresh').onclick();
    assert(!row());assert.match(find('taAppsNote').textContent,/失败/);
  }
  t.setApi(async cmd=>cmd==='thread_apps'?Array.from({length:60},(_,i)=>`com.p${i}=0`).join('\n'):'');
  await find('taAppsRefresh').onclick();assert(!row('com.p59'));find('taAppsMore').onclick();assert(row('com.p59'));
});
test('按应用偏好独立写入并回读，恢复一包不改变其他应用、开关、FAS 和全局草稿',async()=>{
  const {t,find,expand,row,field,db,calls,delay,writes}=threadRuleContext();
  find('taTuneToggle').onclick();find('ta_THREAD_MAINT_2').onclick();await expand();await row('com.test.other').onclick();
  assert(field('Reset').disabled && field('Save').disabled);assert.equal(field('Delay').value,'-');
  field('_THREAD_MAINT_1').onclick();field('_THREAD_IO_2').onclick();
  for(const bad of ['01','11','-1','']) {delay(bad);assert(field('Save').disabled);}
  delay('10');const save=field('Save'), pending=save.onclick();save.onclick();
  assert(save.disabled && find('taTuneSave').disabled && find('taAppsToggle').disabled);
  await pending;await tick();assert(!field('Save'));assert.equal(db.get('com.test.other'),'12--,10');
  assert.deepEqual(calls.filter(([c])=>c==='thread_rule_set'),[['thread_rule_set','com.test.other','default','12--,10']]);
  await row('com.test.two').onclick();assert.equal(field('_THREAD_WORK_1').getAttribute('aria-pressed'),'true');
  await field('Reset').onclick();await tick();assert(!db.has('com.test.two'));assert.equal(db.size,1);
  await row('com.test.other').onclick();field('_THREAD_MAINT_-').onclick();field('_THREAD_IO_-').onclick();delay('-');
  await field('Save').onclick();assert.equal(db.size,0);assert.equal(writes().length,0);
  assert.equal(find('taTuneState').textContent,'未保存');assert.equal(t.store.conf.THREAD_ALLOC,'0');
  assert.equal(t.store.conf.THREAD_ALLOC_GAME,'1');assert.equal(t.store.conf.FAS_ENABLED,'0');
});
test('线程偏好拒绝错误回执或回读，冲突和超时只补读一次且不重发',async()=>{
  for (const fault of ['回执','错包','错值','超时','冲突','丢失']) {
    const {t,expand,row,field,db,bridge,delay}=threadRuleContext();await expand();await row().onclick();delay('0');
    let reads=0, writes=0;
    t.setApi(async(cmd,...args)=>{
      if(cmd==='thread_rule_set') {
        writes++;if(fault==='冲突') db.set(args[0],'2222,-');
        const result=await bridge(cmd,...args);if(fault==='超时') throw Error('timeout');
        return fault==='回执'?'OK com.test.two=----,0':result;
      }
      if(cmd==='thread_rule_get') {reads++;if(fault==='丢失') throw Error('timeout');
        if(fault==='错包') return 'com.test.two=----,0';if(fault==='错值') return args[0]+'=default';}
      return bridge(cmd,...args);
    });
    await field('Save').onclick();assert.match(field('Msg').textContent,/未确认/);assert(field('Save').disabled);field('Save').onclick();
    assert.equal(writes,1);assert.equal(reads,1);if(fault==='冲突') assert.equal(db.get('com.test.one'),'2222,-');
  }
});
test('线程偏好严格校验包名、格式和策略；关闭或切页后旧回包不得覆盖新页面',async()=>{
  const {t,s,expand,row,field,bridge,calls}=threadRuleContext();await expand();
  for(const bad of ['com.test.two=default','com.test.one=----,-','com.test.one=----,11','com.test.one=--03,-','com.test.one=default\ncom.test.one=default']) {
    t.setApi(async()=>bad);await row().onclick();assert(field('Save').disabled);assert.match(field('Msg').textContent,/读取失败/);s.sfBack();
  }
  let resolve;t.setApi(()=>new Promise(r=>{resolve=r;}));const late=row().onclick();s.sfBack();t.setApi(bridge);
  await row('com.test.two').onclick();resolve('com.test.one=----,6');await late;
  assert.equal(field('Package').textContent,'com.test.two');assert.equal(field('Delay').value,'-');
  t.store.status.strat='1';t.renderModeStatus();assert(field('Reset').disabled && field('Delay').disabled);field('Reset').onclick();
  assert(!calls.some(([cmd])=>cmd==='thread_rule_set'));t.store.status.strat='0';t.renderModeStatus();
  t.setApi((cmd,...args)=>cmd==='thread_rule_set'?new Promise(r=>{resolve=r;}):bridge(cmd,...args));
  const work=field('Reset').onclick();s.sfBack();t.go('tune');resolve('OK com.test.two=default');await work;
  assert(!field('Save'));assert.equal(t.route.tab,'tune');
});
test('线程偏好本地预览不调用后端，拓扑和等待原因不冒充生效',async()=>{
  const {t,get,expand,row,field,delay,calls}=threadRuleContext();
  for(const [why,re] of [['rules_changed',/重新核验/],['rules_invalid',/无法核验/],['app_system',/交给系统/],['layout_changed',/布局/],['zone_busy',/繁忙/],['cpu_sample',/逐核空闲/]]) {
    Object.assign(t.store.status,{ta_state:'wait',ta_scene:'game',ta_why:why,ta_active:'0'});t.renderModeStatus();
    assert.match(get('threadAllocStatus').textContent,re);
  }
  t.setDemo();t.appData.all=[{pkg:'com.test.one'}];await expand();await row().onclick();delay('1');await field('Save').onclick();
  await row().onclick();assert.equal(field('Delay').value,'1');await field('Reset').onclick();assert.deepEqual(calls,[]);
});

test('FAS 手动目标支持高刷和自定义帧档，保存后回读，旧接口保持五项',async()=>{
  const {t,find,slide,writes,config}=fasTuneContext();
  config.FAS_TARGET_FPS='0';t.store.status.fas_tune_api='3';
  await t.refreshConf();t.openAdv('fas');await tick();find('fasTuneToggle').onclick();
  assert.equal(find('fasTargetValue').textContent,'自动');
  assert.equal(find('fasLine165').textContent,'165 帧档 → 162.250 FPS');
  assert.equal(find('fasLine185').textContent,'185 帧档 → 181.917 FPS');
  find('fasTargetPlus').onclick();assert.equal(find('fasTarget').value,'24');
  find('fasTargetMinus').onclick();assert.equal(find('fasTarget').value,'0');
  find('fasPick165').onclick();assert.equal(find('fasTargetValue').textContent,'165 FPS');
  assert(find('fasLine120').hidden && !find('fasLine165').hidden);
  slide('fasTarget',173);assert.equal(find('fasLineCustom').textContent,'173 帧档 → 170.117 FPS');
  find('fasPick185').onclick();t.renderModeStatus();assert.equal(find('fasTarget').value,'185');
  assert.equal(writes().length,0);await find('fasTuneSave').onclick();
  assert.equal(writes()[0].length,7);assert(writes()[0].includes('FAS_TARGET_FPS=185'));
  assert.equal(t.store.conf.FAS_TARGET_FPS,'185');assert.equal(config.FAS_ENABLED,'0');
  find('fasTuneReset').onclick();await find('fasTuneSave').onclick();assert.equal(config.FAS_TARGET_FPS,'0');
  t.store.status.fas_tune_api='2';t.renderModeStatus();find('fasTuneToggle').onclick();
  assert(!find('fasTarget'));assert(find('fasMargin'));
});

async function ruleContext() {
  const e=fasTuneContext(), {t,s,all,calls,mock}=e;
  t.store.status.fas_tune_api='4'; e.config.FAS_TARGET_FPS='0'; t.store.conf={...e.config};
  const rules=new Map([['com.test.two','185,100,1,1']]);
  const bridge=async (cmd,pkg,old,v,...rest)=>{
    if (cmd==='fas_rule_get') { calls.push([cmd,pkg]); return pkg+'='+(rules.get(pkg)||'default')+'\n'; }
    if (cmd==='fas_rule_set') {
      calls.push([cmd,pkg,old,v]);
      if ((rules.get(pkg)||'default')!==old) throw Error('E/CONFLICT');
      if (v==='default') rules.delete(pkg); else rules.set(pkg,v);
      return 'OK '+pkg+'='+v+'\n';
    }
    return mock(cmd,...[pkg,old,v,...rest].filter(x=>x!==undefined));
  };
  t.setApi(bridge); t.openAdv('fas'); await tick();
  const button=(pkg='com.test.one')=>all().find(n=>n.getAttribute('data-rule')===pkg);
  const walk=n=>[n,...n.children.flatMap(walk)];
  const field=name=>walk(s.document.body).find(n=>n.id==='fasRule'+name);
  const fill=(name,v)=>{const input=field(name);input.value=String(v);input.listeners.input[0]();};
  return {...e,bridge,rules,button,field,fill};
}
test('FAS v4 按需读写专属双目标，保存与恢复全局不改变参与状态或六项草稿',async()=>{
  const {t,button,calls,field,fill,find,game,rules,change,writes}=await ruleContext();
  assert.deepEqual(calls,[['fas_games']]);find('fasTuneToggle').onclick();find('fasPick185').onclick();
  await button().onclick();assert.match(field('Info').textContent,/继承全局/);assert(field('Reset').disabled);
  for (const [a,l] of [[14,5],[241,5],[60,61],[60,4],['015',5],[15,'5.0'],['',5]]) {
    fill('Avg',a);fill('Low',l);assert(field('Save').disabled);field('Save').onclick();
  }
  for (const [a,l] of [[15,5],[240,240],[165,90]]) {fill('Avg',a);fill('Low',l);assert(!field('Save').disabled);}
  assert(field('Gear').disabled);change(field('Dynamic'),true);change(field('Gear'),true);change(field('Dynamic'),false);
  assert(field('Gear').disabled && !field('Gear').checked);change(field('Dynamic'),true);change(field('Gear'),true);
  const save=field('Save'), result=save.onclick();save.onclick();assert(save.disabled && game('com.test.one').disabled && find('fasTuneSave').disabled);
  await result;await tick();assert(!field('Save'));assert.equal(rules.get('com.test.one'),'165,90,1,1');
  assert.deepEqual(calls.filter(([c])=>c==='fas_rule_set'),[['fas_rule_set','com.test.one','default','165,90,1,1']]);
  await button('com.test.two').onclick();assert.match(field('Msg').textContent,/已排除/);assert.equal(field('Avg').value,'185');
  assert(field('Gear').checked && field('Save').disabled);await field('Reset').onclick();await tick();
  assert(!rules.has('com.test.two') && !game('com.test.two').checked);assert.equal(rules.get('com.test.one'),'165,90,1,1');
  assert.equal(t.store.conf.FAS_ENABLED,'0');assert.equal(find('fasTarget').value,'185');assert.equal(writes().length,0);
  await find('fasTuneSave').onclick();assert.equal(writes()[0].length,7);
});
test('FAS 专属面板智能只读，观察不授权，能力降级与旧弹窗不写入',async()=>{
  const {t,button,field,rules,calls}=await ruleContext();
  t.store.conf.FAS_OBSERVE='1';await button().onclick();assert.match(field('Msg').textContent,/仅观察/);
  const old=field('Save');t.store.status.strat='1';t.renderModeStatus();assert(old.disabled && field('Avg').disabled);old.onclick();
  t.store.status.strat='0';t.renderModeStatus();assert(!old.disabled);
  t.store.status.fas_tune_api='3';t.renderModeStatus();assert(!field('Save') && button().hidden);old.onclick();button().onclick();
  assert.equal(rules.size,1);assert.deepEqual(calls,[['fas_games'],['fas_rule_get','com.test.one']]);
});
test('FAS 专属写入必须回执与回读都一致，错包、冲突、超时仅补读且不重发',async()=>{
  for (const fault of ['回执','错包','超时','冲突','错值','缺失']) {
    const {t,button,field,bridge,get,rules}=await ruleContext();await button().onclick();let reads=0,writes=0;
    t.setApi(async (cmd,...a)=>{
      if(cmd==='fas_rule_set') {
        writes++;if(fault==='冲突') rules.set(a[0],'120,80,0,0');
        const ack=await bridge(cmd,...a); if(fault==='超时') throw Error('timeout');
        return fault==='回执'?'OK com.test.two='+a[2]:ack;
      }
      if(cmd==='fas_rule_get') {reads++;if(fault==='缺失') throw Error('timeout');if(fault==='错包') return 'com.test.two=59,48,0,0';if(fault==='错值') return a[0]+'=default';}
      return bridge(cmd,...a);
    });
    await field('Save').onclick(); assert.match(field('Msg').textContent,/未确认/);assert(field('Save').disabled);field('Save').onclick();
    assert.equal(reads,1);assert.equal(writes,1);assert.equal(get('toast').children.length,0);
  }
});
test('FAS 专属读取拒绝非法快照，关闭后迟到的数据不能污染另一款游戏',async()=>{
  const {t,s,button,field,bridge}=await ruleContext();let resolve;
  for (const bad of ['com.test.two=default','com.test.one=60,55,0,1','com.test.one=default\ncom.test.one=default','com.test.one=060,45,0,0']) {
    t.setApi(async()=>bad);await button().onclick();assert(field('Save').disabled);assert.match(field('Msg').textContent,/读取失败/);s.sfBack();
  }
  t.setApi(()=>new Promise(r=>{resolve=r;}));const late=button().onclick();s.sfBack();t.setApi(bridge);
  await button('com.test.two').onclick();resolve('com.test.one=default');await late;assert.equal(field('Avg').value,'185');
  t.setApi((cmd,...a)=>cmd==='fas_rule_set'?new Promise(r=>{resolve=r;}):bridge(cmd,...a));
  const writing=field('Reset').onclick();s.sfBack();t.go('tune');resolve('OK com.test.two=default');await writing;
  assert(!field('Save'));assert.equal(t.route.tab,'tune');
});
test('FAS v4 非规则帧档须完整专属目标及上限回读，换挡不冒充实际帧档',async()=>{
  const {t,find}=await ruleContext();const s=t.store.status;t.store.conf.FAS_ENABLED='1';
  Object.assign(s,{fas_mode:'1',fas_state:'trial',fas_reason:'dynamic',fas_effective:'1',fas_exclusive:'1',fas_frames:'127',
    cpucur_4:'2390000',fas_fps:'0',fas_avg:'165.4',fas_low:'100.8',fas_policy:'policy4',fas_base:'2500000',fas_target:'2390000',fas_actual:'2390000',
    fas_profile:'2',fas_requested:'185',fas_goal:'165',fas_goal_low:'90',fas_changes:'1',cpu_cap0:'1,2390000,2390000,2390000,fas,0,3000000'});
  t.renderModeStatus();assert.match(t.stateInfo(s).t,/FAS 调频中/);assert.match(find('fasDetail').textContent,/专属均帧 185.*本局目标 165.*换挡 1 次.*平均 165.4/);
  assert.doesNotMatch(find('fasDetail').textContent,/帧档|验证后保持/);
  for (const change of [{fas_goal:'190'},{fas_goal_low:'170'},{fas_changes:'0'},{fas_profile:'1'},{fas_fps:'bad'},{fas_tune_api:'3'},{cpucur_4:'2300000'}])
    assert.doesNotMatch(t.stateInfo({...s,...change}).t,/FAS 调频中/);
  Object.assign(s,{fas_state:'observe',fas_reason:'observe',fas_effective:'0',fas_exclusive:'0',fas_policy:'-',fas_base:'0',fas_target:'0',fas_actual:'0'});
  delete s.cpu_cap0;t.renderModeStatus();assert.equal(find('fasState').textContent,'仅观察');assert.doesNotMatch(find('fasDetail').textContent,/本局目标/);
});

test('FAS 高级调节需独立端、双能力和合法完整五键，旧一键开关不受影响', async () => {
  const {t,find,calls} = fasTuneContext();
  const c=t.store.conf, s=t.store.status;
  delete s.fas_tune_api; t.openAdv('fas'); await tick();
  function hidden() {
    t.renderAll(); assert(find('fasTune').hidden && !find('fasTuneToggle'));
    assert(!find('fasEnabled').disabled);
  }
  hidden();
  for (const cap of ['0','01','1','02',2]) { s.fas_tune_api=cap; hidden(); }
  s.fas_tune_api='2';
  for (const [k,bad] of Object.entries({FAS_MARGIN_60_X10:'31', FAS_TARGET_PM:'-51', FAS_CORRECT:'2', FAS_LOW_FPS:'4', FAS_OBSERVE:'2'})) {
    delete c[k]; hidden();
    for (const v of [bad,'','-0','01','+1','0.5',' 1','1e1',Number(fasRecommended[k])]) { c[k]=v; hidden(); }
    c[k]=fasRecommended[k];
  }
  assert.deepEqual(calls,[['fas_games']]);
  s.fas_api='1'; t.renderAll(); assert(find('fasTune').hidden && find('fasEnabled').disabled);
  const manager=fasTuneContext(null); manager.t.openAdv('fas');
  assert(!manager.find('fasTuneToggle')); assert.deepEqual(manager.calls,[]);
});

test('FAS 智能模式仅可查看高级调节，策略或状态任意一端限制均不可写', async () => {
  const {t,find,all,change,calls,slide} = fasTuneContext();
  t.store.conf.STRATEGY='smart'; t.openAdv('fas'); await tick(); find('fasTuneToggle').onclick();
  for (const strat of ['0','1']) {
    t.store.status.strat=strat; t.renderModeStatus();
    assert(all().filter(n=>n.tagName==='INPUT').every(n=>n.disabled));
    for (const btn of ['fasMarginPlus','fasTrimMinus','fasTuneReset','fasTuneSave']) {
      assert(find(btn).disabled); find(btn).onclick();
    }
    slide('fasTrim',5); change(find('fasCorrect'),false);
    assert.match(find('fasTuneMsg').textContent,/只读/);
    t.store.conf.STRATEGY='cap';
  }
  t.store.status.strat='0'; t.renderModeStatus();
  assert.equal(find('fasTrim').value,'0'); assert(find('fasCorrect').checked && !find('fasCorrect').disabled);
  assert.deepEqual(calls,[['fas_games']]);
});

test('FAS 高级调节默认不生成表单，展开后可精调并实时换算各档保护线及上下限', async () => {
  const {t,find,all,slide,text,writes,game} = fasTuneContext();
  t.openAdv('fas'); await tick();
  const toggle=find('fasTuneToggle'), panel=find('fasTunePanel');
  assert(all().indexOf(find('fasEnabled')) < all().indexOf(toggle) && all().indexOf(toggle) < all().indexOf(find('fasGames')));
  assert(panel.hidden && !panel.children.length && toggle.getAttribute('aria-expanded')==='false');
  assert.deepEqual(all().filter(n=>n.tagName==='INPUT').map(n=>n.type),Array(3).fill('checkbox'));
  assert.doesNotMatch(text(),/保存|保护线|1% Low|帧率目标/);
  toggle.onclick(); assert(!panel.hidden && toggle.getAttribute('aria-expanded')==='true');
  assert(!find('fasEnabled').checked && !game('com.test.one').disabled && find('fasTuneSave').disabled);
  assert.match(text(),/帧率余量.*目标帧率微调.*并非锁帧.*实时修正.*严重掉帧保护.*1% Low 目标.*非整数节拍.*仅观察.*恢复推荐值/s);
  assert.deepEqual(all().filter(n=>n.type==='range').map(n=>[n.id,+n.min,+n.max,+n.step]),
    [['fasMargin',0,30,1],['fasTrim',-50,10,1],['fasLow',0,240,1]]);
  const check=(a,b,limit) => {
    assert.equal(find('fasLine60').textContent,`60 帧档 → ${a} FPS`);
    assert.equal(find('fasLine120').textContent,`120 帧档 → ${b} FPS`);
    if (limit) assert.match(find('fasTuneLimit').textContent,limit); else assert(find('fasTuneLimit').hidden);
  };
  check('59.000','118.000'); assert.equal(find('fasLine90').textContent,'90 帧档 → 88.500 FPS');
  find('fasMarginPlus').onclick(); find('fasTrimPlus').onclick();
  assert.equal(find('fasMarginValue').textContent,'1.1 FPS'); assert.equal(find('fasTrimValue').textContent,'+1‰');
  check('58.960','117.920');
  slide('fasMargin',30); slide('fasTrim',-50); check('57.000','114.000',/95% 下限/);
  assert(find('fasMarginPlus').disabled && find('fasTrimMinus').disabled);
  slide('fasMargin',0); slide('fasTrim',10); check('60.000','120.000',/原帧档上限/);
  assert.equal(find('fasMarginValue').textContent,'0.0 FPS');
  slide('fasLow',2); assert.equal(find('fasLowValue').textContent,'自动');
  slide('fasLow',4); assert.equal(find('fasLowValue').textContent,'5 FPS');
  find('fasLowMinus').onclick(); assert.equal(find('fasLow').value,'0');
  slide('fasLow',91); check('60.000','120.000',/60、90 帧档不会试降/);
  find('fasTuneDiscard').onclick(); check('59.000','118.000');
  assert.deepEqual(writes(),[]);
});

test('FAS 关闭也能预调，轮询、开关、刷新和重扫不重置展开状态或覆盖草稿', async () => {
  const {t,s,get,find,slide,game,change,writes,config} = fasTuneContext();
  await t.refreshConf(); t.openAdv('fas'); await tick();
  const btn=find('fasTuneToggle'); btn.onclick();
  const input=find('fasMargin'), save=find('fasTuneSave');
  t.stageSliders({GPU_PCT:45});
  slide('fasMargin',7); find('fasTrimMinus').onclick(); change(find('fasCorrect'),false);
  slide('fasLow',88); config.FAS_OBSERVE='1';
  assert(!save.disabled && !find('fasEnabled').disabled && !game('com.test.one').disabled);
  assert(s.__sfAction('refresh')); await tick(); await find('fasRescan').onclick(); t.pollStatus(); await tick();
  assert.equal(input,find('fasMargin')); assert.equal(input.value,'7'); assert(find('fasObserve').checked);
  assert(!find('fasTunePanel').hidden && !find('fasCorrect').checked);
  btn.onclick(); assert(find('fasTunePanel').hidden); assert.equal(find('fasTuneState').textContent,'未保存');
  change(game('com.test.one'),false); await tick(); change(find('fasEnabled'),true); await tick();
  btn.onclick(); assert.equal(input.value,'7'); assert.equal(find('fasTrim').value,'-1');
  assert.equal(find('fasLowValue').textContent,'88 FPS'); assert.match(find('fasTuneLimit').textContent,/仅观察/);
  t.go('tune'); t.openAdv('fas'); await tick();
  assert(!find('fasMargin')); save.onclick(); assert.deepEqual(writes(),[['conf_set_many','FAS_ENABLED=1']]);
  find('fasTuneToggle').onclick(); assert.equal(find('fasMargin').value,'7');
  find('fasTuneDiscard').onclick(); assert.equal(find('fasMargin').value,'10');
  assert(find('fasObserve').checked && find('fasCorrect').checked); assert(!game('com.test.one').checked);
  assert(!get('draftBar').hidden); assert.equal(config.GPU_PCT,'60');
});

test('FAS 保存和恢复各只提交五键并读回，不写总开关、游戏或其他页面滑杆', async () => {
  const {t,find,slide,game,change,writes,calls,config,db,get} = fasTuneContext();
  await t.refreshConf(); t.openAdv('fas'); await tick(); find('fasTuneToggle').onclick();
  t.stageSliders({GPU_PCT:45});
  slide('fasMargin',9); slide('fasTrim',-5); change(find('fasCorrect'),false);
  slide('fasLow',75); change(find('fasObserve'),true);
  const save=find('fasTuneSave'); assert(!save.disabled); assert.deepEqual(writes(),[]);
  const work=save.onclick();
  assert(save.disabled && find('fasTuneReset').disabled && find('fasEnabled').disabled && game('com.test.one').disabled);
  save.onclick(); find('fasTuneReset').onclick(); change(find('fasEnabled'),true); change(game('com.test.one'),false);
  assert.equal(t.store.conf.FAS_MARGIN_60_X10,'10');
  await work; await tick();
  const batch = ['conf_set_many','FAS_MARGIN_60_X10=9','FAS_TARGET_PM=-5','FAS_CORRECT=0','FAS_LOW_FPS=75','FAS_OBSERVE=1'];
  assert.deepEqual(calls.slice(2,4),[batch,['conf_get']]); assert.deepEqual(writes(),[batch]);
  assert.match(get('toast').children.at(-1).textContent,/高级调节已保存/);
  assert(!game('com.test.one').disabled && !find('fasEnabled').disabled && save.disabled);
  find('fasTuneReset').onclick(); assert.deepEqual(writes(),[batch]);
  assert(!save.disabled && find('fasCorrect').checked && !find('fasObserve').checked);
  await save.onclick(); assert.deepEqual(writes(),[batch,['conf_set_many',...confLines(fasRecommended)]]);
  assert.deepEqual(config,{STRATEGY:'cap',FAS_ENABLED:'0',THREAD_ALLOC_GAME:'1',GPU_PCT:'60',...fasRecommended});
  assert.equal(db.games,'com.test.one=1\r\ncom.test.two=0\n'); assert(!calls.some(([cmd])=>cmd==='fas_game'));
  assert(!get('draftBar').hidden && !get('draftSave').disabled);
  await t.saveSliders(); assert.deepEqual(writes().at(-1),['conf_set_many','GPU_PCT=45']);
});

test('FAS 本地预览可保存与恢复高级参数，始终保留游戏选择且不触及设备', async () => {
  const {t,find,calls,icons,visits,change,game} = fasContext({isDemo:()=>true,execAsync(){throw Error('意外访问');}});
  t.go('tune'); t.boot(); t.openAdv('fas'); await tick();
  change(game('com.netease.party'),false); await tick();
  find('fasTuneToggle').onclick(); find('fasLowPlus').onclick(); change(find('fasCorrect'),false);
  await find('fasTuneSave').onclick(); assert.equal(t.store.conf.FAS_LOW_FPS,'5');
  t.go('tune'); t.openAdv('fas'); await tick(); find('fasTuneToggle').onclick();
  assert.equal(find('fasLow').value,'5'); assert(!find('fasCorrect').checked);
  find('fasTuneReset').onclick(); await find('fasTuneSave').onclick();
  assert.equal(t.store.conf.FAS_CORRECT,'1'); assert.equal(t.store.conf.FAS_LOW_FPS,'0');
  assert(!find('fasEnabled').checked && !game('com.netease.party').checked);
  assert.deepEqual([...calls,...icons,...visits],[]);
});

test('FAS 五键任一回读错误、缺失或拒绝不误报，保留草稿并可手动重试', async () => {
  for (const failure of ['拒绝','缺项',...Object.keys(fasRecommended)]) {
    const {t,find,get,mock,config,slide,game} = fasTuneContext();
    await t.refreshConf(); t.openAdv('fas'); await tick(); find('fasTuneToggle').onclick();
    slide('fasMargin',8); let attempts=0;
    t.setApi(async (cmd,...args)=>{
      if (cmd==='conf_set_many') {
        attempts++; if (failure==='拒绝') throw Error('E/WRITE');
        return 'OK 5';
      }
      if (cmd==='conf_get' && failure!=='拒绝') {
        const snap={...config,FAS_MARGIN_60_X10:'8'};
        if (failure==='缺项') delete snap.FAS_TARGET_PM;
        else snap[failure]=({FAS_MARGIN_60_X10:'7',FAS_TARGET_PM:'1',FAS_CORRECT:'0',FAS_LOW_FPS:'81',FAS_OBSERVE:'1'})[failure];
        return confLines(snap).join('\n');
      }
      return mock(cmd,...args);
    });
    await find('fasTuneSave').onclick();
    assert.equal(attempts,1); assert.match(get('toast').children.at(-1).textContent,/回读不一致|写入失败/);
    assert(!game('com.test.one').disabled && !find('fasEnabled').disabled);
    if (failure==='缺项') {
      assert(find('fasTune').hidden); find('fasTuneSave').onclick(); assert.equal(attempts,1);
    }
    t.setApi(mock); await t.refreshConf(); t.renderAll();
    assert.equal(find('fasMargin').value,'8'); assert(!find('fasTuneSave').disabled);
    await find('fasTuneSave').onclick(); assert.equal(config.FAS_MARGIN_60_X10,'8');
  }
});

test('FAS 高级保存超时或读回失败，仅用 conf_sync 对账，未确认前禁止其他写入和重发', async () => {
  for (const fail of ['conf_set_many','conf_get']) {
    const {t,find,mock,get,game,calls} = fasTuneContext();
    await t.refreshConf(); t.openAdv('fas'); await tick(); find('fasTuneToggle').onclick();
    find('fasTrimMinus').onclick(); let attempts=0;
    t.setApi(async (cmd,...args)=>{
      if (cmd==='conf_set_many') attempts++;
      if (cmd===fail) throw Error('调用超时');
      return mock(cmd,...args);
    });
    await find('fasTuneSave').onclick();
    assert(t.uncertain && find('fasTuneSave').disabled && find('fasTrim').disabled);
    assert(game('com.test.one').disabled && find('fasEnabled').disabled);
    assert.match(find('fasTuneState').textContent,/待确认/);
    assert.doesNotMatch(get('toast').children.at(-1).textContent,/成功|已保存/);
    find('fasTuneSave').onclick(); await t.reconcileUncertain(); await tick();
    assert.equal(attempts,1); assert.equal(t.uncertain,null);
    assert.equal(calls.filter(([cmd])=>cmd==='conf_sync').length,1);
    assert.equal(find('fasTrim').value,'-1'); assert.equal(find('fasTuneSave').disabled,fail==='conf_get');
    assert.equal(t.store.conf.FAS_TARGET_PM,fail==='conf_get'?'-1':'0');
    assert(!find('fasEnabled').disabled && !game('com.test.one').disabled);
  }
});

test('FAS 保存跨路由迟到不重画或弹提示；与旧队列、按包开关双向互斥', async () => {
  const {t,get,s,find,mock,game,change,writes,config} = fasTuneContext();
  await t.refreshConf(); t.openAdv('fas'); await tick(); find('fasTuneToggle').onclick();
  const save=find('fasTuneSave'); find('fasMarginMinus').onclick();
  t.commit({GPU_PCT:45}); save.onclick(); assert.deepEqual(writes(),[]);
  await t.flush(); assert.deepEqual(writes(),[['conf_set_many','GPU_PCT=45']]);
  change(game('com.test.one'),false); assert(save.disabled); save.onclick(); await tick();
  assert.equal(writes().length,1); assert(!save.disabled);
  let done;
  t.setApi((cmd,...args)=>cmd==='conf_get'?new Promise(resolve=>{done=resolve;}):mock(cmd,...args));
  const work=save.onclick(); await tick(); assert(save.disabled && game('com.test.one').disabled);
  assert(s.sfBack()); t.openAdv('threads'); const card=find('threadCard'), last=get('toast').children.at(-1);
  done(confLines(config).join('\n')); await work;
  assert.equal(find('threadCard'),card); assert.equal(t.route.adv,'threads'); assert.equal(get('toast').children.at(-1),last);
  t.setApi(mock); t.openAdv('fas'); await tick(); find('fasTuneToggle').onclick();
  assert.equal(find('fasMargin').value,'9'); assert(find('fasTuneSave').disabled);
  assert(!game('com.test.one').checked); assert.equal(writes().length,2);
});

test('FAS 原生名称、图标失效时补读并替换，不访问外部地址', async () => {
  const {t,all,text,calls,timers} = fasContext({apps(){throw Error('无权限');},iconOf(){return 'https://invalid.invalid/x';}});
  t.openAdv('fas'); await tick();
  assert.match(text(),/备用one.*备用two/); assert(!all().some(n=>n.tagName==='IMG' && n.src));
  for (const {f,ms} of [...timers.values()]) if (ms===30) f();
  await tick();
  assert.deepEqual(calls,[['fas_games'],['labels','com.test.one','com.test.two'],['icons','com.test.one','com.test.two']]);
});

test('FAS 预览使用原有三款游戏和彩色字徽，不读设备、排除重进可恢复', async () => {
  const {t,all,calls,find,change,game,icons,visits} = fasContext();
  t.go('tune'); t.boot(); t.openAdv('fas'); await tick();
  assert.deepEqual(all().filter(n=>n.classList.contains('fas-stamp')).map(n=>n.firstChild.textContent),['王','原','蛋']);
  change(find('fasEnabled'),true); await tick(); assert.equal(t.store.conf.FAS_ENABLED,'1');
  change(game('com.netease.party'),false); await tick();
  t.go('tune'); t.openAdv('fas'); await tick();
  assert.equal(find('fasCount').textContent,'共 3 款 · 2 款参与');
  assert(!game('com.netease.party').checked); change(game('com.netease.party'),true); await tick();
  assert(game('com.netease.party').checked); assert(find('fasEnabled').checked);
  assert.deepEqual([...calls,...icons,...visits],[]);
});

test('FAS 关闭时可排除、提前恢复；重扫、刷新或重进不复活，不改其他名单', async () => {
  const {t,s,calls,find,db,game,change} = fasContext();
  t.openAdv('fas'); await tick();
  const a=game('com.test.one'); assert(!a.disabled);
  change(a,false); assert(a.disabled && find('fasEnabled').disabled); await tick();
  assert(!a.checked); assert.equal(find('fasCount').textContent,'共 2 款 · 0 款参与');
  await find('fasRescan').onclick(); assert.equal(a,game('com.test.one')); assert(!a.checked);
  assert(s.__sfAction('refresh')); await tick(); assert(!a.checked);
  t.go('tune'); t.openAdv('fas'); await tick();
  assert(!game('com.test.one').checked); change(a,true); await tick(); assert(!game('com.test.one').checked);
  change(game('com.test.two'),true); await tick();
  assert(game('com.test.two').checked && !game('com.test.one').checked);
  assert.equal(t.store.conf.FAS_ENABLED,'0'); assert.equal(db.enabled,'0');
  assert.deepEqual(calls.filter(([cmd])=>!['status','conf_get','preset_get'].includes(cmd)),[
    ['fas_games'],['fas_game','com.test.one','0'],['fas_games'],['fas_games'],['fas_games'],['fas_games'],
    ['fas_game','com.test.two','1'],['fas_games']]);
});

test('FAS 零款游戏可前往原应用页，不主动写入游戏场景', async () => {
  const {t,db,calls,find,all,text} = fasContext(); db.games='';
  t.openAdv('fas'); await tick();
  assert.match(text(),/共 0 款 · 0 款参与.*没有检测到游戏/);
  assert.equal(all().filter(n=>n.tagName==='INPUT').length,1);
  assert(!find('fasEnabled').disabled && find('fasLast').hidden);
  t.setAppTab('doze'); find('fasApps').onclick(); await tick();
  assert.equal(t.route.tab,'apps'); assert(calls.some(([cmd])=>cmd==='apps_list'));
  assert(!calls.some(([cmd])=>/set|^fas_game$/.test(cmd)));
});

test('FAS 严格按完整包名和二态校验，异常不部分放行，重扫可恢复且不限 32 款', async () => {
  const {t,calls,find,db,game,change} = fasContext();
  const max='a.'+'b'.repeat(158);
  t.openAdv('fas'); await tick();
  for (const invalid of ['bad=0','bad..key=1','app._x=1','app.7x=1','app.ok;=1',max+'x=0','app.ok=2',
      'app.ok=01','app.ok=1,0','app.ok','com.test.one=0','OK app.test=1']) {
    db.games='com.test.one=1\n'+invalid;
    await find('fasRescan').onclick();
    assert.match(find('fasNote').textContent,/格式异常/);
    assert(game('com.test.one').disabled); change(game('com.test.one'),false);
  }
  db.games=[max+'=1',...Array.from({length:33},(_,i)=>'com.test.game'+i+'=0')].join('\n');
  await find('fasRescan').onclick(); assert(!game(max).disabled);
  assert.equal(find('fasCount').textContent,'共 34 款 · 1 款参与');
  assert(!game('com.test.one')); assert(!calls.some(([cmd])=>cmd==='fas_game'));
});

test('FAS 总开关即写即回读；回读不一致撤销，成功不修改其他键', async () => {
  const {t,calls,api,find,change,get} = fasContext();
  t.openAdv('fas'); await tick();
  const main=find('fasEnabled');
  change(main,true); assert(main.disabled && !main.checked); await tick();
  assert.deepEqual(calls.slice(1),[['conf_set_many','FAS_ENABLED=1'],['conf_get'],['status']]);
  assert(main.checked); assert.equal(t.store.conf.FAS_ENABLED,'1'); assert.equal(t.store.conf.THREAD_ALLOC_GAME,'1');
  let attempts=0;
  t.setApi(async (cmd,...args)=>{ if(cmd==='conf_set_many'){ attempts++; return 'OK'; } return api(cmd,...args); });
  change(main,false); await tick();
  assert.equal(attempts,1); assert(main.checked && !main.disabled);
  assert.equal(t.store.conf.FAS_ENABLED,'1'); assert.match(get('toast').children.at(-1).textContent,/回读不一致/);
  t.setApi(api); change(main,false); await tick();
  assert.deepEqual(calls.slice(-3),[['conf_set_many','FAS_ENABLED=0'],['conf_get'],['status']]);
  assert(!main.checked);
});

test('FAS 总开关提交超时或读取失败：不重发、不抢先显示成功、不重绘新路由', async () => {
  for(const fail of ['conf_set_many','conf_get']) {
    const {t,api,find,change,game,calls,get} = fasContext();
    await t.refreshConf(); t.openAdv('fas'); await tick();
    let attempts=0;
    t.setApi(async (cmd,...args)=>{
      if (cmd==='conf_set_many') attempts++;
      if (cmd===fail) throw Error('调用超时'); return api(cmd,...args);
    });
    const main=find('fasEnabled'); change(main,true); await tick();
    assert(t.uncertain); assert(main.disabled && !main.checked); assert(game('com.test.one').disabled);
    assert.match(find('fasState').textContent,/待确认/);
    assert.doesNotMatch(get('toast').children.at(-1).textContent,/成功|已保存/);
    t.openAdv('threads'); const card=find('threadCard');
    await t.reconcileUncertain(); await tick();
    assert.equal(t.route.adv,'threads'); assert.equal(find('threadCard'),card);
    assert.equal(attempts,1); assert.equal(t.uncertain,null);
    assert.equal(calls.filter(([cmd])=>cmd==='conf_sync').length,1);
    t.openAdv('fas'); await tick(); assert.equal(find('fasEnabled').checked,fail==='conf_get');
  }
});

test('FAS 按包写入必须精确回执且读回一致，错包、漏包、拒绝或超时均不误报', async () => {
  for (const fail of ['错包','错值','无值','回读不一致','漏包','拒绝','调用超时','读回失败']) {
    const {t,get,api,db,find,change,game} = fasContext();
    t.openAdv('fas'); await tick(); let attempts=0, reads=0;
    t.setApi(async (cmd,...args)=>{
      if (cmd==='fas_game') {
        attempts++;
        if (fail==='拒绝' || fail==='调用超时') throw Error(fail);
        return ({错包:'OK com.test.two=0',错值:'OK com.test.one=1',无值:'OK'})[fail] || 'OK com.test.one=0';
      }
      if (cmd==='fas_games') {
        reads++;
        if (fail==='读回失败') throw Error('读取超时');
        if (fail==='漏包') return 'com.test.two=0';
        if (['错包','错值','无值'].includes(fail)) return 'com.test.one=0\ncom.test.two=0';
      }
      return api(cmd,...args);
    });
    change(game('com.test.one'),false); await tick();
    assert.equal(attempts,1); assert.equal(reads,1);
    const note=find('fasNote').textContent; assert.match(note,/未确认/);
    if (['错包','错值','无值'].includes(fail)) assert.match(note,/未收到匹配/);
    if (fail==='回读不一致') assert.match(note,/回读不一致/);
    if (fail==='漏包') assert(!game('com.test.one'));
    if (fail==='读回失败') assert(game('com.test.one').disabled);
    if (['拒绝','调用超时','回读不一致'].includes(fail)) assert(game('com.test.one').checked);
    assert.deepEqual(get('toast').children,[]); assert.equal(db.enabled,'0');
    t.setApi(api); await find('fasRescan').onclick();
    assert(!game('com.test.one').disabled && find('fasNote').hidden);
  }
});

test('FAS 迟到的扫描或写入不覆盖新路由；写入中重进等独立快照', async () => {
  for (const tab of ['threads','fas']) {
    const {t,find,api,db,game,change,get} = fasContext(); let late,ack;
    t.setApi((cmd,...args)=>cmd==='fas_games'?new Promise(resolve=>{late=resolve;}):api(cmd,...args));
    t.openAdv('fas'); t.go('tune'); t.setApi(api); t.openAdv('fas'); await tick();
    const a=game('com.test.one'); late('com.test.two=1'); t.pollStatus(); t.renderAll(); await tick();
    assert.equal(game('com.test.one'),a); assert(a.checked);
    t.setApi((cmd,...args)=>cmd==='fas_game'?new Promise(resolve=>{ack=resolve;}):api(cmd,...args));
    change(a,false); assert(a.disabled && a.checked); assert(find('fasRescan').disabled);
    t.go('tune'); t.openAdv(tab); const first=get('advBody').firstChild;
    if (tab==='fas') assert(!game('com.test.one'));
    db.games='com.test.one=0\ncom.test.two=0'; ack('OK com.test.one=0'); await tick();
    assert.equal(t.route.adv,tab); assert.equal(get('advBody').firstChild,first);
    if (tab==='fas') assert(!game('com.test.one').checked && !game('com.test.one').disabled);
    else assert(!find('fasGames'));
    assert.deepEqual(get('toast').children,[]);
  }
});

test('FAS 同页手动刷新只收最新快照，原页面的旧名称不能污染缓存', async () => {
  let labels='',late,oldNames;
  const {s,t,find,api,game,text} = fasContext({apps:()=>labels});
  t.setApi((cmd,...args)=>cmd==='labels' ? new Promise(resolve=>{oldNames=resolve;}) : api(cmd,...args));
  t.openAdv('fas'); await tick();
  t.go('tune'); labels='com.test.one\t新名字\ncom.test.two\t新游戏'; t.setApi(api);
  t.openAdv('fas'); await tick(); oldNames('com.test.one\t旧名字'); await tick();
  assert.equal(t.store.labels['com.test.one'],'新名字'); assert.match(text(),/新名字/);
  t.setApi((cmd,...args)=>cmd==='fas_games' ? new Promise(resolve=>{late=resolve;}) : api(cmd,...args));
  const first=find('fasRescan').onclick(); t.setApi(api);
  assert(s.__sfAction('refresh')); await tick();
  late('com.test.two=1'); await first;
  assert(game('com.test.one').checked && !game('com.test.two').checked);
});

test('FAS 当前和上次游戏按真实名称、自动帧档分开，独占才让位，单域回读后才报生效', async () => {
  const {t,get,find,text} = fasContext();
  t.store.conf.FAS_ENABLED='1'; const s=t.store.status;
  Object.assign(s,{fas_mode:'1',fas_state:'hold',fas_reason:'ok',fas_effective:'1',fas_exclusive:'1',fas_frames:'127',
    cpucur_4:'2390000',
    fas_fps:'60',fas_avg:'59.9',fas_low:'50.8',fas_policy:'policy4',fas_base:'2500000',fas_target:'2390000',fas_actual:'2390000',
    fas_last_pkg:'com.test.two',fas_last_fps:'90',fas_last_avg:'90.2',fas_last_low:'84.3',fas_last_frames:'77',fas_last_reason:'drop',fas_last_applied:'1',
    cpu_cap0:'1,2390000,2390000,2390000,fas,0,3000000',ta_scene:'game',ta_state:'active',ta_render:'1',ta_work:'0',ta_active:'1'});
  t.openAdv('fas'); await tick(); t.renderModeStatus();
  assert.match(t.stateInfo(s).t,/FAS 调频中/); assert.doesNotMatch(t.stateInfo(s).t,/交还/);
  assert.match(get('threadAllocStatus').textContent,/FAS.*暂停/); assert.equal(t.store.conf.THREAD_ALLOC_GAME,'1');
  t.renderCapReadback(s); assert.match(get('capReadbackRows').textContent,/FAS 调频中.*2390/);
  assert.match(find('fasDetail').textContent,/60 帧档.*59\.9.*线程分配暂停/);
  assert.match(find('fasLast').textContent,/上次游戏.*飞跃.*90 帧档.*90\.2.*曾调频.*掉帧/s);
  assert.doesNotMatch(text(),/policy4|2500|2390|仅观察|com\.test/);
  for (const change of [{fas_mode:'0'},{fas_api:'1'},{fas_exclusive:'0'},{fas_fps:'0'},{screen:'off'},
      {cpucur_4:undefined},
      {fas_fps:'241'},{fas_policy:'policy-1'},{cpucur_4:'2400000'},{cpu_cap0:'1,2390000,2390000,2390000,fas,0'},
      {fas_actual:'2400000'},{fas_pending:'1'},{handoff_pending:'1'},{fas_base:'2390000'},{fas_effective:'0'},
      {cpu_cap0:'1,2390000,2390000,2490000,fas,0,3000000'},{cpu_cap1:s.cpu_cap0}]) {
    assert.doesNotMatch(t.stateInfo({...s,...change}).t,/FAS 调频中/);
  }
  s.fas_pending='1'; t.renderModeStatus(); assert.match(t.stateInfo(s).t,/等待恢复/);
  assert.match(find('fasState').textContent,/恢复/); assert.doesNotMatch(text(),/59\.9/);
  Object.assign(s,{fas_pending:'0',fas_state:'blocked',fas_reason:'excluded',fas_effective:'0',fas_exclusive:'0'});
  delete s.cpu_cap0; t.renderModeStatus(); assert.match(find('fasDetail').textContent,/本游戏已排除/);
  assert.match(get('threadAllocStatus').textContent,/已分配/); assert.match(t.stateInfo(s).t,/频率已交还/);
  Object.assign(s,{fas_state:'observe',fas_reason:'observe',fas_tune_api:'2',fas_policy:'-',fas_actual:'0',fas_target:'0',fas_base:'0'});
  t.renderModeStatus(); assert.equal(find('fasState').textContent,'仅观察');
  assert.match(find('fasDetail').textContent,/1% Low 50\.8 FPS.*不写频率/);
  assert.doesNotMatch(find('fasDetail').textContent,/线程分配暂停/); assert.match(get('threadAllocStatus').textContent,/已分配/);
  s.fas_exclusive='1'; t.renderModeStatus(); assert.equal(find('fasState').textContent,'等待守护确认'); s.fas_exclusive='0';
  Object.assign(s,{fas_state:'cooldown',fas_reason:'residency'}); t.renderModeStatus(); assert.match(find('fasDetail').textContent,/驻留/);
  Object.assign(s,{fas_state:'warmup',fas_reason:'learning',fas_fps:'0'});
  t.renderModeStatus(); assert.match(text(),/正在识别帧档/); assert.doesNotMatch(find('fasDetail').textContent,/0 帧档/);
  Object.assign(s,{fas_state:'blocked',fas_reason:'pressure',fas_exclusive:'1'});
  t.renderModeStatus(); assert.match(text(),/压力/); assert.match(get('threadAllocStatus').textContent,/FAS.*暂停/);
  assert.doesNotMatch(text(),/未确认窗口控制条件/);
  Object.assign(s,{fas_state:'trial',fas_effective:'1',fas_actual:'2400000'});
  t.renderModeStatus(); assert.doesNotMatch(t.stateInfo(s).t,/FAS 调频中/);
  s.alive='0'; t.renderModeStatus(); assert.doesNotMatch(text(),/59\.9|90\.2|调频生效/);
  assert(find('fasLast').hidden);
});

test('线程分配按守护回读展示，旧数据、让位、权限与恢复状态不冒充成功', () => {
  const {t,get} = context();
  t.store.conf = {STRATEGY:'cap', THREAD_ALLOC:'1'};
  function status(values) {
    t.store.status = {alive:'1',screen:'on',state:'normal', ...values};
    t.renderModeStatus();
    return get('threadAllocStatus').textContent;
  }
  assert.match(status({}), /等待守护确认/);
  const active = {ta_state:'active',ta_active:'3',ta_maint:'1',ta_io:'2'};
  assert.match(status(active), /已分配.*维护 1.*读写 2/);
  assert.match(status({...active,ta_state:'partial'}), /部分生效/);
  assert.match(status({...active,alive:'0'}), /未运行/);
  assert.match(status({...active,screen:'off'}), /熄屏/);
  assert.match(status({...active,state:'game'}), /交还系统/);
  assert.match(status({ta_state:'yield'}), /保留系统/);
  assert.match(status({ta_state:'denied'}), /未允许/);
  assert.match(status({ta_state:'topology'}), /没有可安全/);
  t.store.conf.THREAD_ALLOC = '0';
  assert.match(status({...active,ta_pending:'2'}), /确认恢复：2/);
  assert.match(status(active), /等待守护撤回/);
});

test('名单游戏独立统计，场景不符、计数不全、扫码与恢复中都不能显示已分配', () => {
  const {t,get} = context();
  t.store.conf={STRATEGY:'cap',THREAD_ALLOC:'0',THREAD_ALLOC_GAME:'1'};
  function report(extra) {
    t.store.status = {alive:'1',screen:'on',state:'game',reason:'game',ta_scene:'game',ta_state:'active',
      ta_render:'1',ta_work:'2',ta_active:'3', ...extra};
    t.renderModeStatus(); return get('threadAllocStatus').textContent;
  }
  assert.match(report({handoff_pending:'0'}), /已分配.*图形 1.*工作 2/);
  assert.match(t.stateInfo(t.store.status).t, /频率已交还，线程分配中/);
  assert.match(report({ta_work:'0'}), /等待守护确认/);
  assert.match(report({ta_scene:'daily'}), /等待守护确认/);
  assert.match(report({ta_state:'wait',ta_why:'multi_app',ta_active:0}), /多个应用/);
  assert.match(report({ta_state:'wait',ta_why:'need_window',ta_active:0}), /窗口/);
  assert.match(report({handoff_pending:'1'}), /交还限频/);
  assert.match(report({ta_pending:'1'}), /确认恢复/);
  for (const reason of ['camera','boot','app','screen']) assert.match(report({reason}), /已交还系统/);
  assert.match(report({state:'normal',ta_state:'off',ta_active:'0'}), /日常应用未开启/);
});

test('GPU Boost reports the driver, absence, write failures and system handback separately', () => {
  const {t} = context();
  t.store.conf = {GPU_BOOST_OFF: '1', STRATEGY: 'cap'};
  for (const [gbo, src, label] of [
    ['active', 'ged', '已禁止（天玑）'], ['active', 'kgsl', '已禁止（高通）'],
    ['active', undefined, '已禁止'], ['unsupported', 'none', '内核未提供可用的 Boost 或下限节点'],
    ['floor', 'devfreq', '已抑制抬频（Devfreq下限）'], ['floor', 'ged', '已抑制抬频（天玑下限）'],
    ['partial', 'kgsl', '部分生效'], ['no-table', 'ged', '找到下限节点，但缺少有效频表'],
    ['inaccessible', 'kgsl', '无法访问 GPU 控制节点'], ['incompatible', 'ged', 'GPU 节点数值不兼容'],
    ['ineffective', 'ged', 'GPU 控制写入未生效'], ['external', 'kgsl', '系统已改回，暂时让位'],
    ['paused', 'none', '已暂时交回系统'], ['restore-pending', 'none', '等待还原']
  ]) {
    t.store.status = {alive: '1', gbo, gbo_src: src};
    assert.equal(t.boostStatus(), label);
  }
  t.store.status = {alive: '0', gbo: 'active', gbo_src: 'ged'};
  assert.equal(t.boostStatus(), '守护未运行');
  t.store.status.alive = '1';
  t.store.conf.STRATEGY = 'smart';
  assert.equal(t.boostStatus(), '仅固定封顶模式生效');
});

test('GPU 抬频开关、下限请求、实际时钟与已有上限分开显示',()=>{
  const {t,get}=context(); t.store.conf={GPU_BOOST_OFF:'1',STRATEGY:'cap'};
  const s=t.store.status={alive:'1',state:'normal',screen:'on',gbo:'active',gbo_src:'kgsl',
    gbo_detail:'dcvs,ok,0,0,bool,0;df,ok,0,160000000,hz,0',gbo_clock:'160000000,6',gpu_cap:'396000000,389000000,1100000000,1,0'};
  const text=()=>{t.renderModeStatus();const walk=n=>[n.textContent,...n.children.flatMap(walk)];return walk(get('gpuBoostStatus')).join(' ');};
  assert.match(text(),/上限已放宽.*无最低频请求.*160 MHz.*负载 6%.*上限回读 1100 MHz.*目标 389 MHz/);
  s.gpu_cap='396000000,389000000,342000000,1,0';s.gbo_clock='342000000,101';
  assert.match(text(),/保留系统更低/);assert.doesNotMatch(text(),/采样时钟|上限已放宽/);
  s.gpu_cap='396000000,389000000,389000000,1,1';assert.match(text(),/上限待核/);
  s.screen='off';assert.doesNotMatch(text(),/已确认|采样时钟|上限回读/);assert.equal(t.boostSummary(),'已交还');
});

test('GPU 概览简短、开关旁逐项展示读数；交权后不残留上轮数据', () => {
  const {t,s} = context();
  t.store.conf = {GPU_BOOST_OFF:'1',STRATEGY:'cap'};
  t.store.status = {alive:'1',state:'normal',gbo:'partial',gbo_src:'kgsl',gpu_cap:'396000000,389000000,389000000,1,0',
    gbo_detail:'dcvs,active,0,0,bool,0;min,external,12,13,level,15;df,active,160000000,160000000,hz,0'};
  assert.equal(t.boostSummary(), '部分生效');
  const rows = t.boostRows(t.store.status.gbo_detail);
  assert.equal(rows.length,3);
  assert.match(rows[0].text,/关.*确认/);
  assert.match(rows[1].text,/档 12.*目标 档 13.*系统已改回.*15 秒/);
  assert.match(rows[2].text,/160 MHz/);
  assert.equal(t.boostRows('min,ok,bad,1,hz,0;other,ok,0,0,bool,0').length,0);
  t.store.status.gbo_detail = 'dcvs,ok,0,0,bool,0;min,watch,12,13,level,5;df,ok,160000000,160000000,hz,0';
  assert.equal(t.boostSummary(),'已关 · 下限让位');
  assert.match(t.boostRows(t.store.status.gbo_detail)[1].text,/低载复核/);
  assert.match(t.boostRows('opp,backoff,10,47,opp,-1')[0].text,/档 10.*档 47.*退避.*本轮让位/);
  assert.match(t.boostRows('bot,table,300000,-1,khz,0')[0].text,/300 MHz.*无可靠频表/);
  t.renderModeStatus();
  const card = s.document.getElementById('gpuBoostStatus');
  assert.match(card.children.at(-1).textContent,/389 MHz/);
  t.store.status.gbo = 'paused'; t.store.status.state = 'game';
  t.renderModeStatus();
  assert.equal(card.children.length,1);
  assert.match(card.firstChild.textContent,/交回系统/);
  assert.equal(t.limiterStatus({alive:'1',lmwhy:'camera'},{}),'相机使用期间暂停');
});

test('Native bridge returns each callback and removes it on timeout', async () => {
  const callbacks = [];
  const { t, s, timers } = context({ SOC_APP_NATIVE: { execAsync: (cmd, id) => callbacks.push(id) } });
  const a = t.rawExec('one'), b = t.rawExec('two');
  s[`__sfcb_${callbacks[1]}`](JSON.stringify({ code: 0, stdout: 'two' }));
  s[`__sfcb_${callbacks[0]}`](JSON.stringify({ code: 7, stderr: 'E/BUSY' }));
  assert.equal((await a).errno, 7);
  assert.equal((await b).stdout, 'two');
  const pending = t.rawExec('slow');
  for (const { f, ms } of [...timers.values()]) if (ms === 12000) f();
  assert.equal((await pending).errno, -1);
  assert.equal(s[`__sfcb_${callbacks[2]}`], undefined);
});

test('Manager resolves only active modules, not pending update paths', async () => {
  const { t } = context({ kernelsu: { exec: cmd => {
    assert(!cmd.includes('/modules_update/'));
    return { code: 0, stdout: cmd.includes('/ap/modules/') ? 'ver=2.5\n' : '' };
  } } });
  assert.equal(await t.findRoot(), '/data/adb/ap/modules/soc_freqcap');
});

test('Native dispatch uses the validated legacy API under a renamed active root', async () => {
  const root = '/data/adb/ksu/modules/renamed';
  const native = {moduleRoot: () => root, moduleApi: () => root + '/webroot/api.sh'};
  const {t, s} = context({SOC_APP_NATIVE: native});
  native.execAsync = (cmd, id) => {
    assert(cmd.includes(`sh '${root}/webroot/api.sh' 'status'`));
    s[`__sfcb_${id}`](JSON.stringify({code: 0, stdout: 'ver=2.5\n__SOCFREQ_RC__=0\n'}));
  };
  assert.equal((await t.api('status')).trim(), 'ver=2.5');
});

test('Failed preset query does not claim the SoC has no preset', async () => {
  const {t} = context();
  t.setApi(() => Promise.reject(new Error('timeout')));
  assert.equal((await t.refreshPreset()).unavailable, '1');
  t.setApi(() => Promise.resolve('none=1\nsoc=UNKNOWN'));
  assert.equal((await t.refreshPreset()).none, '1');
});

test('Native and manager use the same installed package universe', async () => {
  const { t } = context({ SOC_APP_NATIVE: { apps: () => 'com.example.local\tLocal' } });
  t.setApi(cmd => {
    assert.equal(cmd, 'apps_list');
    return Promise.resolve('com.example.local\ncom.example.otheruser\n');
  });
  await t.loadAllApps();
  assert.deepEqual(Array.from(t.appData.all, x => x.pkg), ['com.example.local','com.example.otheruser']);
});

test('调控页限频在智能上方，其他首卡打开统计，不动应用页', () => {
  const {t,get} = context(); t.renderFuncGrid();
  const groups = get('funcGrid').children;
  assert.equal(groups[2].textContent, '限频模式'); assert.equal(groups[4].textContent, '智能模式');
  assert.equal(groups[7].children[0].children[1].textContent, '统计');
  groups[7].children[0].onclick(); assert.equal(t.route.adv,'stats');
  t.go('apps'); assert.equal(t.route.tab,'apps');
});
test('统计用有效时长换算，缺测不显示节电率，耗电上升也如实展示', () => {
  const {t,s} = context();
  function show(data) {
    t.store.status = data; const b = s.document.createElement('div'); t.renderEnergyStats(b);
    function text(n) { return [n.textContent,...n.children.map(text)].join(' '); } return text(b);
  }
  const data={alive:'1',stat_power:'plugged',energy_mj:'60000',stat_on_ms:'60000',stat_off_ms:'600000',stat_off_uah:'4000',stat_idle_ms:'600000',stat_idle_uah:'3000'};
  assert.match(show(data),/1000 mW.*暂停采样.*0.017 Wh.*24.0 mAh\/h.*18.0 mAh\/h.*低 25.0%/);
  assert.match(show({...data,stat_idle_uah:'5000'}),/高 25.0%/);
  assert.doesNotMatch(show({...data,stat_idle_ms:'599999'}),/深睡相对/);
  assert.doesNotMatch(show({...data,alive:'0'}),/1000 mW/);
  assert.doesNotMatch(show({alive:'1',stat_power:'unknown'}),/NaN|Infinity|0 mW|深睡相对/);
});

test('Back closes a real sheet first, then returns from monitor to tune', () => {
  const { t, s, get } = context();
  t.go('monitor');
  t.openSheet('sample', 'text', []);
  assert.equal(s.sfBack(), true);
  assert.equal(t.route.tab, 'monitor');
  assert.equal(s.sfBack(), true);
  assert(get('p-tune').classList.contains('on'));
});

test('Startup error in App remains an error; demo binds appearance and actions', async () => {
  const { t, s, get } = context({ SOC_APP_NATIVE: { execAsync() {}, isDemo: () => false } });
  t.setRender(() => {});
  t.setApi(() => Promise.reject(new Error('E/DUMP')));
  t.boot();
  await tick();
  assert.equal(t.store.ready, false);
  assert.match(get('pageSub').textContent, /连接/);
  const demo = context({ SOC_APP_NATIVE: { execAsync() {}, isDemo: () => true } });
  demo.t.setRender(() => {});
  demo.t.boot();
  assert.equal(demo.t.store.ready, true);
  assert(demo.get('pauseBtn').listeners.click?.length);
  assert.equal(demo.s.document.documentElement.getAttribute('data-theme'), 'light');
});

test('One scene action calls one preset API, and a failure never sends a second write', async () => {
  const { t } = context();
  const calls = [];
  t.store.preset = { none: '0' };
  t.setRender(() => {});
  t.setApi((cmd, ...args) => {
    calls.push([cmd, ...args]);
    return cmd === 'preset_apply' ? Promise.reject(new Error('E/RANGE')) : Promise.resolve('GPU_PCT=50');
  });
  await t.applyScene('sav');
  await tick();
  assert.equal(calls.filter(([cmd]) => /^preset_apply|conf_set/.test(cmd)).length, 1);
  assert.deepEqual(calls[0], ['preset_apply', 'sav']);
});

test('Timeout reconciles without resending the lost batch or freezing newer changes', async () => {
  const { t } = context();
  const calls = [];
  t.setRender(() => {});
  t.setApi((cmd, ...args) => {
    if (cmd === 'conf_get' || cmd === 'conf_sync') return Promise.resolve('GPU_PCT=50\n');
    assert.equal(cmd, 'conf_set_many');
    calls.push(args);
    if (calls.length === 1) return Promise.reject(new Error('调用超时'));
    return Promise.resolve('OK 1');
  });
  await t.refreshConf();
  t.store.ready = true;
  t.commit({ GPU_PCT: 60 }, { now: true });
  await tick();
  assert(t.uncertain);
  t.commit({ GPU_PCT: 70 }, { now: true });
  await t.reconcileUncertain();
  await tick();
  assert.deepEqual(calls, [['GPU_PCT=60'],['GPU_PCT=70']]);
  assert.equal(t.uncertain, null);
  assert.equal(t.store.conf.GPU_PCT, '70');
});

test('String-only and native bridges use the real shell exit code', async () => {
  const { t } = context({ magisk: { exec: cmd => cmd.includes('__SOCFREQ_RC__')
    ? 'E/STOP\n\n__SOCFREQ_RC__=7\n' : 'ver=2.5\n' } });
  await assert.rejects(t.api('pause'), /E\/STOP/);
});

test('A non-game application scene uses the same persistent command in both runtimes', async () => {
  for (const environment of [{}, { SOC_APP_NATIVE: {} }]) {
    const { t } = context(environment);
    const calls = [];
    t.setApi((...args) => { calls.push(args); return Promise.resolve('OK 1'); });
    await t.applyMode({ pkg: 'com.example.app' }, 'video');
    assert.deepEqual(calls, [['app_scene_set', 'video', 'com.example.app']]);
  }
});

test('Fresh controller reads persisted scene and ignores old local labels', async () => {
  const { t, s } = context();
  s.localStorage.setItem('socfreq-mode-com.example.app', 'reading');
  t.setApi(() => Promise.resolve('video=com.example.app\r\nvideo_cpu_big=48\n'));
  await t.loadCat();
  assert.equal(t.appScene('com.example.app', null), 'video');
  assert.equal(t.appScene('com.example.app', {from:'mode',mode:'73'}), 'custom');
  assert.equal(t.appScene('com.example.app', {from:'game'}), 'game');
});

test('Main app list renders category tag and deep sleep exposes its picker', async () => {
  const { t, get } = context();
  t.appData.all = [{pkg:'com.example.app',label:'测试应用'}];
  t.setApi(() => Promise.resolve('video=com.example.app\n'));
  await t.loadCat();
  t.renderApps();
  const row = get('appList').children.find(n => n.className === 'approw');
  assert(row?.children.some(n => n.textContent === '视频'));
  t.appData.doze = {enable:'1',alive:'1',whitelist:[]};
  t.setAppTab('doze');
  t.renderApps();
  assert.equal(get('appAddBtn').hidden, false);
});

async function appCapContext(mode='', category='video', native=true) {
  const {t,get,s}=context(native ? {SOC_APP_NATIVE:{}} : {}), pkg='com.example.app', calls=[];
  t.store.ready=true; t.route.tab='apps'; t.store.conf={STRATEGY:'cap'};
  t.store.status={appcap_api:'1',state:'normal',strat:'0',cpu_6:'4320000',cpukey_6:'CPU_PCT_BIG',
    cpucur_6:'2649600',policyfreq_6:'4320000 1958400 1689600',cpu_4:'3200000',cpukey_4:'CPU_PCT_MID2',
    cpu_2:'2900000',cpukey_2:'CPU_PCT_MID',cpu_0:'3532800',cpukey_0:'CPU_PCT_LITTLE',
    gpu_max:'1100000000',gpufreq:'1100000000 389000000 300000000',gpu_cap:'396000000,389000000,389000000,1,0'};
  t.appData.all=[{pkg,label:'测试应用'}]; t.store.labels[pkg]='测试应用';
  const db={mode,games:'',category};
  t.setApi(async (cmd,...args)=>{
    calls.push([cmd,...args]);
    if(cmd==='games_list') return db.games;
    if(cmd==='cat_get') return db.category+'='+pkg+'\n';
    if(cmd==='modes_list') return db.read ? db.read() : (db.mode ? pkg+'='+db.mode+'\r\n' : '')+'com.other.app=full\n';
    if(cmd!=='appcap_set') throw Error(cmd);
    db.mode=args[2]==='default' ? '' : args[2];
    return db.reply ? db.reply() : 'OK '+pkg+'='+args[2]+'\n';
  });
  await t.loadApps(); await t.loadCat(); t.renderApps(); calls.length=0;
  const walk=n=>[n,...n.children.flatMap(walk)];
  const sheet=()=>s.document.body.children.find(n=>n.id==='sfSheet');
  const text=(n=sheet())=>walk(n).map(x=>x.textContent).filter(Boolean).join(' ');
  const button=label=>walk(sheet()).find(n=>n.tagName==='BUTTON' && n.textContent===label);
  const row=()=>get('appList').children.find(n=>n.className==='approw' && text(n).includes(pkg));
  const sliders=()=>sheet().querySelectorAll('input[type=range]');
  const open=()=>{row().onclick();button('专属限频').onclick();return sliders();};
  return {t,s,pkg,db,calls,sheet,text,button,row,open,sliders};
}

test('应用场景进入五档专属限频，按真实频表下取、独立回读；保存重开及恢复跟随保留分类',async()=>{
  const {t,pkg,calls,text,row,open,button,sheet}=await appCapContext();
  const inputs=open();
  assert.deepEqual(inputs.map(i=>i.getAttribute('aria-label')),['超大核上限','次大核上限','中核上限','小核上限','GPU 上限']);
  assert(inputs.every(i=>+i.min===0 && +i.max===100 && +i.step===1 && !+i.value && !i.disabled));
  assert.match(text(),/跟随原策略/); assert.doesNotMatch(text(),/不限/);
  [45,0,0,60,32].forEach((v,i)=>{inputs[i].value=String(v); inputs[i].oninput();});
  assert.match(text(),/硬件 4320 MHz → 1689.6 MHz 当前上限 2649.6 MHz/);
  assert.match(text(),/硬件 1100 MHz → 300 MHz 当前上限 389 MHz/);
  assert.deepEqual(calls,[]);
  await button('保存').onclick();
  const value='cap_45_0_0_60_32';
  assert.deepEqual(calls,[['appcap_set',pkg,'default',value],['modes_list']]);
  assert(!sheet());assert.match(text(row()),/超大核 45%.*小核 60%.*GPU 32%.*专属限频/);
  assert.deepEqual(open().map(i=>+i.value),[45,0,0,60,32]);
  button('恢复跟随').onclick(); button('取消').onclick();
  assert.equal(calls.length,2); assert.equal(+open()[0].value,45);
  button('恢复跟随').onclick(); assert.doesNotMatch(text(),/不限|45%/);
  await button('保存').onclick();
  assert.deepEqual(calls.slice(2),[['appcap_set',pkg,value,'default'],['modes_list']]);
  assert.match(text(row()),/视频/); assert.doesNotMatch(text(row()),/专属/);
  assert.deepEqual(Array.from(t.appData.apps,a=>a.pkg),['com.other.app']);
});

test('旧统一、双簇、空 CPU/GPU 档位正确预填并携带原文比较写入',async()=>{
  for(const [old,values] of [['80',[80,80,80,80,0]],['80:40',[80,80,80,80,40]],[':40',[0,0,0,0,40]],
    ['70/50:40',[70,0,0,50,40]],['80:',[80,80,80,80,0]],['70/50',[70,0,0,50,0]]]) {
    const {open,button,pkg,calls}=await appCapContext(old), fields=open();
    assert.deepEqual(fields.map(i=>+i.value),values);
    fields[1].value='100';fields[2].value='1';values[1]=100;values[2]=1;
    await button('保存').onclick();
    assert.deepEqual(calls,[['appcap_set',pkg,old,'cap_'+values.join('_')],['modes_list']]);
  }
});

test('只显示检测到的频率域，稀疏拓扑不移位，异常档位不提交',async()=>{
  const {t,open,button,pkg,calls}=await appCapContext();
  delete t.store.status.cpu_4; delete t.store.status.gpu_max;
  const inputs=open();assert.equal(inputs.length,3);
  for(const bad of ['-1','1.5','01','101','']) {
    inputs[1].value=bad; await button('保存').onclick();assert.equal(calls.length,0);
  }
  inputs[1].value='56';await button('保存').onclick();
  assert.deepEqual(calls,[['appcap_set',pkg,'default','cap_0_0_56_0_0'],['modes_list']]);
});

test('旧模块或非独立端不开放专属限频，智能模式及中途策略切换只读',async()=>{
  for(const api of [undefined,'0','01','2',1,'1']) {
    const {t,row,button}=await appCapContext('','video',api!=='1');
    t.store.status.appcap_api=api;row().onclick();assert(!button('专属限频'));
  }
  const {t,open,text,button,calls}=await appCapContext('80');
  t.store.conf.STRATEGY='smart'; const inputs=open();
  assert.match(text(),/智能模式下只读/); assert(inputs.every(i=>i.disabled));
  assert(button('保存').disabled && button('恢复跟随').disabled);
  t.store.conf.STRATEGY='cap'; t.renderApps();assert(inputs.every(i=>!i.disabled));
  inputs[0].value='45'; t.store.status.strat='1';await button('保存').onclick();
  delete t.store.status.appcap_api;t.store.status.strat='0';await button('保存').onclick();
  assert.deepEqual(calls,[]);
});

test('游戏名单、游戏分类、特殊模式及非法原值均不能用专属限频直接覆盖',async()=>{
  for(const mode of ['game','games_list','full','keep','soff','FULL','cap_0_0_0_0_0','cap_10_5_01_0_0','cap_101_0_0_0_0','cap_45_0_0','0','70/0']) {
    const {t,db,pkg,row,button,text,sliders}=await appCapContext(mode==='game'?'':mode,mode==='game'?'game':'video');
    if(mode==='games_list'){db.games=pkg;await t.loadApps();t.renderApps();}
    row().onclick(); assert(button('专属限频').disabled);button('专属限频').onclick();
    assert.match(text(),/先.*场景/);assert(!sliders().length);
  }
});

test('专属限频写后独立核对：拒绝错误回执、重复项、回读不符及假清除，超时不重发',async()=>{
  for(const kind of ['ack','extra','mismatch','duplicate','fakeClear','invalid','timeout','readError','malformed']) {
    const {db,pkg,calls,open,text,sheet,button}=await appCapContext('80');
    if(kind==='ack') db.reply=()=>`OK com.other.app=default`;
    if(kind==='extra') db.reply=()=>`OK ${pkg}=default\nOK`;
    if(kind==='timeout') db.reply=()=>{throw Error('调用超时');};
    if(kind==='mismatch') db.read=()=>pkg+'=80';
    if(kind==='fakeClear') db.read=()=>pkg+'=default';
    if(kind==='invalid') db.read=()=>'E/UNKNOWN';
    if(kind==='malformed') db.read=()=>pkg+' =80';
    if(kind==='duplicate') db.read=()=>`${pkg}=cap_80_80_80_80_1\n${pkg}=cap_80_80_80_80_1`;
    if(kind==='readError') db.read=()=>{throw Error('读取失败');};
    const fields=open();
    if(kind==='duplicate') fields[4].value='1';else button('恢复跟随').onclick();
    const save=button('保存');await save.onclick();await save.onclick();
    assert(sheet() && save.disabled,kind);assert.match(text(),/保存未确认/);
    assert.deepEqual(calls.map(x=>x[0]),['appcap_set','modes_list']);
    if(kind==='timeout') assert.match(text(),/超时/);
  }
});

test('专属限频仅单飞写入，旧弹层回读不会关闭新页或覆盖应用数据',async()=>{
  const {t,db,s,calls,open,sheet,button,pkg}=await appCapContext();
  let finish;db.read=()=>new Promise(resolve=>{finish=resolve;});
  open()[0].value='75';const save=button('保存'), pending=save.onclick();await save.onclick();await tick();
  assert(t.getSceneBusy());assert.deepEqual(calls.map(x=>x[0]),['appcap_set','modes_list']);
  assert(s.sfBack());const next=t.openSheet('其他页面','',[]);
  finish(pkg+'=cap_75_0_0_0_0');await pending;
  assert.equal(sheet(),next.root);assert(!t.getSceneBusy());assert(!t.appData.apps.some(a=>a.pkg===pkg));
});

test('专属限频写入先于旧列表返回，重新打开仍显示已核验的五档值',async()=>{
  const {t,db,open,button}=await appCapContext();
  let finish; db.read=()=>new Promise(resolve=>{finish=resolve;});
  const loading=t.loadApps(); delete db.read;
  open()[0].value='75';await button('保存').onclick();
  finish('');await loading;t.renderApps();
  assert.deepEqual(open().map(i=>+i.value),[75,0,0,0,0]);
});

test('专属限频发生并发冲突后以独立回读为准，下一次编辑不使用旧档',async()=>{
  const {db,calls,open,button,text,row}=await appCapContext('80');
  db.reply=()=>{db.mode=':40';throw Error('E/CONFLICT');};
  open()[0].value='75';await button('保存').onclick();
  assert.match(text(),/保存未确认.*档位已变化/);assert.match(text(row()),/GPU 40%/);
  button('取消').onclick(); assert.deepEqual(open().map(i=>+i.value),[0,0,0,0,40]);
  assert.deepEqual(calls.map(x=>x[0]),['appcap_set','modes_list']);
});

test('专属限频演示模式在本地保存及清除，不调用模块',async()=>{
  const {t,calls,open,button,text,row}=await appCapContext();t.setDemo();
  open()[4].value='55';await button('保存').onclick();
  assert.match(text(row()),/GPU 55%/);assert.equal(+open()[4].value,55);
  button('恢复跟随').onclick();await button('保存').onclick();assert.match(text(row()),/视频/);
  assert.deepEqual(calls,[]);
});

test('Doze distinguishes distant clocks, confirmed idle, maintenance and stopped guards', () => {
  function text(n) { return [n.textContent,...n.children.map(text)].join(' '); }
  for (const [snapshot, expected] of [
    [{dsalarm:'future',dsphase:'system'}, '等待系统进入 Doze'],
    [{dsalarm:'future',dsidle:'1'}, '已确认系统深睡'],
    [{dsalarm:'soon'}, '临近闹钟或提醒'],
    [{dsalarm:'reminder'}, '普通提醒保护中'],
    [{dsphase:'maintenance'}, '系统维护中'],
    [{enable:'0',dsidle:'1'}, '未启用'],
    [{alive:'0',dsidle:'1'}, '进程未运行']
  ]) {
    const {t,get}=context();
    t.appData.doze={enable:'1',alive:'1',whitelist:[],...snapshot};
    t.setAppTab('doze'); t.renderApps();
    assert.ok(text(get('appList')).includes(expected), expected);
  }
});

test('Changing only GPU shows custom; smart mode does not allow cap slider edits', () => {
  const { t, get } = context();
  t.store.preset = {bal_big:'65',bal_gpu:'100'};
  t.store.conf = {STRATEGY:'cap',CPU_PCT_BIG:'65',GPU_PCT:'100'};
  assert.equal(t.sceneOf(), 'bal');
  t.store.conf.GPU_PCT = '99';
  assert.equal(t.sceneOf(), 'custom');
  t.store.conf.STRATEGY = 'smart';
  t.renderStrength();
  assert.equal(get('strSlider').disabled, true);
});

test('Pause marker alone does not claim that the core already stopped', () => {
  const { t } = context();
  assert.equal(t.stateInfo({paused:'1',alive:'1'}).t, '正在停止');
  assert.equal(t.stateInfo({paused:'1',alive:'0'}).t, '已暂停');
  assert.equal(t.stateInfo({disabled:'1',paused:'0',alive:'1'}).t, '模块已停用');
});

test('Non-preset strength persists with caps and survives refresh and a fresh page', async () => {
  const { t, s, get } = context();
  const conf = { STRATEGY: 'cap', CPU_PCT_BIG: '45', GPU_PCT: '36' };
  const calls = [];
  const api = (cmd, ...args) => {
    if (cmd === 'conf_set_many') {
      calls.push(args);
      for (const item of args) { const [k, v] = item.split('='); conf[k] = v; }
    }
    return Promise.resolve(Object.entries(conf).map(x => x.join('=')).join('\n'));
  };
  t.store.ready = true;
  t.setApi(api);
  await t.refreshConf();
  t.bindEvents();
  const slider = get('strSlider');
  slider.value = 76;
  slider.listeners.input[0](); slider.listeners.change[0]();
  assert.equal(s.__sfAction('refresh'), true);
  await tick();
  assert.equal(calls.length, 0);
  assert.equal(slider.value, 76);
  assert.equal(get('draftBar').hidden, false);
  get('draftSave').listeners.click[0]();
  await tick();
  assert.equal(calls.length, 1);
  assert(calls[0].includes('PERF_STRENGTH=76'));
  assert(calls[0].some(x => x.startsWith('GPU_PCT=')));
  assert.equal(get('strSlider').value, 76);
  assert.equal(get('draftBar').hidden, true);
  const next = context();
  next.t.setApi(api);
  await next.t.refreshConf();
  next.t.renderStrength();
  assert.equal(next.get('strSlider').value, 76);
});

test('Slide drafts are discardable and remain editable after a rejected or unconfirmed save', async () => {
  const {t, get} = context();
  t.store.ready = true;
  let writes = 0, failure = 'E/RANGE';
  t.setApi((cmd, ...args) => {
    if (cmd === 'conf_set_many') {
      writes++;
      assert(args.includes('BATT_LOW=21'));
      return Promise.reject(new Error(failure));
    }
    return Promise.resolve('STRATEGY=cap\nBATT_LOW=20\nGPU_PCT=36');
  });
  await t.refreshConf();
  t.stageCap('GPU_PCT', 50, 36);
  t.stageCap('GPU_PCT', 36, 36);
  assert.equal(get('draftBar').hidden, true);
  t.stageSliders({BATT_LOW: 21});
  await t.saveSliders();
  assert.equal(writes, 1);
  assert.equal(get('draftBar').hidden, false);
  assert.equal(get('draftSave').disabled, false);
  failure = 'timeout';
  await t.saveSliders();
  assert.equal(get('draftSave').disabled, true);
  await t.reconcileUncertain();
  assert.equal(writes, 2);
  assert.equal(get('draftBar').hidden, false);
  t.discardSliders();
  assert.equal(get('draftBar').hidden, true);
  assert.equal(t.store.conf.BATT_LOW, '20');
});

test('分簇与分类分开显示硬件、选档和实时上限；拖动不冒充已生效',()=>{
  const {t,get,s}=context();
  t.store.conf={STRATEGY:'cap',CPU_PCT_BIG:'45',CPU_PCT_LITTLE:'57',GPU_PCT:'36'};
  t.store.status={state:'normal',cpu_6:'4320000',cpukey_6:'CPU_PCT_BIG',coretier_CPU_PCT_BIG:'6,7',
    cpucur_6:'2649600',policyfreq_6:'2246400 1958400 1689600',cpu_0:'3532800',cpukey_0:'CPU_PCT_LITTLE',
    cpucur_0:'1996800',policyfreq_0:'1785600 1996800',gpu_max:'1100000000',gpufreq:'1100000000 443000000 389000000',
    gpu_cap:'396000000,389000000,1100000000,1,0'};
  const text=n=>[n.textContent,...n.children.map(text)].join(' ');
  t.renderStrength();
  const box=get('clusterSliders'), inputs=box.querySelectorAll('input[type=range]');
  assert.equal(inputs.length,3);
  const big=inputs[0].parentNode;
  assert.match(text(big),/CPU 6, 7（共 2 核）/);
  assert.match(text(big),/硬件 4320 MHz\s+→ 1958.4 MHz\s+当前上限 2649.6 MHz/);
  assert.match(text(box),/硬件 1100 MHz\s+→ 389 MHz\s+当前上限 1100 MHz/);
  inputs[0].value='52';inputs[0].oninput();
  assert.match(text(big),/→ 2246.4 MHz\s+当前上限 2649.6 MHz/);
  t.appData.cat={video_cpu_little:'51',video_cpu_big:'45',video_gpu:'0'};
  assert.match(t.catLine('video'),/小核 51% · 3532.8 MHz → 1785.6 MHz\n超大核 45% · 4320 MHz → 1689.6 MHz\nGPU 不限/);
  t.openCatEdit('video','视频');
  const sheet=s.document.body.children.find(n=>n.id==='sfSheet');
  assert.match(text(sheet),/硬件 3532.8 MHz\s+→ 1785.6 MHz/);
  assert.match(text(sheet),/硬件 4320 MHz\s+→ 1689.6 MHz/);
  assert.match(text(sheet),/硬件 1100 MHz\s+→ 不限/);
  const slider=sheet.querySelectorAll('input[type=range]')[1];
  slider.value='46';slider.oninput();assert.match(text(sheet),/→ 1958.4 MHz/);
  delete t.store.status.cpucur_6;delete t.store.status.policyfreq_6;t.store.status.gpu_cap='389000000';
  t.renderStrength();assert.match(text(box),/→ 约 1944 MHz\s+当前上限 —/);
  assert.match(text(box),/→ 389 MHz\s+当前上限 —/);
});

test('Category save is a visible sheet action, written as one mutation and verified', async () => {
  const { t, s } = context();
  const calls = [];
  t.appData.cat = { video_cpu_little: '80', video_cpu_big: '45', video_gpu: '22' };
  t.setApi((cmd, ...args) => {
    calls.push([cmd, ...args]);
    return Promise.resolve(cmd === 'cat_get' ? 'video_cpu_little=72\nvideo_cpu_big=50\nvideo_gpu=0\n' : 'OK');
  });
  t.openCatEdit('video', '视频');
  const sheet = s.document.body.children.find(n => n.id === 'sfSheet');
  const [little, big, gpu] = sheet.querySelectorAll('input[type=range]');
  little.value = '72'; big.value = '50'; gpu.value = '0';
  const save = sheet.children[0].children.at(-1).children.find(x => x.textContent === '保存');
  assert(save);
  save.onclick();
  await tick();
  assert.deepEqual(calls, [['cat_set_many', 'video', '72', '50', '0'], ['cat_get']]);
  assert.equal(t.appData.cat.video_gpu, '0');
  assert(!s.document.body.children.includes(sheet));
});

test('A successful smart toggle still unlocks writes if page rendering fails', async () => {
  const { t } = context();
  const calls = [];
  t.store.ready = true;
  t.setRender(() => { throw new Error('test render failure'); });
  t.setApi((cmd, ...args) => { calls.push([cmd,...args]); return Promise.resolve('OK'); });
  t.commit({STRATEGY: 'smart'}, {now: true});
  await tick();
  assert.equal(t.store.conf.STRATEGY, 'smart');
  assert.equal(t.uncertain, null);
  t.commit({STRATEGY: 'cap'}, {now: true});
  await tick();
  assert.deepEqual(calls.filter(x => x[0] === 'conf_set_many'), [
    ['conf_set_many','STRATEGY=smart'], ['conf_set_many','STRATEGY=cap']
  ]);
});

test('Import sheet keeps pixel bounds and a close control as keyboard resizes', () => {
  const listeners = new Map();
  const viewport = { height: 620, offsetTop: 0,
    addEventListener(k,f) { listeners.set(k, f); },
    removeEventListener(k,f) { if (listeners.get(k) === f) listeners.delete(k); }
  };
  const { t, s } = context({ visualViewport: viewport });
  const sheet = t.importConf();
  assert.equal(sheet.root.style.height, '620px');
  assert.equal(sheet.root.children[0].style.maxHeight, '558px');
  assert(!sheet.root.children[0].style.cssText.includes('dvh'));
  viewport.height = 216; viewport.offsetTop = 36;
  listeners.get('resize')();
  assert.equal(sheet.root.style.top, '36px');
  assert.equal(sheet.root.style.height, '216px');
  assert.equal(sheet.root.children[0].style.maxHeight, '216px');
  assert.equal(sheet.body.children[0].tagName, 'TEXTAREA');
  sheet.root.children[0].children[1].children.find(x => x.textContent === '关闭').onclick();
  assert(!s.document.body.children.includes(sheet.root));
  assert.equal(listeners.size, 0);
});

test('Export can be dismissed while reading; late response never reopens it', async () => {
  const { t, s } = context({ innerHeight: 0, screen: { height: 480 }, devicePixelRatio: 3 });
  let reply;
  t.setApi(cmd => {
    assert.equal(cmd, 'conf_export');
    return new Promise(resolve => { reply = resolve; });
  });
  const reading = t.exportConf();
  const sheet = s.document.body.children.find(n => n.id === 'sfSheet');
  assert.equal(sheet.style.height, '480px');
  assert.equal(sheet.children[0].children.at(-1).firstChild.disabled, true);
  t.go('me');
  reply('GPU_PCT=36');
  await reading;
  assert(!s.document.body.children.some(n => n.id === 'sfSheet'));
  t.setApi(() => Promise.resolve('GPU_PCT=36'));
  await t.exportConf();
  const result = s.document.body.children.find(n => n.id === 'sfSheet');
  assert.equal(result.children[0].children[2].firstChild.textContent, 'GPU_PCT=36');
  assert.equal(result.children[0].children.at(-1).firstChild.disabled, false);
  assert.equal(s.sfBack(), true);
  assert(!s.document.body.children.includes(result));
});

test('Smart strategy reads saved category caps without visiting the apps tab', async () => {
  const { t, s } = context();
  const calls = [];
  let reply;
  t.setApi(cmd => { calls.push(cmd); return new Promise(resolve => { reply = resolve; }); });
  t.openAdv('fsm');
  assert.deepEqual(calls, ['cat_get']);
  assert.equal(t.catLine('video'), '正在读取…');
  t.openCatEdit('video', '视频');
  assert(!s.document.body.children.some(n => n.id === 'sfSheet'));
  reply('video_cpu_little=45\nvideo_cpu_big=40\nvideo_gpu=32\n' +
        'social_cpu=51\nsocial_gpu=0\nreading_cpu_little=39\nreading_cpu_big=33\nreading_gpu=28');
  await tick();
  assert.equal(t.catLine('video'), '小核 45% · 大核 40% · GPU 32%');
  assert.equal(t.catLine('social'), '小核 51% · 大核 51% · GPU 不限');
  assert.equal(t.catLine('reading'), '小核 39% · 大核 33% · GPU 28%');
  t.openCatEdit('video', '视频');
  const sheet = s.document.body.children.find(n => n.id === 'sfSheet');
  assert.deepEqual(sheet.querySelectorAll('input[type=range]').map(n=>n.value), [45,40,32]);
});

test('Failed or incomplete category read cannot open a zero-valued editor', async () => {
  const { t, s } = context();
  const calls = [];
  t.setApi(cmd => { calls.push(cmd); return Promise.reject(new Error('E/WRITE')); });
  t.openAdv('fsm');
  await tick();
  assert.match(t.catLine('video'), /未读到/);
  t.setApi(cmd => { calls.push(cmd); return Promise.resolve('video_cpu_little=45'); });
  t.openCatEdit('video', '视频');
  await tick();
  assert.deepEqual(calls, ['cat_get','cat_get']);
  assert.match(t.catLine('video'), /未读到/);
  assert(!s.document.body.children.some(n => n.id === 'sfSheet'));
});

(async () => {
  let failures = 0;
  for (const [name, fn] of tests) {
    try { await fn(); console.log('ok  ', name); }
    catch (e) { failures++; console.error('FAIL', name, e.message); }
  }
  console.log(`${tests.length-failures}/${tests.length} passed`);
  process.exitCode = failures ? 1 : 0;
})();
