// Content script: watches the open conversation and hands it to the service worker.
// Reads only the page DOM. No network calls, no cookies.
(function () {
  const api = globalThis.browser || globalThis.chrome;
  const adapter = (globalThis.Attic.adapters || []).find((a) => a.hosts.includes(location.hostname));
  if (!adapter) return;
  const DEBOUNCE_MS = 3000;
  let timer = null, lastSent = '', dead = false;

  function snapshot() {
    const conv = adapter.extract(document, location);
    return conv && { conv, sig: conv.external_id + '\u0000' + JSON.stringify(conv.messages) + conv.title };
  }

  async function push(force) {
    if (dead) return { ok: false, reason: 'stopped' };
    if (adapter.isStreaming(document) && !force) { schedule(); return { ok: false, reason: 'streaming' }; }
    const snap = snapshot();
    if (!snap) return { ok: false, reason: 'no-conversation' };
    if (snap.sig === lastSent && !force) return { ok: true, reason: 'unchanged' };
    try {
      const res = await api.runtime.sendMessage({ type: 'conversation', conversation: snap.conv, force: !!force });
      if (res && res.ok) lastSent = snap.sig;
      return res || { ok: false, reason: 'no-response' };
    } catch (e) { // extension reloaded/updated: this script is orphaned
      dead = true; observer.disconnect();
      return { ok: false, reason: 'stopped' };
    }
  }

  function schedule() {
    clearTimeout(timer);
    timer = setTimeout(() => push(false), DEBOUNCE_MS);
  }

  const observer = new MutationObserver(schedule);
  observer.observe(document.body, { childList: true, subtree: true, characterData: true });
  schedule();

  api.runtime.onMessage.addListener((msg, _sender, reply) => {
    if (msg && msg.type === 'sync-now') { push(true).then(reply); return true; }
  });
})();
