// DOM -> Markdown/plain text, plus helpers shared by the site adapters.
// Works on any node that looks like a DOM node (nodeType, tagName, childNodes,
// getAttribute, textContent, closest/querySelector optional), so it runs in
// the browser and under jsdom.
(function (root) {
  const SKIP = new Set(['BUTTON', 'SVG', 'STYLE', 'SCRIPT', 'NOSCRIPT', 'TEXTAREA', 'INPUT', 'MAT-ICON', 'MAT-TOOLTIP']);
  const attr = (n, a) => (n.getAttribute ? n.getAttribute(a) : null) || '';
  const tag = (n) => (n.tagName || '').toUpperCase();
  const kids = (n) => Array.from(n.childNodes || []);
  const cls = (n) => ' ' + attr(n, 'class') + ' ';

  function codeLang(pre, code) {
    const m = /(?:^|\s)(?:language|lang)-([\w+#.-]+)/.exec((code && attr(code, 'class')) + ' ' + attr(pre, 'class'));
    if (m) return m[1];
    if (code && attr(code, 'data-language')) return attr(code, 'data-language');
    const deco = pre.closest && pre.closest('code-block'); // Gemini
    const label = deco && deco.querySelector('.code-block-decoration > span');
    return label ? label.textContent.trim().toLowerCase() : '';
  }

  function render(n, o) {
    if (n.nodeType === 3) {
      const t = n.nodeValue || '';
      return o.preserve ? t : t.replace(/\s+/g, ' ');
    }
    if (n.nodeType !== 1) return '';
    const t = tag(n);
    if (SKIP.has(t) || n.hasAttribute('hidden') || attr(n, 'aria-hidden') === 'true' && !cls(n).includes(' katex ')) return '';
    if (cls(n).includes(' code-block-decoration ')) return ''; // Gemini language/copy header
    if (cls(n).includes(' katex ')) {
      const a = n.querySelector('annotation[encoding="application/x-tex"]');
      return a ? '$' + a.textContent + '$' : '';
    }
    if (attr(n, 'data-math')) return '$' + attr(n, 'data-math') + '$';
    const inner = () => kids(n).map((c) => render(c, o)).join('');
    const blk = (s) => '\n\n' + s.trim() + '\n\n';
    switch (t) {
      case 'BR': return '\n';
      case 'HR': return blk('---');
      case 'PRE': {
        const code = n.querySelector('code');
        const text = (code || n).textContent.replace(/\n$/, '');
        return '\n\n```' + codeLang(n, code) + '\n' + text + '\n```\n\n';
      }
      case 'CODE': return '`' + n.textContent + '`';
      case 'STRONG': case 'B': return inner().trim() ? '**' + inner().trim() + '**' : '';
      case 'EM': case 'I': return inner().trim() ? '*' + inner().trim() + '*' : '';
      case 'A': {
        const href = attr(n, 'href'), txt = inner().trim();
        return href && txt && /^https?:/.test(href) && txt !== href ? `[${txt}](${href})` : txt;
      }
      case 'H1': case 'H2': case 'H3': case 'H4': case 'H5': case 'H6':
        return blk('#'.repeat(+t[1]) + ' ' + inner().trim());
      case 'BLOCKQUOTE':
        return blk(tidy(inner()).split('\n').map((l) => '> ' + l).join('\n'));
      case 'UL': case 'OL': {
        const ol = t === 'OL';
        const start = parseInt(attr(n, 'start'), 10) || 1;
        const items = kids(n).filter((c) => tag(c) === 'LI').map((li, i) => {
          const m = ol ? `${start + i}. ` : '- ';
          const lines = tidy(render(li, o)).replace(/\n\n(?=(?:- |\d+\. ))/g, '\n').split('\n');
          return m + lines[0] + lines.slice(1).map((l) => '\n' + (l ? ' '.repeat(m.length) + l : l)).join('');
        });
        return blk(items.join('\n'));
      }
      case 'TABLE': {
        const rows = Array.from(n.querySelectorAll('tr')).map((tr) =>
          Array.from(tr.children).map((c) => tidy(render(c, o)).replace(/\n+/g, ' ').replace(/\|/g, '\\|')));
        if (!rows.length) return '';
        const out = rows.map((r) => '| ' + r.join(' | ') + ' |');
        out.splice(1, 0, '| ' + rows[0].map(() => '---').join(' | ') + ' |');
        return blk(out.join('\n'));
      }
      case 'P': case 'DIV': case 'SECTION': case 'ARTICLE': case 'LI': case 'TR': case 'MESSAGE-CONTENT':
        return blk(inner());
      default: return inner();
    }
  }

  // Collapse blank-line runs and trim trailing spaces, but never inside ``` fences.
  function tidy(s) {
    return s.split(/(```[^\n]*\n[\s\S]*?\n```)/).map((part, i) =>
      i % 2 ? part : part.replace(/[ \t]+\n/g, '\n').replace(/\n{3,}/g, '\n\n')).join('').trim();
  }

  // opts.preserve: keep the node's own whitespace (user bubbles are pre-wrap).
  function toMarkdown(node, opts) {
    return tidy(render(node, opts || {}));
  }

  function pathId(pathname, re) {
    const m = re.exec(pathname || '');
    return m ? m[1] : null;
  }

  function stripTitle(t, re) {
    const s = (t || '').replace(re, '').trim();
    return s;
  }

  function buildConversation({ source, id, title, model, messages, now }) {
    if (!id || !messages.length) return null;
    const t = title || messages[0].text.split('\n')[0].slice(0, 80) || 'Untitled';
    const ts = now == null ? Date.now() : now;
    return {
      source, external_id: id, title: t, model: model || null,
      created_at: ts, updated_at: ts,
      messages: messages.map((m) => ({ role: m.role, text: m.text, created_at: null })),
    };
  }

  const api = { toMarkdown, tidy, pathId, stripTitle, buildConversation };
  if (typeof module === 'object' && module.exports) module.exports = api;
  else { root.Attic = root.Attic || {}; root.Attic.convert = api; }
})(globalThis);
