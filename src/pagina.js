(() => {
  if (location.hostname === 'vela.invalid') return;
  try { Object.defineProperty(Navigator.prototype, 'globalPrivacyControl', { get: () => true, configurable: true, enumerable: true }); } catch (e) {}
  if (window !== window.top || !window.chrome || !chrome.webview) return;
  const w = chrome.webview, enviar = w.postMessage.bind(w);
  // Con texto a medio escribir, la pestaña no se descarga de memoria.
  addEventListener('input', e => { if (e.isTrusted) enviar({ v: 'd' }); }, { capture: true, once: true, passive: true });
  addEventListener('auxclick', e => { if (e.isTrusted && e.button === 1) enviar({ v: 'm' }); }, { capture: true, passive: true });
  const vistos = new Set(), hoja = new CSSStyleSheet();
  let clases = [], ids = [], t = 0;
  const nota = (s, lista, p) => { if (s && s.length < 200 && !vistos.has(p + s) && vistos.size < 50000) { vistos.add(p + s); lista.push(s); } };
  const mirar = n => { if (typeof n.id === 'string') nota(n.id, ids, '#'); if (n.classList) for (const c of n.classList) nota(c, clases, '.'); };
  const mandar = () => {
    t = 0;
    if (clases.length || ids.length) { enviar({ v: 'c', c: clases, i: ids }); clases = []; ids = []; }
  };
  const pronto = () => { if (!t && (clases.length || ids.length)) t = setTimeout(mandar, 120); };
  w.addEventListener('message', e => {
    if (!e.data || e.data.v !== 'css') return;
    // Sin doctype, Chromium no casa #ID ni .Clase con mayúsculas en estas hojas; los atributos sí.
    const raro = document.compatMode === 'BackCompat';
    for (let r of e.data.r.split('\n')) {
      if (raro) r = r.replace(/^([.#])([\w-]+)\{/, (_, t, n) => (t === '#' ? `[id="${n}"]{` : `[class~="${n}"]{`));
      if (r) try { hoja.insertRule(r, hoja.cssRules.length); } catch (x) {}
    }
    if (!document.adoptedStyleSheets.includes(hoja)) document.adoptedStyleSheets = [...document.adoptedStyleSheets, hoja];
  });
  new MutationObserver(ms => {
    for (const m of ms) {
      if (m.type === 'attributes') { mirar(m.target); continue; }
      for (const n of m.addedNodes) if (n.nodeType === 1) { mirar(n); if (n.firstElementChild) for (const h of n.querySelectorAll('[id],[class]')) mirar(h); }
    }
    pronto();
  }).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ['class', 'id'] });
})();
