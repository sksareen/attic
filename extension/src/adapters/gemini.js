// gemini.google.com adapter. Everything that can break when the site changes is in SELECTORS.
(function (root) {
  const C = typeof require === 'function' ? require('../convert.js') : root.Attic.convert;

  const SELECTORS = {
    // Angular custom elements; the tag names have been stable (confidence: medium-high).
    user: 'user-query',
    userText: '.query-text',
    assistant: 'model-response',
    // Rendered answer; fall back to the whole model-response (medium).
    assistantBody: 'message-content .markdown, .model-response-text, message-content',
    // Selected chat in the side nav (low-medium); falls back to document.title / first prompt.
    title: '.conversation.selected .conversation-title, [data-test-id="conversation"].selected .conversation-title',
    // Stop button while generating (low).
    streaming: 'button.stop, button[aria-label*="Stop" i]',
    // /app/<hex id>, /gem/<gem>/<hex id>, /u/1/app/<id> (high for /app/).
    idPath: /\/(?:app|gem\/[^/]+)\/([0-9a-fA-F]{8,})/,
    titleSuffix: /\s*[-–|]\s*(?:Google )?Gemini\s*$/,
  };

  function extract(doc, loc, now) {
    const id = C.pathId(loc.pathname, SELECTORS.idPath);
    const messages = [];
    for (const n of doc.querySelectorAll(SELECTORS.user + ', ' + SELECTORS.assistant)) {
      const user = n.matches(SELECTORS.user);
      const body = n.querySelector(user ? SELECTORS.userText : SELECTORS.assistantBody) || n;
      const text = C.toMarkdown(body);
      if (text) messages.push({ role: user ? 'user' : 'assistant', text: user ? text.replace(/^You said\s*/i, '') : text });
    }
    const el = doc.querySelector(SELECTORS.title);
    let title = el ? el.textContent.trim() : C.stripTitle(doc.title, SELECTORS.titleSuffix);
    if (/^(Google )?Gemini$/i.test(title)) title = '';
    return C.buildConversation({ source: 'gemini', id, title, model: null, messages, now });
  }

  const adapter = {
    source: 'gemini', hosts: ['gemini.google.com'], SELECTORS, extract,
    isStreaming: (doc) => !!doc.querySelector(SELECTORS.streaming),
  };
  if (typeof module === 'object' && module.exports) module.exports = adapter;
  else { root.Attic = root.Attic || {}; (root.Attic.adapters = root.Attic.adapters || []).push(adapter); }
})(globalThis);
