//! Motor de bloqueo: adblock-rust (Brave) con las listas y scriptlets de uBlock Origin.
use adblock::{
    lists::{FilterSet, ParseOptions},
    request::Request,
    resources::{PermissionMask, Resource},
    Engine,
};
use base64::{prelude::BASE64_STANDARD, Engine as _};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use std::{
    collections::HashSet,
    io::{Read, Write},
};

pub struct Lista {
    pub url: &'static str,
    /// Solo las listas de uBlock Origin pueden usar scriptlets con permisos amplios.
    confianza: bool,
}

const fn ubo(url: &'static str) -> Lista {
    Lista { url, confianza: true }
}
const fn otra(url: &'static str) -> Lista {
    Lista { url, confianza: false }
}

pub const LISTAS: &[Lista] = &[
    ubo("https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/filters.txt"),
    ubo("https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/privacy.txt"),
    ubo("https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/quick-fixes.txt"),
    ubo("https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/unbreak.txt"),
    ubo("https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/badware.txt"),
    ubo("https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/annoyances-cookies.txt"),
    otra("https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/thirdparties/easylist/easylist.txt"),
    otra("https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/thirdparties/easylist/easyprivacy.txt"),
    otra("https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/thirdparties/easylist/easylist-cookies.txt"),
    otra("https://raw.githubusercontent.com/AdguardTeam/FiltersRegistry/master/filters/filter_9_Spanish/filter.txt"),
];

static MOTOR_INICIAL: &[u8] = include_bytes!("../recursos/motor.dat.gz");
static SCRIPTLETS: &[u8] = include_bytes!("../recursos/scriptlets.json.gz");

pub fn comprimir(b: &[u8]) -> Vec<u8> {
    let mut e = GzEncoder::new(Vec::new(), Compression::best());
    e.write_all(b).unwrap();
    e.finish().unwrap()
}

pub fn descomprimir(b: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut v = Vec::new();
    GzDecoder::new(b).read_to_end(&mut v)?;
    Ok(v)
}

/// Resuelve `!#if` e `!#include` como lo haría uBlock Origin en un Chromium de escritorio.
pub fn preprocesar(url: &str, texto: &str, bajar: &mut dyn FnMut(&str) -> Result<String, String>, nivel: u8) -> Result<String, String> {
    let mut sal = String::with_capacity(texto.len());
    // (activo, activo_en_el_padre)
    let mut pila: Vec<(bool, bool)> = vec![];
    for l in texto.lines() {
        let activo = pila.last().is_none_or(|p| p.0);
        if let Some(c) = l.strip_prefix("!#if ") {
            pila.push((activo && condicion(c.trim()), activo));
        } else if l.starts_with("!#else") {
            if let Some(p) = pila.last_mut() {
                p.0 = p.1 && !p.0;
            }
        } else if l.starts_with("!#endif") {
            pila.pop();
        } else if activo {
            match l.strip_prefix("!#include ") {
                Some(f) => {
                    let f = f.trim();
                    // Solo ficheros hermanos, nunca otra ruta u otro servidor.
                    if nivel == 0 && !f.contains("..") && !f.contains(':') && !f.starts_with('/') {
                        let base = &url[..url.rfind('/').map_or(0, |i| i + 1)];
                        let u = format!("{base}{f}");
                        let t = bajar(&u)?;
                        sal.push_str(&preprocesar(&u, &t, bajar, nivel + 1)?);
                    }
                }
                None => {
                    sal.push_str(l);
                    sal.push('\n');
                }
            }
        }
    }
    Ok(sal)
}

fn condicion(c: &str) -> bool {
    let c = c.trim();
    let c = if c.starts_with('(') && c.ends_with(')') { &c[1..c.len() - 1] } else { c };
    if c.contains("||") {
        return c.split("||").any(condicion);
    }
    if c.contains("&&") {
        return c.split("&&").all(condicion);
    }
    match c.strip_prefix('!') {
        Some(r) => !condicion(r),
        None => matches!(c.trim(), "ext_ublock" | "env_chromium" | "cap_user_stylesheet" | "true"),
    }
}

/// `adblock-rust` descarta las reglas con `denyallow` («bloquea todo salvo estos dominios»).
/// Se convierten en la misma regla sin esa opción más una excepción por dominio.
/// No se exceptúan los dominios que ya bloquea otra regla: `denyallow` no los permite.
fn sin_denyallow(l: &str, bloqueado: &dyn Fn(&str) -> bool) -> Option<Vec<String>> {
    let (patron, opciones) = l.trim().rsplit_once('$')?;
    // Sin sitios concretos, las excepciones valdrían para toda la web.
    if l.starts_with('!') || l.starts_with("@@") || !matches!(patron, "" | "*") || !opciones.split(',').any(|o| o.starts_with("domain=") || o.starts_with("from=")) {
        return None;
    }
    let permitidos = opciones.split(',').find_map(|o| o.strip_prefix("denyallow="))?;
    let quedan: Vec<&str> = opciones.split(',').filter(|o| !o.starts_with("denyallow=") && *o != "important" && !o.trim_matches('_').is_empty()).collect();
    let quedan = quedan.join(",");
    let mut r = vec![format!("*${quedan}")];
    if !opciones.split(',').any(|o| o == "badfilter") {
        r.extend(permitidos.split('|').filter(|h| !bloqueado(h)).map(|h| format!("@@||{h}^${quedan}")));
    }
    Some(r)
}

/// Descarga y compila todas las listas. Si falla alguna, no se devuelve nada a medias.
pub fn compilar(bajar: &mut dyn FnMut(&str) -> Result<String, String>) -> Result<Vec<u8>, String> {
    let mut fs = FilterSet::new(false);
    let mut denyallow: Vec<String> = vec![];
    for l in LISTAS {
        let t = bajar(l.url)?;
        if t.len() < 5_000 || t.trim_start().starts_with('<') || !t.contains("\n!") {
            return Err(format!("contenido inesperado en {}", l.url));
        }
        let t = preprocesar(l.url, &t, bajar, 0)?;
        denyallow.extend(t.lines().filter(|l| l.contains("denyallow=")).map(str::to_owned));
        fs.add_filter_list(
            t,
            ParseOptions {
                permissions: PermissionMask::from_bits(l.confianza as u8),
                ..Default::default()
            },
        );
    }
    if !denyallow.is_empty() {
        let previo = Engine::new_with_filter_set(fs.clone());
        let bloqueado = |h: &str| Request::new(&format!("https://{h}/"), "https://ejemplo.invalid/", "script", "GET").is_ok_and(|p| previo.check_network_request(&p).should_block());
        let reglas: Vec<String> = denyallow.iter().filter_map(|l| sin_denyallow(l, &bloqueado)).flatten().collect();
        fs.add_filter_list(reglas.join("\n"), ParseOptions::default());
    }
    Ok(Engine::new_with_filter_set(fs).serialize())
}

/// Lo que hay que inyectar en un host concreto.
pub struct Cosmetica {
    pub guion: Option<String>,
    pub sin_genericas: bool,
    pub excepciones: HashSet<String>,
}

pub enum Decision {
    Permitir,
    Bloquear,
    /// Sustituir por un recurso inocuo: tipo MIME y contenido.
    Sustituir(String, Vec<u8>),
}

pub struct Motor(Engine);

impl Motor {
    /// Carga las listas guardadas y, si no valen, las que trae el programa.
    pub fn cargar(guardado: Option<Vec<u8>>) -> Motor {
        let mut e = Engine::default();
        let ok = guardado.is_some_and(|d| e.deserialize(&d).is_ok());
        if !ok {
            e = Engine::default();
            let d = descomprimir(MOTOR_INICIAL).expect("listas integradas dañadas");
            e.deserialize(&d).expect("listas integradas incompatibles");
        }
        let r: Vec<Resource> = serde_json::from_slice(&descomprimir(SCRIPTLETS).expect("scriptlets dañados")).expect("scriptlets no válidos");
        e.use_resources(r);
        Motor(e)
    }

    pub fn decidir(&self, uri: &str, pagina: &str, tipo: &str, metodo: &str) -> Decision {
        let Ok(p) = Request::new(uri, pagina, tipo, metodo) else {
            return Decision::Permitir;
        };
        let r = self.0.check_network_request(&p);
        if !r.should_block() {
            return Decision::Permitir;
        }
        if let Some((mime, datos)) = r.redirect.as_deref().and_then(data_url) {
            return Decision::Sustituir(mime, datos);
        }
        Decision::Bloquear
    }

    /// Dirección de página sin parámetros de rastreo según las listas (`$removeparam`).
    pub fn limpiar(&self, uri: &str) -> Option<String> {
        let p = Request::new(uri, uri, "document", "GET").ok()?;
        self.0.check_network_request(&p).rewritten_url.filter(|n| n != uri)
    }

    pub fn cosmetica(&self, uri: &str, host: &str) -> Cosmetica {
        let r = self.0.url_cosmetic_resources(uri);
        let mut css: Vec<&str> = r.hide_selectors.iter().map(String::as_str).collect();
        css.sort_unstable();
        let mut estilos: Vec<String> = css.iter().map(|s| format!("{s}{{display:none!important}}")).collect();
        for a in &r.procedural_actions {
            let f = serde_json::from_str::<adblock::cosmetic_filter_cache::ProceduralOrActionFilter>(a);
            if let Some((sel, estilo)) = f.ok().and_then(|f| f.as_css()) {
                estilos.push(format!("{sel}{{{estilo}}}"));
            }
        }
        let guion = (!estilos.is_empty() || !r.injected_script.is_empty()).then(|| {
            let mut s = format!("(()=>{{if(location.hostname!=={})return;\n", json(host));
            if !estilos.is_empty() {
                s += &format!(
                    "try{{const h=new CSSStyleSheet();h.replaceSync({});const p=()=>{{if(!document.adoptedStyleSheets.includes(h))document.adoptedStyleSheets=[...document.adoptedStyleSheets,h]}};p();addEventListener('DOMContentLoaded',p);addEventListener('load',p)}}catch(e){{}}\n",
                    json(&estilos.join("\n"))
                );
            }
            if !r.injected_script.is_empty() {
                s += "const scriptletGlobals={};\n";
                s += &r.injected_script;
            }
            s + "\n})();"
        });
        Cosmetica { guion, sin_genericas: r.generichide, excepciones: r.exceptions }
    }

    /// Reglas genéricas que afectan a las clases e identificadores vistos en la página.
    pub fn genericas(&self, clases: &[String], ids: &[String], exc: &HashSet<String>) -> String {
        self.0
            .hidden_class_id_selectors(clases, ids, exc)
            .iter()
            .map(|s| format!("{s}{{display:none!important}}\n"))
            .collect()
    }
}

/// Cadena como literal de JavaScript.
pub fn json(s: &str) -> String {
    serde_json::to_string(s).unwrap().replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029")
}

fn data_url(s: &str) -> Option<(String, Vec<u8>)> {
    let (mime, b) = s.strip_prefix("data:")?.split_once(";base64,")?;
    Some((mime.to_owned(), BASE64_STANDARD.decode(b).ok()?))
}

/// Guion fijo de todas las páginas: señal GPC, reglas genéricas y aviso de formularios a medias.
pub const GUION_BASE: &str = include_str!("pagina.js");
