const api = globalThis.browser || globalThis.chrome;
const $ = (id) => document.getElementById(id);
api.storage.local.get(['token', 'port']).then(({ token, port }) => {
  $('token').value = token || ''; $('port').value = port || '';
});
$('save').onclick = async () => {
  const port = parseInt($('port').value, 10);
  await api.storage.local.set({ token: $('token').value.trim(), port: Number.isInteger(port) ? port : null });
  await api.storage.local.remove('lastPost'); // forget an old "token wrong"
  const s = await api.runtime.sendMessage({ type: 'flush' });
  $('msg').textContent = s && s.sent ? `Saved. Sent ${s.sent} waiting chat(s).` : 'Saved.';
};
