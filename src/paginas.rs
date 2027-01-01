//! Páginas internas. Se sirven desde el propio programa en `https://vela.invalid/`,
//! un dominio reservado que nunca existe en Internet.
use crate::datos::Enlace;
use std::hash::{BuildHasher, Hasher};

pub const ORIGEN: &str = "https://vela.invalid/";
pub const INICIO: &str = "https://vela.invalid/";
pub const HISTORIAL: &str = "https://vela.invalid/historial";

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

fn corto(u: &str) -> &str {
    u.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.").trim_end_matches('/')
}

const ESTILO: &str = "
:root{color-scheme:dark}*{box-sizing:border-box}
body{margin:0;background:#1b1e24;color:#e6e8ec;font:15px/1.45 'Segoe UI Variable Text','Segoe UI',system-ui,sans-serif}
main{max-width:860px;margin:0 auto;padding:12vh 24px 48px}
main.lista{padding-top:40px}
form{display:flex}
input{flex:1;height:48px;padding:0 18px;border:1px solid #3a404b;border-radius:10px;background:#262a32;color:inherit;font:inherit;font-size:16px;outline:0}
input:focus{border-color:#e9a84c}
h1{font-size:24px;font-weight:600;margin:0 0 20px}h2{font-size:14px;font-weight:600;color:#a4abb8;margin:36px 0 10px}
.favs{display:grid;grid-template-columns:repeat(auto-fill,minmax(190px,1fr));gap:10px}
.f{position:relative;display:block;padding:12px 34px 12px 14px;border-radius:8px;background:#262a32;color:inherit;text-decoration:none}
.f:hover,.f:focus-visible{background:#30353f}
.f b,.f span,.h b,.h span{display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.f b,.h b{font-weight:500}.f span,.h span,.nota{color:#a4abb8;font-size:13px}
.x{position:absolute;right:6px;top:8px;width:26px;height:26px;border:0;border-radius:6px;background:none;color:#a4abb8;font-size:16px;cursor:pointer}
.x:hover{background:#414855;color:#fff}
.h{display:grid;grid-template-columns:minmax(0,1fr) auto;gap:0 16px;padding:9px 12px;border-radius:8px;color:inherit;text-decoration:none}
.h:hover,.h:focus-visible{background:#262a32}.h time{color:#a4abb8;font-size:13px;grid-row:1/3;grid-column:2;align-self:center}
.barra{display:flex;gap:10px;margin-bottom:18px}.barra button{height:48px;padding:0 18px;border:1px solid #3a404b;border-radius:10px;background:none;color:inherit;font:inherit;cursor:pointer}
.barra button:hover{background:#262a32}
.nota{margin-top:40px}:focus-visible{outline:2px solid #e9a84c;outline-offset:2px}input:focus-visible{outline:0}
";

fn marco(titulo: &str, cuerpo: &str, guion: &str) -> (String, String) {
    let n = format!("{:016x}", std::collections::hash_map::RandomState::new().build_hasher().finish());
    let html = format!(
        "<!doctype html><html lang=es><meta charset=utf-8><title>{titulo}</title><style nonce={n}>{ESTILO}</style>{cuerpo}<script nonce={n}>{guion}</script></html>"
    );
    let cab = format!(
        "Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nX-Frame-Options: DENY\r\nContent-Security-Policy: default-src 'none'; style-src 'nonce-{n}'; script-src 'nonce-{n}'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'"
    );
    (html, cab)
}

/// Página de inicio: HTML y cabeceras.
pub fn inicio(favs: &[Enlace], bloqueados: u64, privada: bool) -> (String, String) {
    let mut c = String::from("<main><form id=b><input id=q aria-label='Buscar o escribir una dirección' placeholder='Buscar o escribir una dirección' autocomplete=off></form>");
    if privada {
        c += "<h2>Pestaña privada</h2><div>No se guarda el historial. Las cookies y los datos se borran al cerrar la última pestaña privada. Tu proveedor de Internet y las webs que visites aún pueden ver tu actividad.</div>";
    } else if favs.is_empty() {
        c += "<h2>Favoritos</h2><div class=nota>Aún no tienes favoritos. Pulsa la estrella de la barra para guardar una página o impórtalos de Brave desde el menú.</div>";
    } else {
        c += "<h2>Favoritos</h2><div class=favs>";
        for f in favs {
            let u = esc(&f.url);
            c += &format!("<div class=c><a class=f href=\"{u}\"><b>{}</b><span>{}</span><button class=x data-u=\"{u}\" title=Quitar aria-label=\"Quitar {0}\">×</button></a></div>", esc(&f.titulo), esc(corto(&f.url)));
        }
        c += "</div>";
    }
    if bloqueados > 0 && !privada {
        c += &format!("<div class=nota>{} anuncios y rastreadores bloqueados desde que usas Vela.</div>", miles(bloqueados));
    }
    c += "</main>";
    marco(
        "Nueva pestaña",
        &c,
        "const m=o=>chrome.webview.postMessage(o);b.onsubmit=e=>{e.preventDefault();if(q.value.trim())m({v:'ir',t:q.value})};
document.onclick=e=>{const x=e.target.closest('.x');if(!x)return;e.preventDefault();m({v:'quitar',u:x.dataset.u});x.closest('.c').remove()}",
    )
}

pub fn historial(h: &[Enlace]) -> (String, String) {
    let mut c = String::from("<main class=lista><h1>Historial</h1><div class=barra><input id=q aria-label='Filtrar historial' placeholder='Filtrar por título o dirección'><button id=v>Borrar historial</button></div><div id=l>");
    if h.is_empty() {
        c += "<div class=nota>El historial está vacío.</div>";
    }
    for e in h.iter().rev().take(2000) {
        let t = if e.titulo.is_empty() { corto(&e.url) } else { &e.titulo };
        c += &format!("<a class=h href=\"{}\"><b>{}</b><span>{}</span><time data-t={}></time></a>", esc(&e.url), esc(t), esc(corto(&e.url)), e.cuando);
    }
    c += "</div></main>";
    marco(
        "Historial",
        &c,
        "const f=new Intl.DateTimeFormat('es',{day:'numeric',month:'short',hour:'2-digit',minute:'2-digit'});
for(const t of document.querySelectorAll('time'))t.textContent=f.format(t.dataset.t*1000);
q.oninput=()=>{const s=q.value.toLowerCase();for(const a of document.querySelectorAll('.h'))a.style.display=(a.textContent+a.href).toLowerCase().includes(s)?'':'none'};
v.onclick=()=>chrome.webview.postMessage({v:'vaciar'})",
    )
}

pub fn miles(n: u64) -> String {
    let s = n.to_string();
    let mut r = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            r.push('.');
        }
        r.push(c);
    }
    r
}

#[cfg(test)]
mod pruebas {
    use super::*;
    #[test]
    fn escapa() {
        let f = [Enlace { url: "https://a.es/\"><script>x".into(), titulo: "<img onerror=1>".into(), cuando: 0, grupo: None }];
        let h = inicio(&f, 0, false).0 + &historial(&f).0;
        assert!(!h.contains("<img") && !h.contains("<script>x"));
        assert_eq!(miles(1234567), "1.234.567");
        assert_eq!(miles(12), "12");
    }
}
