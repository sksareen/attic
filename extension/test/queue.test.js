const test = require('node:test');
const assert = require('node:assert/strict');
const { createSyncer, MAX_ENTRIES } = require('../src/queue.js');

function setup({ token = 'tok', responses = [] } = {}) {
  const data = { token };
  const storage = {
    get: async (keys) => Object.fromEntries(keys.filter((k) => k in data).map((k) => [k, structuredClone(data[k])])),
    set: async (o) => Object.assign(data, structuredClone(o)),
  };
  const calls = [];
  const fetch = async (url, init) => {
    calls.push({ url, init });
    const r = responses.length ? responses.shift() : 200;
    if (r === 'down') throw new TypeError('fetch failed');
    return { status: r, ok: r >= 200 && r < 300 };
  };
  let t = 1_000_000;
  return { data, calls, responses, syncer: createSyncer({ fetch, storage, now: () => (t += 10) }) };
}
const conv = (id, text = 'hi') => ({ source: 'claude', external_id: id, title: 't', model: null, created_at: 0, updated_at: 0, messages: [{ role: 'user', text, created_at: null }] });

test('success posts to loopback with bearer token and counts today', async () => {
  const s = setup();
  const r = await s.syncer.submit(conv('a'));
  assert.equal(r.ok, true);
  assert.equal(s.calls[0].url, 'http://127.0.0.1:47823/v1/conversations');
  assert.equal(s.calls[0].init.headers.Authorization, 'Bearer tok');
  assert.equal(JSON.parse(s.calls[0].init.body).external_id, 'a');
  await s.syncer.submit(conv('a', 'more'));
  await s.syncer.submit(conv('b'));
  assert.equal(s.data.synced.keys.length, 2);
});

test('daemon down: queue keeps newest per id, flush retries oldest first', async () => {
  const s = setup({ responses: ['down', 'down', 'down'] });
  await s.syncer.submit(conv('a', 'v1'));
  await s.syncer.submit(conv('a', 'v2'));
  await s.syncer.submit(conv('b'));
  assert.deepEqual(Object.keys(s.data.queue).sort(), ['claude:a', 'claude:b']);
  assert.equal(s.data.queue['claude:a'].conv.messages[0].text, 'v2');
  s.calls.length = 0;
  const f = await s.syncer.flush();
  assert.equal(f.sent, 2);
  assert.deepEqual(s.calls.map((c) => JSON.parse(c.init.body).external_id), ['a', 'b']);
  assert.deepEqual(s.data.queue, {});
});

test('flush stops at the first transient failure', async () => {
  const s = setup({ responses: ['down'] });
  await s.syncer.submit(conv('a'));
  await s.syncer.submit(conv('b'));  // ok (200), a stays queued
  s.responses.push('down');
  s.calls.length = 0;
  assert.equal((await s.syncer.flush()).sent, 0);
  assert.equal(s.calls.length, 1);
  assert.ok(s.data.queue['claude:a']);
});

test('queue is capped', async () => {
  const s = setup({ responses: Array(MAX_ENTRIES + 10).fill('down') });
  for (let i = 0; i < MAX_ENTRIES + 10; i++) await s.syncer.submit(conv('c' + i));
  const keys = Object.keys(s.data.queue);
  assert.equal(keys.length, MAX_ENTRIES);
  assert.ok(!keys.includes('claude:c0') && keys.includes('claude:c' + (MAX_ENTRIES + 9)));
});

test('401 keeps the chat queued and reports bad-token; 400 drops it', async () => {
  const s = setup({ responses: [401] });
  const r = await s.syncer.submit(conv('a'));
  assert.equal(r.kind, 'auth'); assert.equal(r.queued, true);
  s.responses.push(200);
  assert.equal((await s.syncer.status()).state, 'bad-token');
  const s2 = setup({ responses: [400] });
  const r2 = await s2.syncer.submit(conv('a'));
  assert.equal(r2.queued, false); assert.deepEqual(s2.data.queue || {}, {});
});

test('missing token: only tries to pair, never sends the chat; status says no-token', async () => {
  const s = setup({ token: '' });
  await s.syncer.submit(conv('a'));
  assert.deepEqual(s.calls.map((c) => c.url), ['http://127.0.0.1:47823/v1/pair']);
  assert.equal(s.calls[0].init.body, undefined);
  assert.equal((await s.syncer.status()).state, 'no-token');
});

test('created_at stays at first sighting; port override keeps host on 127.0.0.1', async () => {
  const s = setup();
  s.data.port = 50000;
  await s.syncer.submit(conv('a'));
  await s.syncer.submit(conv('a', 'x'));
  const [c1, c2] = s.calls.map((c) => JSON.parse(c.init.body));
  assert.equal(c1.created_at, c2.created_at);
  assert.ok(c2.updated_at > c1.updated_at);
  assert.ok(s.calls.every((c) => c.url.startsWith('http://127.0.0.1:50000/')));
});

test('health: down when fetch throws', async () => {
  const s = setup({ responses: ['down'] });
  assert.equal((await s.syncer.status()).state, 'down');
});

test('no token: pairs with the daemon, stores the token, then sends', async () => {
  const tok = 'ab'.repeat(32);
  // Answer /v1/pair with a token, everything else 200.
  const calls = [];
  const data = { token: '' };
  const storage = {
    get: async (keys) => Object.fromEntries(keys.filter((k) => k in data).map((k) => [k, structuredClone(data[k])])),
    set: async (o) => Object.assign(data, structuredClone(o)),
  };
  const fetch = async (url, init) => {
    calls.push({ url, init });
    if (url.endsWith('/v1/pair')) return { status: 200, ok: true, json: async () => ({ token: tok }) };
    return { status: 200, ok: true };
  };
  const syncer = createSyncer({ fetch, storage });
  const r = await syncer.submit(conv('a'));
  assert.equal(r.ok, true);
  assert.equal(data.token, tok);
  assert.equal(calls[0].url, 'http://127.0.0.1:47823/v1/pair');
  assert.equal(calls[1].init.headers.Authorization, 'Bearer ' + tok);
});

test('no token and pairing closed: queues, as before', async () => {
  const data = { token: '' };
  const storage = {
    get: async (keys) => Object.fromEntries(keys.filter((k) => k in data).map((k) => [k, structuredClone(data[k])])),
    set: async (o) => Object.assign(data, structuredClone(o)),
  };
  const fetch = async () => ({ status: 403, ok: false, json: async () => ({ error: 'pairing is closed' }) });
  const syncer = createSyncer({ fetch, storage });
  const r = await syncer.submit(conv('a'));
  assert.equal(r.kind, 'no-token');
  assert.equal(r.queued, true);
  assert.equal(data.token, '');
});
