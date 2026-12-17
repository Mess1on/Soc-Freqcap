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
