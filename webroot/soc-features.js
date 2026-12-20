/* SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 */
(function (global) {
  'use strict';
  const errors = {
    UNAUTHORIZED: '免登录接口暂不可用，请稍后刷新。',
    RATE_LIMITED: '尝试次数过多，请稍后再试。',
    CLIENT_BUSY: '还有操作在处理，请稍等。', SERVER_BUSY: '服务繁忙，请稍候重试。',
    NETWORK_ERROR: '网络暂不可用。可重试同一请求，不会重复扣次数。',
    SERVICE_UNAVAILABLE: '无法连接云端服务，请稍后重试。', AI_NOT_CONFIGURED: '云端暂未启用 AI。',
    BACKEND_NOT_CONFIGURED: '当前构建没有配置 SOC 云端地址。',
    AI_UNAVAILABLE: '云端 AI 暂不可用，本次不扣次数。', AI_BUSY: 'AI 正在处理其他请求，请稍后。',
    AUTH_RATE_LIMITED: '请求太频繁，请稍后重试。', AI_RATE_LIMITED: '请求太频繁，请稍后重试。',
    AI_INVALID_RESPONSE: '云端没有返回可安全应用的改动，未扣次数。请刷新配置，换一个具体目标再试。',
    AI_UPSTREAM_FAILED: '上游 AI 请求未成功，本次不扣个人次数。',
    INVALID_TUNE_REQUEST: '设备或应用的数据不完整，没有发起 AI 调节。',
    GUEST_UNAVAILABLE: '云端暂未开放免登录调节。仍可使用本机问答。',
    INVALID_TUNING_GOAL: '提示词格式不支持或超长，本次没有请求 AI。',
    CONTEXT_TOO_LARGE: '设备数据与提示词合计过长，请缩短提示词后再试。',
    APP_TUNING_PROTECTED: '目标应用受本机豁免规则保护。',
    APP_SAMPLE_REQUIRED: '没有可用的目标应用前台采样。',
    TUNING_HARDWARE_REQUIRED: '当前硬件没有这类可调节的参数。',
    AI_PROVIDER_BILLING: '未确认 OpenCode Go 订阅额度，本次不扣个人次数。',
    RESERVATION_EXPIRED: '本次处理超时，可用同一请求重试。',
    QUOTA_EXHAUSTED: '今天已用完 3 次，北京时间 00:00 重置。',
    AI_DAILY_BUDGET: '全站今日 100 万 Token 已用完或已预留，北京时间 00:00 重置。',
    QUOTA_RESERVED: '剩余次数正在处理，请稍后。', AI_PENDING: '上一次申请还在处理中，稍后可继续重试。',
    REQUEST_IN_PROGRESS: '上一次申请还在处理中，稍后可继续重试。', REQUEST_ID_CONFLICT: '请求已改变，请重新生成。',
    BAD_RESPONSE: '服务返回的数据有误，请稍后再试。'
  };
  const retryable = /^(NETWORK_ERROR|SERVICE_UNAVAILABLE|CLIENT_BUSY|SERVER_BUSY|STORAGE_UNAVAILABLE|AI_(BUSY|PENDING|UPSTREAM_FAILED|RATE_LIMITED)|REQUEST_IN_PROGRESS|RESERVATION_EXPIRED|QUOTA_RESERVED)$/;
  function node(tag, cls, text) {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text) n.textContent = text;
    return n;
  }
  function button(text) {
    const n = node('button', 'btn', text);
    n.type = 'button';
    return n;
  }
  function statusLine() {
    const n = node('p', 'sf-note');
    n.setAttribute('role', 'status');
    n.setAttribute('aria-live', 'polite');
    return n;
  }
  function tidyError(r) { return errors[r && r.error] || '操作没有完成，请稍后重试。'; }
  function requestId() {
    const arr = new Uint8Array(16);
    global.crypto.getRandomValues(arr);
    return Array.from(arr, v => v.toString(16).padStart(2, '0')).join('');
  }
  function bridgeCall(name, args, timeout) {
    return new Promise(resolve => {
      const id = 'cb_' + requestId(), callback = '__sfcb_' + id;
      function finish(r) { clearTimeout(timer); delete global[callback]; resolve(r); }
      const timer = setTimeout(() => finish({ok:false, error:'NETWORK_ERROR'}), timeout);
      global[callback] = data => {
        try { finish(JSON.parse(data)); } catch (_) { finish({ok:false, error:'BAD_RESPONSE'}); }
      };
      try { global.SOC_APP_NATIVE[name](...args, id); }
      catch (_) { finish({ok:false, error:'SERVICE_UNAVAILABLE'}); }
    });
  }
  function mount(adapter) {
    const native = global.SOC_APP_NATIVE || {};
    const available = typeof native.cloudAsync === 'function';
    const cloud = (op, body) => bridgeCall('cloudAsync', [op, JSON.stringify(body || {})], op === 'guestTune' ? 51000 : 20000);
    let quota=null, loading=false, quotaError='', revision=0;
    const me = document.getElementById('sfAccount');
    const refs = {};
    let aiPanel;
    function syncAI() { if (aiPanel) aiPanel.sync(); }
    function aiBusy() { return Boolean(aiPanel && aiPanel.busy()); }

    function currentQuota() {
      const today=new Date(Date.now()+8*3600000).toISOString().slice(0,10);
      return quota?.day===today ? quota : null;
    }
    function quotaText() {
      const q=currentQuota();
      if (!q) return '免登录 · '+(loading?'正在查询额度…':quotaError || '额度待云端确认');
      return '今日剩余 '+q.remaining+' / '+q.limit+' 次 · 免登录 · 北京时间 00:00 重置';
    }
    function syncMe() {
      if (!refs.quota) return;
      refs.quota.textContent=quotaText();
      refs.refresh.disabled=loading || aiBusy();
    }
    async function refreshQuota() {
      if (!available || loading || aiBusy() || document.hidden) return;
      const at=revision;
      loading=true; syncMe(); syncAI();
      try {
        const r=await cloud('guestQuota');
        // 慢查询不能把刚扣减的额度覆盖回去。
        if (at!==revision) return;
        if (r.ok && r.quota) {quota=r.quota;quotaError='';}
        else quotaError=tidyError(r);
      } catch (_) {quotaError='额度查询失败，请稍后刷新。';}
      finally {loading=false;syncMe();syncAI();}
    }
    function mountMe() {
      if (!me || !available) return;
      refs.quota=statusLine();
      refs.refresh=button('刷新额度');
      refs.refresh.onclick=refreshQuota;
      me.append(node('h3',null,'AI 调节额度'),refs.quota,
        node('p',null,'智能、固定限频和单应用共用本机额度。按随机安装标识计次，不需要账号。'),refs.refresh);
      syncMe();
    }
    mountMe();
    if (available && global.SocAiPanel && global.SocContext && global.SocAiPrompts) {
      aiPanel=global.SocAiPanel.mount({ ...adapter, workload:pkg=>bridgeCall('workloadAsync',[pkg],22500) }, {
        quota:quotaText, busy:()=>false, guestQuota:refreshQuota,
        exhausted:()=>currentQuota()?.remaining===0,
        requestId, error:tidyError, retryable:code=>retryable.test(code), update:syncMe,
        async tune(payload) {
          const r=await cloud('guestTune',payload);
          if (r.quota) {revision++;quota=r.quota;quotaError='';}
          syncMe(); return r;
        }
      });
    }
    return {
      me: refreshQuota,
      ai: (parent,target) => {
        if (aiPanel) aiPanel.show(parent,target);
        else parent.append(node('p','seghint','请在最新版 App 中使用 AI 调节。'));
      },
      refreshAiMode: force => { if (aiPanel) aiPanel.refreshMode(force); },
      leaveAi: () => { if (aiPanel) aiPanel.leave(); },
      reconcile: syncAI
    };
  }
  global.SocFeatures = {mount};
})(window);
