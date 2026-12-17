const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { JSDOM } = require('jsdom');

function load(name, url) {
  const html = fs.readFileSync(path.join(__dirname, 'fixtures', name + '.html'), 'utf8');
  const { window } = new JSDOM(html, { url });
  return { doc: window.document, loc: window.location };
}
const adapter = (n) => require(`../src/adapters/${n}.js`);

test('chatgpt: roles, order, text, code, lists, title, model', () => {
  const { doc, loc } = load('chatgpt', 'https://chatgpt.com/c/6760a1b2-1111-2222-3333-444455556666');
  const c = adapter('chatgpt').extract(doc, loc, 1000);
  assert.equal(c.source, 'chatgpt');
  assert.equal(c.external_id, '6760a1b2-1111-2222-3333-444455556666');
  assert.equal(c.title, 'Sorting in Rust');
  assert.equal(c.model, 'gpt-5');
  assert.deepEqual(c.messages.map((m) => m.role), ['user', 'assistant']);
  assert.equal(c.messages[0].text, 'How do I sort a Vec?\nKeep it short.');
  assert.equal(c.messages[1].text, [
    'Use `sort`:', '', '```rust', 'let mut v = vec![3, 1, 2];', '', 'v.sort();', '```', '',
    '- stable: `sort`', '- unstable: `sort_unstable`', '  1. faster', '',
    'See [the docs](https://doc.rust-lang.org/std/).',
  ].join('\n'));
  assert.equal(c.messages[1].text.includes('Copy code'), false);
  assert.equal(c.created_at, 1000);
});

test('claude: user/assistant markers, code, headings, title', () => {
  const { doc, loc } = load('claude', 'https://claude.ai/chat/aaaa1111-bbbb-2222-cccc-333344445555');
  const c = adapter('claude').extract(doc, loc, 5);
  assert.equal(c.source, 'claude');
  assert.equal(c.external_id, 'aaaa1111-bbbb-2222-cccc-333344445555');
  assert.equal(c.title, 'Parse CSV');
  assert.deepEqual(c.messages.map((m) => m.role), ['user', 'assistant']);
  assert.equal(c.messages[0].text, 'Write a CSV parser in Python');
  assert.equal(c.messages[1].text, [
    'Here is one:', '', '```python', 'import csv', 'rows = list(csv.reader(f))', '```', '',
    '## Notes', '', '1. Handles quotes', '2. Streams lazily',
  ].join('\n'));
});

test('gemini: custom elements, language label, sidebar title', () => {
  const { doc, loc } = load('gemini', 'https://gemini.google.com/app/c0ffee1234abcd');
  const c = adapter('gemini').extract(doc, loc, 5);
  assert.equal(c.source, 'gemini');
  assert.equal(c.external_id, 'c0ffee1234abcd');
  assert.equal(c.title, 'Bread recipe');
  assert.deepEqual(c.messages.map((m) => m.role), ['user', 'assistant']);
  assert.equal(c.messages[0].text, 'Give me a simple bread recipe');
  assert.equal(c.messages[1].text, [
    'Sure! You need:', '', '- 500 g flour', '- 350 ml water', '',
    '```bash', 'oven --preheat 230', 'bake 40', '```', '', '**Enjoy** it.',
  ].join('\n'));
});

test('no id in URL or no messages gives null', () => {
  const a = load('chatgpt', 'https://chatgpt.com/');
  assert.equal(adapter('chatgpt').extract(a.doc, a.loc), null);
  const b = new JSDOM('<body></body>', { url: 'https://claude.ai/chat/aaaa1111-bbbb' }).window;
  assert.equal(adapter('claude').extract(b.document, b.location), null);
});

test('title falls back to first prompt line when the page has none', () => {
  const w = new JSDOM('<title>ChatGPT</title><div data-message-author-role="user"><div class="whitespace-pre-wrap">Hello there</div></div>',
    { url: 'https://chatgpt.com/c/abcdef12-0000' }).window;
  assert.equal(adapter('chatgpt').extract(w.document, w.location).title, 'Hello there');
});
