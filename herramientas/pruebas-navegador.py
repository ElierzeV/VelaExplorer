"""Prueba los guiones inyectados y las páginas internas en Chromium, con un WebView2 simulado."""
import json, tempfile, pathlib
from playwright.sync_api import sync_playwright
T = pathlib.Path(tempfile.gettempdir()); lee = lambda n: (T / n).read_text()
FALSO = """window.chrome=window.chrome||{};window.__env=[];const __o=[];chrome.webview={postMessage(m){__env.push(m)},addEventListener(t,f){__o.push(f)}};window.__recibe=d=>__o.forEach(f=>f({data:d}));"""
with sync_playwright() as p:
    b = p.chromium.launch(); errores = []
    # 1. Página con anuncios, con y sin doctype
    for doc in ['', '<!doctype html>']:
      c = b.new_context(); pg = c.new_page(); pg.on('pageerror', lambda e: errores.append(str(e)))
      c.route('**/*', lambda r: r.fulfill(content_type='text/html', headers={'Content-Security-Policy': "default-src 'self'; script-src 'self' 'unsafe-inline'"}, body=doc + '<body><div class="ad_banner">pub</div><p id=t>texto</p><script>document.adoptedStyleSheets=[];setTimeout(()=>{let d=document.createElement("div");d.innerHTML="<span id=AD_300>x</span>";document.body.append(d)},300)</script>'))
      c.add_init_script(FALSO); c.add_init_script(lee('vela-base.js'))
      pg.goto('https://ejemplo.es/'); pg.wait_for_timeout(900)
      env = pg.evaluate('__env'); cl = [x for m in env if m['v'] == 'c' for x in m['c']]; ids = [x for m in env if m['v'] == 'c' for x in m['i']]
      assert 'ad_banner' in cl and 'AD_300' in ids and 't' in ids, env
      pg.evaluate('d=>__recibe({v:"css",r:d})', lee('vela-css.txt') + 'p[[mal{x}\n')
      assert not pg.locator('.ad_banner').is_visible() and not pg.locator('#AD_300').is_visible() and pg.locator('#t').is_visible()
      assert pg.evaluate('navigator.globalPrivacyControl') is True
    print('ocultación genérica: bien')
    # 2. YouTube: el guion real elimina los anuncios de la respuesta del reproductor
    c = b.new_context(); pg = c.new_page(); pg.on('pageerror', lambda e: errores.append(str(e)))
    resp = json.dumps({'adPlacements': [{'a': 1}], 'playerAds': [1], 'adSlots': [1], 'videoDetails': {'title': 'v'}, 'playabilityStatus': {'status': 'OK'}, 'streamingData': {'formats': [1]}})
    def yt(r):
        if '/player' in r.request.url: return r.fulfill(content_type='application/json', body=resp)
        r.fulfill(content_type='text/html', body=f'<body><script>var ytInitialPlayerResponse={resp};</script>')
    c.route('**/*', yt); c.add_init_script(FALSO); c.add_init_script(lee('youtube.js'))
    pg.goto('https://www.youtube.com/watch?v=1'); pg.wait_for_timeout(300)
    ini = pg.evaluate('JSON.parse(JSON.stringify(ytInitialPlayerResponse))'); print('  inicial:', list(ini))
    f = pg.evaluate("fetch('/youtubei/v1/player?key=1',{method:'POST',body:'{}'}).then(r=>r.json())"); print('  fetch:', list(f))
    assert not ini.get('adPlacements') and not f.get('adPlacements') and ini.get('videoDetails') and f.get('videoDetails')
    pg.goto('https://otra.es/'); assert pg.evaluate('ytInitialPlayerResponse.adPlacements.length') == 1
    print('YouTube: bien; en otros sitios no actúa')
    # 3. Páginas internas con su CSP real
    for n in ['inicio', 'vacio', 'privada', 'historial']:
        c = b.new_context(viewport={'width': 1100, 'height': 640}, locale='es-ES'); pg = c.new_page()
        pg.on('pageerror', lambda e: errores.append(str(e))); pg.on('console', lambda m: errores.append(m.text) if m.type == 'error' else None)
        cab = dict(l.split(': ', 1) for l in lee(f'vela-{n}.cab').splitlines() if l)
        c.route('**/*', lambda r: r.fulfill(headers=cab, body=lee(f'vela-{n}.html'))); c.add_init_script(FALSO)
        pg.goto('https://vela.invalid/' + n); pg.screenshot(path=str(T / f'vela-{n}.png'))
        if n == 'inicio':
            pg.locator('.x').first.click(); assert pg.locator('.f').count() == 3
            pg.fill('#q', 'rust <b>'); pg.press('#q', 'Enter')
            assert pg.evaluate('__env') == [{'v': 'quitar', 'u': 'https://es.wikipedia.org/'}, {'v': 'ir', 't': 'rust <b>'}]
        if n == 'historial':
            pg.fill('#q', 'github'); assert pg.locator('.h:visible').count() == 1
            pg.click('#v'); assert pg.evaluate('__env') == [{'v': 'vaciar'}]
    print('páginas internas: bien'); print('errores:', errores); assert not errores
