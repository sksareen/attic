const api = globalThis.browser || globalThis.chrome;
const $ = (id) => document.getElementById(id);
const LABEL = {
  ok: ['Attic is running', 'ok'], down: ['Attic is not running', 'bad'],
  'bad-token': ['Token is wrong', 'warn'], 'no-token': ['No token yet', 'warn'],
};
const HINT = {
  down: 'Start it with attic sync. Chats are queued meanwhile.',
  'bad-token': 'Paste a fresh token from attic sync token in Settings.',
  'no-token': 'Run attic sync pair in Terminal, then open this again.',
};

async function refresh() {
  const s = await api.runtime.sendMessage({ type: 'status' });
  const [text, tone] = LABEL[s.state] || LABEL.down;
  $('state').textContent = text;
  $('dot').className = 'dot ' + tone;
  $('today').textContent = `${s.syncedToday} synced today`;
  $('detail').textContent = (HINT[s.state] || '') + (s.queued ? ` ${s.queued} waiting to send.` : '');
}

async function loadSites() {
  const { sites = {} } = await api.storage.local.get(['sites']);
  for (const box of document.querySelectorAll('[data-site]')) {
    box.checked = sites[box.dataset.site] !== false;
    box.onchange = async () => {
      const { sites: cur = {} } = await api.storage.local.get(['sites']);
      cur[box.dataset.site] = box.checked;
      await api.storage.local.set({ sites: cur });
    };
  }
}

$('now').onclick = async () => {
  $('msg').textContent = 'Syncing...';
  try {
    const [tab] = await api.tabs.query({ active: true, currentWindow: true });
    const res = await api.tabs.sendMessage(tab.id, { type: 'sync-now' });
    $('msg').textContent = res.ok ? 'Sent to your vault.'
      : res.kind === 'no-token' ? 'Not paired yet. Saved, and sent once paired.'
      : res.kind === 'auth' ? 'Token is wrong. Saved, and sent once fixed.'
      : res.queued ? 'Attic is not reachable, saved to retry.'
      : res.reason === 'no-conversation' ? 'Open a saved chat first (the URL needs a chat id).'
      : 'Not sent (' + (res.reason || res.kind || 'unknown') + ').';
  } catch (e) {
    $('msg').textContent = 'Open a chat on chatgpt.com, claude.ai or gemini.google.com first.';
  }
  refresh();
};
$('opts').onclick = (e) => { e.preventDefault(); api.runtime.openOptionsPage(); };
loadSites(); refresh();
