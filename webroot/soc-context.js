/* SPDX-License-Identifier: GPL-3.0-only */
(function (global) {
  'use strict';
  const appFields = {
    APP_CPU_BIG_PCT: [35, 100, '大核额外上限', '%'],
    APP_CPU_OTHER_PCT: [35, 100, '其余 CPU 簇额外上限', '%'],
    APP_GPU_PCT: [30, 100, 'GPU 额外上限', '%']
  };
  const appFieldOrder = Object.keys(appFields);
  const capFields = {
    CPU_PCT_BIG: [35, 100, '大核上限', '%'], CPU_PCT_MID2: [35, 100, '次高频簇上限', '%'],
    CPU_PCT_MID: [35, 100, '中核上限', '%'], CPU_PCT_LITTLE: [35, 100, '小核上限', '%'],
    GPU_PCT: [30, 100, 'GPU 上限', '%']
  };
  const validMode = m => m === 'smart' || m === 'cap';
  const preferences = ['balanced', 'battery', 'smooth'];
  const categories = ['game', 'video', 'social', 'reading', 'tool', 'other'];
  const own = (o,k) => Object.prototype.hasOwnProperty.call(o,k);
  const isPackage = value => typeof value === 'string' && value.length <= 160 && /^[A-Za-z][A-Za-z0-9_]*(?:\.[A-Za-z][A-Za-z0-9_]*)+$/.test(value);
  function identity(value) {
    if (typeof value !== 'string') return null;
    const label=value.replace(/[()]/g,' ').replace(/ {2,}/g,' ').trim();
    if (!/^[A-Za-z0-9][A-Za-z0-9 ._+\-]{0,47}$/.test(label) ||
        /^(?:[a-f0-9]{16,}|\d{14,}|[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}|[a-f0-9]{2}(?:-[a-f0-9]{2}){5}|(?:\d{1,3}\.){3}\d{1,3})$/i.test(label)) return null;
    return label;
  }

  function fields(text) {
    if (typeof text !== 'string' || text.length > 20000) throw new Error('schema');
    const o = Object.create(null);
    for (const l of text.split('\n')) {
      const p = l.indexOf('=');
      if (p <= 0) continue;
      const k = l.slice(0,p);
      if (!/^[A-Za-z0-9_]+$/.test(k)) continue;
      if (own(o,k)) throw new Error('schema');
      o[k] = l.slice(p+1).trim();
    }
    return o;
  }
  function integer(v, lo, hi) {
    if (typeof v === 'string') {
      if (!/^(?:0|[1-9][0-9]{0,7})$/.test(v)) return null;
      v = Number(v);
    }
    return Number.isInteger(v) && v >= lo && v <= hi ? v : null;
  }
  function reading(v, lo, hi) {
    if (typeof v === 'string') {
      if (!/^-?(?:0|[1-9][0-9]{0,5})(?:\.[0-9]{1,4})?$/.test(v)) return null;
      v = Number(v);
    }
    return typeof v === 'number' && Number.isFinite(v) && v >= lo && v <= hi ? v : null;
  }
  function put(destination, key, value) { if (value !== null && value !== undefined) destination[key] = value; }
  function opps(raw, min, max) {
    if (!raw) return null;
    const a = raw.split(':').map(v => integer(v,min,max));
    if (a.length > 12 || a.some((v,i)=>v === null || (i>0 && a[i-1]>=v))) return null;
    return a;
  }
  function caps(raw) {
    if (typeof raw !== 'string') throw new Error('schema');
    const a = raw.split(':');
    if (a.length !== 3 || a.some((v,i)=>v !== '0' && integer(v,appFields[appFieldOrder[i]][0],100) === null)) throw new Error('schema');
    return Object.fromEntries(appFieldOrder.map((k,i)=>[k, Number(a[i])]));
  }
  function build(text, config, pkg) {
    const f = fields(text);
    if (f.context_version !== '2') throw new Error('MODULE');
    if (!config || !validMode(f.strategy) || config.STRATEGY !== f.strategy) throw new Error('MODE');
    const device = {};
    put(device,'model',identity(f.device_model)); put(device,'soc',identity(f.device_soc));
    put(device,'androidSdk',integer(f.android_sdk,23,50)); put(device,'ramMiB',integer(f.ram_mib,128,131072));
    const policies = [];
    for (const k of Object.keys(f).filter(k=>/^cpu_\d{1,3}$/.test(k)).slice(0,8)) {
      const [n,a,b,c,o] = f[k].split(',');
      const cores = integer(n,1,32), minKHz = integer(a,1,8000000), maxKHz = integer(b,1,8000000);
      if (cores === null || minKHz === null || maxKHz === null || minKHz>maxKHz) continue;
      const policy = {cores,minKHz,maxKHz};
      put(policy,'capKHz',integer(c,minKHz,maxKHz)); put(policy,'oppsKHz',opps(o,minKHz,maxKHz));
      policies.push(policy);
    }
    if (policies.length) device.cpu = policies.sort((a,b)=>a.maxKHz-b.maxKHz || a.cores-b.cores);
    if (['kgsl','mali','mtk'].includes(f.gpu_kind)) {
      const gpu = {kind:f.gpu_kind};
      put(gpu,'model',identity(f.gpu_model)); put(gpu,'maxMHz',integer(f.gpu_max_mhz,1,5000));
      put(gpu,'capMHz',integer(f.gpu_cap_mhz,1,gpu.maxMHz||5000));
      put(gpu,'oppsMHz',opps(f.gpu_opps_mhz,1,gpu.maxMHz||5000));
      gpu.tunable = f.gpu_tunable === '1';
      device.gpu = gpu;
    }
    if (!device.model && !device.soc && !device.cpu) throw new Error('DEVICE');
    const actual = {strategy:f.strategy}, fixed = {};
    for (const [k,v] of Object.entries({CPU_PCT_BIG:'cpuBigPct',CPU_PCT_MID2:'cpuMid2Pct',CPU_PCT_MID:'cpuMidPct',CPU_PCT_LITTLE:'cpuLittlePct',GPU_PCT:'gpuPct'})) {
      const n = integer(f.strategy==='cap'?f['active_'+k]:config[k],1,100);
      put(actual,v,n);
      if (f.strategy==='cap' && n!==null) fixed[k]=String(n);
    }
    for (const [k,v] of Object.entries({FSM_BOUNDS:'fsmBounds',BIG_MIN:'bigMin',APP_PROFILE:'appProfile'})) {
      if (config[k] === '0' || config[k] === '1') actual[v] = config[k] === '1';
    }
    const context = {device,config:actual};
    if (!pkg) return {context,local:null,fixed};
    if (!isPackage(pkg) || f.app_package !== pkg || !categories.includes(f.app_category) || !/^[0-9a-f]{64}$/.test(f.app_state_token||'')) throw new Error('TARGET');
    if (f.app_category === 'game' || ['full','keep','soff'].includes(f.app_mode)) throw new Error('APP_EXEMPT');
    if (!['default','custom'].includes(f.app_mode)) throw new Error('TARGET');
    const current = caps(f.app_caps);
    context.app = {package:pkg,category:f.app_category,manualMode:f.app_mode,current};
    return {context,local:{pkg,token:f.app_state_token,current}};
  }
  function workload(raw, pkg) {
    const f = fields(raw);
    if (f.sample_version !== '2' || f.app_package !== pkg || !isPackage(pkg)) throw new Error('APP_FOCUS');
    const t = {};
    for (const [k,lo,hi] of [['cpuLoadPct',0,100],['appCpuPct',0,100],['gpuLoadPct',0,100],['temperatureC',-10,125],['batteryPct',0,100]]) {
      put(t,k,reading(f[k],lo,hi));
    }
    if (t.cpuLoadPct === undefined || t.appCpuPct === undefined) throw new Error('APP_FOCUS');
    return t;
  }
  function availableAppFields(device) {
    const keys = {};
    if (device.cpu && device.cpu.length) {
      keys.APP_CPU_BIG_PCT = appFields.APP_CPU_BIG_PCT;
      if (new Set(device.cpu.map(p=>p.maxKHz)).size>1) keys.APP_CPU_OTHER_PCT = appFields.APP_CPU_OTHER_PCT;
    }
    if (device.gpu && device.gpu.maxMHz && device.gpu.tunable) keys.APP_GPU_PCT = appFields.APP_GPU_PCT;
    return keys;
  }
  function availableCapFields(device) {
    const n = new Set((device.cpu||[]).map(p=>p.maxKHz)).size;
    const keys = {};
    if (n>0) keys.CPU_PCT_BIG = capFields.CPU_PCT_BIG;
    if (n>3) keys.CPU_PCT_MID2 = capFields.CPU_PCT_MID2;
    if (n>2) keys.CPU_PCT_MID = capFields.CPU_PCT_MID;
    if (n>1) keys.CPU_PCT_LITTLE = capFields.CPU_PCT_LITTLE;
    if (device.gpu && device.gpu.maxMHz && device.gpu.tunable) keys.GPU_PCT = capFields.GPU_PCT;
    return keys;
  }
  function mergeCaps(before, patch) { return appFieldOrder.map(k=>own(patch,k)?patch[k]:before[k]).join(':'); }
  global.SocContext = {appFields,capFields,preferences,categories,isPackage,integer,reading,build,workload,availableAppFields,availableCapFields,mergeCaps,validMode};
})(typeof window === 'undefined' ? globalThis : window);
