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
      addEventListener(k,f) { (listeners[k] ??= []).push(f); },
      appendChild(child) { child.parentNode = this; this.children.push(child); return child; },
      removeChild(child) { this.children.splice(this.children.indexOf(child), 1); child.parentNode = null; },
      querySelector() { return null; }, querySelectorAll() { return []; }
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
    document: dom, console: { log() {} }, history: { pushState() {}, replaceState() {} },
    addEventListener() {}, scrollTo() {}, innerHeight: 760,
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
    return { code: 0, stdout: '/data/adb/ap/modules/soc_freqcap\n' };
  } } });
  assert.equal(await t.findRoot(), '/data/adb/ap/modules/soc_freqcap');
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
    ? 'E/STOP\n\n__SOCFREQ_RC__=7\n' : '/data/adb/modules/soc_freqcap\n' } });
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

(async () => {
  let failures = 0;
  for (const [name, fn] of tests) {
    try { await fn(); console.log('ok  ', name); }
    catch (e) { failures++; console.error('FAIL', name, e.message); }
  }
  console.log(`${tests.length-failures}/${tests.length} passed`);
  process.exitCode = failures ? 1 : 0;
})();
