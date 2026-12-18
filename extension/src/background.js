// Service worker (Chrome) / background script (Firefox). Classic script, no modules.
const api = globalThis.browser || globalThis.chrome;
const syncer = globalThis.Attic.queue.createSyncer({ fetch: (...a) => fetch(...a), storage: api.storage.local });
const SITES = { chatgpt: true, claude: true, gemini: true };

async function siteEnabled(source) {
  const { sites } = await api.storage.local.get(['sites']);
  return { ...SITES, ...(sites || {}) }[source] !== false;
}

api.alarms.create('attic-retry', { periodInMinutes: 1 });
api.alarms.onAlarm.addListener((a) => { if (a.name === 'attic-retry') syncer.flush(); });

api.runtime.onMessage.addListener((msg, _sender, reply) => {
  (async () => {
    if (msg.type === 'conversation') {
      const c = msg.conversation;
      if (!c || (!msg.force && !(await siteEnabled(c.source)))) return { ok: false, reason: 'site-off' };
      return syncer.submit(c);
    }
    if (msg.type === 'status') return syncer.status();
    if (msg.type === 'flush') return syncer.flush();
  })().then(reply, (e) => reply({ ok: false, reason: String(e) }));
  return true; // async reply
});
