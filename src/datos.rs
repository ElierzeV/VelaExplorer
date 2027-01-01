//! Ajustes, favoritos, historial y sesión: ficheros JSON en la carpeta de datos.
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{fs, io::Write, path::Path, time::SystemTime};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Ajustes {
    /// Límite de memoria en MB. 0 = sin límite.
    pub limite_mb: u32,
    pub suspender_min: u32,
    pub buscador: usize,
    /// Sitios en los que el usuario ha apagado el escudo.
    pub sin_escudo: Vec<String>,
    pub listas_actualizadas: u64,
    pub bloqueados_total: u64,
}

impl Default for Ajustes {
    fn default() -> Self {
        Self { limite_mb: 2048, suspender_min: 2, buscador: 0, sin_escudo: vec![], listas_actualizadas: 0, bloqueados_total: 0 }
    }
}

pub const BUSCADORES: &[(&str, &str)] = &[
    ("DuckDuckGo", "https://duckduckgo.com/?q=%s"),
    ("Brave Search", "https://search.brave.com/search?q=%s"),
    ("Startpage", "https://www.startpage.com/do/search?q=%s"),
    ("Google", "https://www.google.com/search?q=%s"),
];

impl Ajustes {
    pub fn url_buscador(&self) -> &'static str {
        BUSCADORES.get(self.buscador).unwrap_or(&BUSCADORES[0]).1
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Enlace {
    pub url: String,
    pub titulo: String,
    #[serde(default)]
    pub cuando: u64,
    /// Id del grupo al que pertenece (solo se usa en la sesión).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grupo: Option<u32>,
}

/// Un grupo de pestañas al estilo Chrome: nombre, color y si está plegado.
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct GrupoDat {
    pub id: u32,
    #[serde(default)]
    pub nombre: String,
    #[serde(default)]
    pub color: u8,
    #[serde(default)]
    pub plegado: bool,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Sesion {
    pub activa: usize,
    pub pestanas: Vec<Enlace>,
    #[serde(default)]
    pub grupos: Vec<GrupoDat>,
}

pub fn ahora() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn leer<T: DeserializeOwned + Default>(ruta: &Path) -> T {
    let Ok(b) = fs::read(ruta) else { return T::default() };
    match serde_json::from_slice(&b) {
        Ok(v) => v,
        Err(_) => {
            // No se pisa un fichero dañado: se aparta para poder recuperarlo.
            let _ = fs::rename(ruta, ruta.with_extension("danado"));
            T::default()
        }
    }
}

/// Escribe en un temporal y lo renombra: un corte de luz no deja el fichero a medias.
pub fn escribir(ruta: &Path, b: &[u8]) -> std::io::Result<()> {
    let tmp = ruta.with_extension("tmp");
    let mut f = fs::File::create(&tmp)?;
    f.write_all(b)?;
    f.sync_all()?;
    drop(f);
    fs::rename(tmp, ruta)
}

pub fn guardar<T: Serialize>(ruta: &Path, v: &T) {
    if let Ok(b) = serde_json::to_vec_pretty(v) {
        let _ = escribir(ruta, &b);
    }
}

pub const MAX_HISTORIAL: usize = 5000;

/// Añade una visita; si la página ya estaba, la mueve al final.
pub fn anotar(h: &mut Vec<Enlace>, url: &str, titulo: &str) {
    h.retain(|e| e.url != url);
    h.push(Enlace { url: url.into(), titulo: titulo.into(), cuando: ahora(), grupo: None });
    if h.len() > MAX_HISTORIAL {
        h.drain(..h.len() - MAX_HISTORIAL);
    }
}

/// Completa lo escrito con un sitio conocido: favoritos primero, luego lo más reciente.
pub fn completar(texto: &str, favs: &[Enlace], hist: &[Enlace]) -> Option<String> {
    let t = texto.to_lowercase();
    if t.len() < 2 || t.contains(char::is_whitespace) {
        return None;
    }
    for e in favs.iter().chain(hist.iter().rev()) {
        let sin = e.url.trim_start_matches("https://").trim_start_matches("http://");
        let sin = if t.starts_with("www.") { sin } else { sin.trim_start_matches("www.") };
        if sin.to_lowercase().starts_with(&t) && sin.is_char_boundary(t.len()) {
            // Hasta el dominio, o la dirección entera si ya se está escribiendo la ruta.
            let fin = if t.contains('/') { sin.len() } else { sin.find('/').unwrap_or(sin.len()) };
            return Some(format!("{texto}{}", &sin[t.len()..fin]));
        }
    }
    None
}

/// Lee el fichero `Bookmarks` de Brave, Chrome o Edge.
pub fn favoritos_chromium(b: &[u8]) -> Vec<Enlace> {
    fn baja(n: &serde_json::Value, sal: &mut Vec<Enlace>) {
        if n["type"] == "url" {
            if let Some(u) = n["url"].as_str().filter(|u| crate::direcciones::es_web(u)) {
                sal.push(Enlace { url: u.into(), titulo: n["name"].as_str().unwrap_or(u).into(), cuando: ahora(), grupo: None });
            }
        }
        for h in n["children"].as_array().into_iter().flatten() {
            baja(h, sal);
        }
    }
    let mut sal = vec![];
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(b) {
        for r in v["roots"].as_object().into_iter().flat_map(|o| o.values()) {
            baja(r, &mut sal);
        }
    }
    sal
}

#[cfg(test)]
mod pruebas {
    use super::*;
    fn e(u: &str) -> Enlace {
        Enlace { url: u.into(), titulo: String::new(), cuando: 0, grupo: None }
    }
    #[test]
    fn completa() {
        let h = [e("https://www.github.com/rust-lang/rust")];
        assert_eq!(completar("gi", &[], &h).unwrap(), "github.com");
        assert_eq!(completar("GitHub.com/ru", &[], &h).unwrap(), "GitHub.com/rust-lang/rust");
        assert_eq!(completar("www.g", &[], &h).unwrap(), "www.github.com");
        assert_eq!(completar("xx", &[], &h), None);
        assert_eq!(completar("ñu", &[], &h), None);
    }
    #[test]
    fn historial_sin_repetidos() {
        let mut h = vec![e("https://a.es/"), e("https://b.es/")];
        anotar(&mut h, "https://a.es/", "A");
        assert_eq!(h.len(), 2);
        assert_eq!(h[1].url, "https://a.es/");
    }
    #[test]
    fn grupo_persiste() {
        let s = Sesion {
            activa: 0,
            pestanas: vec![Enlace { url: "https://a.es/".into(), titulo: "A".into(), cuando: 0, grupo: Some(7) }],
            grupos: vec![GrupoDat { id: 7, nombre: "Trabajo".into(), color: 1, plegado: true }],
        };
        let v: Sesion = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(v.pestanas[0].grupo, Some(7));
        assert_eq!(v.grupos[0].nombre, "Trabajo");
        assert!(v.grupos[0].plegado);
        // Una sesión antigua no trae grupos: debe cargar sin ellos y sin pestañas agrupadas.
        let viejo = br#"{"activa":0,"pestanas":[{"url":"https://a.es/","titulo":"A","cuando":0}]}"#;
        let v: Sesion = serde_json::from_slice(viejo).unwrap();
        assert_eq!(v.pestanas[0].grupo, None);
        assert!(v.grupos.is_empty());
    }
    #[test]
    fn importa() {
        let j = br#"{"roots":{"bookmark_bar":{"type":"folder","children":[{"type":"url","name":"A","url":"https://a.es/"},{"type":"folder","children":[{"type":"url","name":"B","url":"https://b.es/"},{"type":"url","name":"JS","url":"javascript:1"}]}]},"other":{"type":"folder","children":[]}}}"#;
        assert_eq!(favoritos_chromium(j).len(), 2);
        assert!(favoritos_chromium(b"nada").is_empty());
    }
}
