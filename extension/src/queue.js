// Sending + retry queue. No browser globals: fetch and storage are injected so it can be tested.
(function (root) {
  const DEFAULT_PORT = 47823;
  const MAX_ENTRIES = 50;
  const MAX_BYTES = 4000000; // storage.local default quota is ~10 MB; stay well under
  const SOURCES = ['chatgpt', 'claude', 'gemini'];

  function createSyncer({ fetch, storage, now = () => Date.now() }) {
    async function base() {
      const { token, port } = await storage.get(['token', 'port']);
      const p = Number.isInteger(port) && port >= 1024 && port <= 65535 ? port : DEFAULT_PORT;
      // Host is hardcoded on purpose: this extension never talks to anything but loopback.
      return { token: (token || '').trim(), url: `http://127.0.0.1:${p}` };
    }
    // No token yet: ask the daemon for it. It only answers while pairing is
    // open (its first run, or `attic sync pair`) and only to extensions.
    async function pair(cfg) {
      if (cfg.token) return cfg;
      try {
        const res = await fetch(cfg.url + '/v1/pair', { method: 'POST', signal: signal() });
        if (res.status !== 200 || typeof res.json !== 'function') return cfg;
        const { token } = await res.json();
        if (typeof token !== 'string' || !/^[0-9a-f]{16,}$/.test(token.trim())) return cfg;
        await storage.set({ token: token.trim() });
        await storage.remove?.('lastPost');
        return { ...cfg, token: token.trim() };
      } catch (e) { return cfg; }
    }
    const keyOf = (c) => c.source + ':' + c.external_id;
    const today = () => { const d = new Date(now()); return `${d.getFullYear()}-${d.getMonth() + 1}-${d.getDate()}`; };
    const signal = () => (typeof AbortSignal !== 'undefined' && AbortSignal.timeout ? AbortSignal.timeout(8000) : undefined);

    async function post(conv, cfg) {
      let res;
      try {
        res = await fetch(cfg.url + '/v1/conversations', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + cfg.token },
          body: JSON.stringify(conv), signal: signal(),
        });
      } catch (e) { return { kind: 'retry', status: 0 }; }
      if (res.status >= 200 && res.status < 300) return { kind: 'ok', status: res.status };
      if (res.status === 401 || res.status === 403) return { kind: 'auth', status: res.status };
      if (res.status >= 500 || res.status === 408 || res.status === 429) return { kind: 'retry', status: res.status };
      return { kind: 'reject', status: res.status }; // 400/413/...: resending the same body cannot help
    }

    async function enqueue(conv) {
      const { queue = {} } = await storage.get(['queue']);
      queue[keyOf(conv)] = { conv, ts: now() }; // newest version per conversation wins
      const order = () => Object.keys(queue).sort((a, b) => queue[a].ts - queue[b].ts);
      let keys = order();
      while (keys.length > 1 && (keys.length > MAX_ENTRIES || JSON.stringify(queue).length > MAX_BYTES)) {
        delete queue[keys.shift()];
      }
      await storage.set({ queue });
    }

    async function dequeue(conv) {
      const { queue = {} } = await storage.get(['queue']);
      const k = keyOf(conv);
      if (queue[k] && queue[k].ts <= now() && JSON.stringify(queue[k].conv) === JSON.stringify(conv)) {
        delete queue[k]; await storage.set({ queue });
      }
    }

    async function record(conv, r) {
      const upd = { lastPost: { ts: now(), status: r.status, kind: r.kind } };
      if (r.kind === 'ok') {
        const { synced } = await storage.get(['synced']);
        const s = synced && synced.date === today() ? synced : { date: today(), keys: [] };
        if (!s.keys.includes(keyOf(conv))) s.keys.push(keyOf(conv));
        upd.synced = s;
      }
      await storage.set(upd);
    }

    // Send one conversation. Returns {ok, queued, status, kind}.
    async function submit(conv) {
      if (!SOURCES.includes(conv.source) || !conv.external_id) return { ok: false, queued: false, kind: 'reject', status: 0 };
      const { firstSeen = {} } = await storage.get(['firstSeen']);
      const k = keyOf(conv);
      if (!firstSeen[k]) {
        firstSeen[k] = now();
        const ks = Object.keys(firstSeen);
        if (ks.length > 1000) delete firstSeen[ks[0]];
        await storage.set({ firstSeen });
      }
      conv = { ...conv, created_at: firstSeen[k], updated_at: now() };
      const cfg = await pair(await base());
      if (!cfg.token) {
        await storage.set({ lastPost: { ts: now(), status: 0, kind: 'no-token' } });
        await enqueue(conv);
        return { ok: false, queued: true, kind: 'no-token', status: 0 };
      }
      const r = await post(conv, cfg);
      await record(conv, r);
      if (r.kind === 'ok') { await dequeue(conv); return { ok: true, queued: false, ...r }; }
      if (r.kind === 'reject') { await dequeue(conv); return { ok: false, queued: false, ...r }; }
      await enqueue(conv);
      return { ok: false, queued: true, ...r };
    }

    // Retry everything queued, oldest first; stop at the first transient failure.
    async function flush() {
      const cfg = await pair(await base());
      if (!cfg.token) return { sent: 0 };
      const { queue = {} } = await storage.get(['queue']);
      let sent = 0;
      for (const k of Object.keys(queue).sort((a, b) => queue[a].ts - queue[b].ts)) {
        const r = await post(queue[k].conv, cfg);
        await record(queue[k].conv, r);
        if (r.kind === 'ok' || r.kind === 'reject') { await dequeue(queue[k].conv); if (r.kind === 'ok') sent++; }
        else break;
      }
      return { sent };
    }

    async function status() {
      const cfg = await base();
      let daemon = 'down';
      try {
        const res = await fetch(cfg.url + '/v1/health', { signal: signal() });
        if (res.ok) daemon = 'running';
      } catch (e) { /* down */ }
      const paired = daemon === 'running' && !cfg.token ? await pair(cfg) : cfg;
      if (paired.token && !cfg.token) { cfg.token = paired.token; await flush(); }
      const { lastPost = null, queue = {}, synced } = await storage.get(['lastPost', 'queue', 'synced']);
      let state = 'ok';
      if (daemon === 'down') state = 'down';
      else if (!cfg.token) state = 'no-token';
      else if (lastPost && lastPost.kind === 'auth') state = 'bad-token';
      return {
        state, lastPost, queued: Object.keys(queue).length,
        syncedToday: synced && synced.date === today() ? synced.keys.length : 0,
      };
    }

    return { submit, flush, status };
  }

  const api = { createSyncer, DEFAULT_PORT, MAX_ENTRIES, SOURCES };
  if (typeof module === 'object' && module.exports) module.exports = api;
  else { root.Attic = root.Attic || {}; root.Attic.queue = api; }
})(globalThis);
