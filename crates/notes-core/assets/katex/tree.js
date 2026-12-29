globalThis.notesMath = (function () {
  const NUMBERS = ['height', 'depth', 'maxFontSize', 'italic', 'skew', 'width'];
  const TEXTS = ['text', 'pathName', 'alternate', 'href', 'src', 'alt'];
  const well = (value) => String(value).toWellFormed();
  const kindOf = (n) => {
    if ('pathName' in n) return 'path';
    if ('href' in n) return 'anchor';
    if ('src' in n && 'alt' in n) return 'img';
    if ('text' in n) return 'symbol';
    if ('classes' in n && 'attributes' in n) return 'span';
    if ('children' in n && 'attributes' in n) return 'svg';
    if ('attributes' in n) return 'line';
    return 'fragment';
  };
  const strings = (map) => {
    const out = {};
    for (const key of Object.keys(map || {})) if (map[key] !== undefined && map[key] !== null) out[well(key)] = well(map[key]);
    return out;
  };
  const flat = (root) => {
    const nodes = [];
    const stack = [[root, -1]];
    while (stack.length) {
      const [n, parent] = stack.pop();
      const at = nodes.length;
      const out = { kind: kindOf(n) };
      if (Array.isArray(n.classes)) out.classes = n.classes.filter((c) => c !== undefined && c !== null).map(well);
      if (n.style) out.style = strings(n.style);
      if (n.attributes) out.attributes = strings(n.attributes);
      for (const key of NUMBERS) if (typeof n[key] === 'number') out[key] = n[key];
      for (const key of TEXTS) if (typeof n[key] === 'string') out[key] = well(n[key]);
      if (out.kind === 'path' && typeof n.toMarkup === 'function') {
        const found = /\sd="([^"]*)"/.exec(n.toMarkup());
        if (found) out.data = well(found[1]);
      }
      out.children = [];
      nodes.push(out);
      if (parent >= 0) nodes[parent].children.push(at);
      const kids = Array.isArray(n.children) ? n.children : [];
      for (let i = kids.length - 1; i >= 0; i--) stack.push([kids[i], at]);
    }
    return nodes;
  };
  const thrown = (err) => well(err instanceof Error ? err.message : String(err));
  const layout = (tex, display, options) => {
    try {
      return JSON.stringify({ nodes: flat(katex.__renderToDomTree(tex, Object.assign({}, options, { displayMode: display, output: 'html' }))) });
    } catch (err) {
      if (err === null) throw err;
      return JSON.stringify({ threw: thrown(err) });
    }
  };
  const error = (tex, options) => {
    try {
      katex.renderToString(tex, Object.assign({}, options, { throwOnError: true }));
      return null;
    } catch (err) {
      if (err === null) throw err;
      return thrown(err);
    }
  };
  const html = (tex, display, options) => katex.renderToString(tex, Object.assign({}, options, { displayMode: display }));
  return { layout, error, html, kindOf };
})();
