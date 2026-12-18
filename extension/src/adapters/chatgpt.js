// chatgpt.com adapter. Everything that can break when the site changes is in SELECTORS.
(function (root) {
  const C = typeof require === 'function' ? require('../convert.js') : root.Attic.convert;

  const SELECTORS = {
    // data-message-author-role has been stable for 2+ years (confidence: high).
    message: '[data-message-author-role]',
    roleAttr: 'data-message-author-role',
    // Rendered assistant markdown container (medium: Tailwind-ish class, falls back to the message node).
    assistantBody: '.markdown',
    // User text is a pre-wrap div (medium; falls back to the message node).
    userBody: '.whitespace-pre-wrap',
    // Model slug on assistant messages (medium).
    modelAttr: 'data-message-model-slug',
    // Present only while a reply streams (medium).
    streaming: '[data-testid="stop-button"]',
    // Conversation URL: /c/<uuid>, also /g/<gpt>/c/<uuid> and /c/<uuid> under projects (high).
    idPath: /\/c\/([0-9a-fA-F-]{8,})/,
    titleSuffix: /\s*[|\-–]\s*ChatGPT\s*$/,
  };

  function extract(doc, loc, now) {
    const id = C.pathId(loc.pathname, SELECTORS.idPath);
    let model = null;
    const messages = [];
    for (const n of doc.querySelectorAll(SELECTORS.message)) {
      const role = n.getAttribute(SELECTORS.roleAttr);
      if (role !== 'user' && role !== 'assistant') continue; // skip tool/system
      const user = role === 'user';
      const body = n.querySelector(user ? SELECTORS.userBody : SELECTORS.assistantBody) || n;
      const text = C.toMarkdown(body, { preserve: user });
      if (!text) continue;
      if (!user && n.getAttribute(SELECTORS.modelAttr)) model = n.getAttribute(SELECTORS.modelAttr);
      messages.push({ role, text });
    }
    let title = C.stripTitle(doc.title, SELECTORS.titleSuffix);
    if (/^ChatGPT$/i.test(title)) title = '';
    return C.buildConversation({ source: 'chatgpt', id, title, model, messages, now });
  }

  const adapter = {
    source: 'chatgpt', hosts: ['chatgpt.com'], SELECTORS, extract,
    isStreaming: (doc) => !!doc.querySelector(SELECTORS.streaming),
  };
  if (typeof module === 'object' && module.exports) module.exports = adapter;
  else { root.Attic = root.Attic || {}; (root.Attic.adapters = root.Attic.adapters || []).push(adapter); }
})(globalThis);
