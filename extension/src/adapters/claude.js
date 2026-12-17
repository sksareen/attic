// claude.ai adapter. Everything that can break when the site changes is in SELECTORS.
(function (root) {
  const C = typeof require === 'function' ? require('../convert.js') : root.Attic.convert;

  const SELECTORS = {
    // data-testid="user-message" (confidence: high-ish).
    user: '[data-testid="user-message"]',
    // Assistant replies: .font-claude-message (older) / .font-claude-response (newer) (medium).
    // Nested .font-claude-response-body inside a response is NOT matched separately by :not().
    assistant: '.font-claude-message, .font-claude-response, [data-testid="assistant-message"]',
    // Streaming flag on the reply wrapper (low-medium).
    streaming: '[data-is-streaming="true"]',
    // Optional title element; falls back to document.title (low-medium).
    title: '[data-testid="chat-title-button"]',
    idPath: /\/chat\/([0-9a-fA-F-]{8,})/,
    titleSuffix: /\s*[-–|]\s*Claude\s*$/,
  };

  function extract(doc, loc, now) {
    const id = C.pathId(loc.pathname, SELECTORS.idPath);
    const sel = SELECTORS.user + ', ' + SELECTORS.assistant;
    const messages = [];
    for (const n of doc.querySelectorAll(sel)) {
      // Skip a match nested inside another match (e.g. response-body inside response).
      if (n.parentElement && n.parentElement.closest(sel)) continue;
      const user = n.matches(SELECTORS.user);
      const text = C.toMarkdown(n, { preserve: user });
      if (text) messages.push({ role: user ? 'user' : 'assistant', text });
    }
    const el = doc.querySelector(SELECTORS.title);
    let title = el ? el.textContent.trim() : C.stripTitle(doc.title, SELECTORS.titleSuffix);
    if (/^Claude$/i.test(title)) title = '';
    return C.buildConversation({ source: 'claude', id, title, model: null, messages, now });
  }

  const adapter = {
    source: 'claude', hosts: ['claude.ai'], SELECTORS, extract,
    isStreaming: (doc) => !!doc.querySelector(SELECTORS.streaming),
  };
  if (typeof module === 'object' && module.exports) module.exports = adapter;
  else { root.Attic = root.Attic || {}; (root.Attic.adapters = root.Attic.adapters || []).push(adapter); }
})(globalThis);
