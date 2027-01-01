//! Interpretación, limpieza y mejora de direcciones.
use std::net::IpAddr;
use url::{Host, Url};

/// Parámetros que solo sirven para rastrear al usuario entre sitios.
const RASTREADORES: &[&str] = &[
    "fbclid", "gclid", "gclsrc", "dclid", "gbraid", "wbraid", "msclkid", "yclid", "ysclid", "twclid", "ttclid",
    "igshid", "igsh", "mc_eid", "mc_cid", "_hsenc", "_hsmi", "__hssc", "__hstc", "__hsfp", "hsctatracking",
    "mkt_tok", "oly_anon_id", "oly_enc_id", "vero_id", "vero_conv", "wickedid", "rb_clickid", "s_cid",
    "li_fat_id", "srsltid", "_openstat", "ml_subscriber", "ml_subscriber_hash", "epik",
];

pub fn host(uri: &str) -> String {
    Url::parse(uri).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default()
}

/// Host sin `www.`: la clave con la que se guardan las excepciones por sitio.
pub fn sitio(uri: &str) -> String {
    let h = host(uri);
    h.strip_prefix("www.").map(str::to_owned).unwrap_or(h)
}

pub fn sin_fragmento(uri: &str) -> &str {
    uri.split('#').next().unwrap_or(uri)
}

pub fn es_web(uri: &str) -> bool {
    uri.starts_with("https://") || uri.starts_with("http://")
}

/// Devuelve la dirección sin parámetros de rastreo, o `None` si no hay nada que quitar.
pub fn limpiar(uri: &str) -> Option<String> {
    if !es_web(uri) {
        return None;
    }
    let (base, frag) = match uri.split_once('#') {
        Some((b, f)) => (b, Some(f)),
        None => (uri, None),
    };
    let (ruta, consulta) = base.split_once('?')?;
    // Se trabaja sobre el texto original para no recodificar los demás parámetros.
    let quedan: Vec<&str> = consulta
        .split('&')
        .filter(|p| {
            let n = p.split('=').next().unwrap_or("").to_ascii_lowercase();
            !(n.starts_with("utm_") || RASTREADORES.contains(&n.as_str()))
        })
        .collect();
    if quedan.len() == consulta.split('&').count() {
        return None;
    }
    let mut s = ruta.to_owned();
    if !quedan.is_empty() {
        s.push('?');
        s.push_str(&quedan.join("&"));
    }
    if let Some(f) = frag {
        s.push('#');
        s.push_str(f);
    }
    Some(s)
}

/// `http://` → `https://`, salvo en equipos locales o con puerto propio.
pub fn a_https(uri: &str) -> Option<String> {
    let u = Url::parse(uri).ok()?;
    if u.scheme() != "http" || u.port().is_some() {
        return None;
    }
    match u.host()? {
        Host::Domain(d) if d.contains('.') && !d.ends_with(".local") && !d.ends_with(".localhost") && !d.ends_with(".test") => {
            Some(uri.replacen("http://", "https://", 1))
        }
        _ => None,
    }
}

/// Convierte lo escrito en la barra en una dirección o en una búsqueda.
pub fn interpretar(texto: &str, buscador: &str) -> String {
    let t = texto.trim();
    if t.is_empty() {
        return crate::paginas::INICIO.into();
    }
    let min = t.to_ascii_lowercase();
    if ["http://", "https://", "file://", "edge://", "view-source:"].iter().any(|p| min.starts_with(p)) || min == "about:blank" {
        return t.into();
    }
    if !t.contains(char::is_whitespace) {
        if let Ok(u) = Url::parse(&format!("http://{t}")) {
            if u.username().is_empty() {
                let escrito = t.split(['/', '?', '#']).next().unwrap_or("");
                let nombre = escrito.rsplit_once(':').filter(|(_, p)| p.parse::<u16>().is_ok()).map_or(escrito, |x| x.0);
                match u.host() {
                    Some(Host::Domain("localhost")) => return format!("http://{t}"),
                    // Solo si se escribió como IP completa: «127.1» o «42» son búsquedas.
                    Some(Host::Ipv4(_)) if nombre.parse::<IpAddr>().is_ok() => return format!("http://{t}"),
                    Some(Host::Ipv6(_)) => return format!("http://{t}"),
                    Some(Host::Domain(d)) => {
                        let fin = d.trim_end_matches('.').rsplit('.').next().unwrap_or("");
                        let valido = d.contains('.') && fin.len() >= 2 && (fin.chars().all(|c| c.is_ascii_alphabetic()) || fin.starts_with("xn--"));
                        if valido {
                            return format!("https://{t}");
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let q: String = url::form_urlencoded::byte_serialize(t.as_bytes()).collect();
    buscador.replace("%s", &q)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    const B: &str = "https://duckduckgo.com/?q=%s";

    #[test]
    fn interpreta() {
        assert_eq!(interpretar("elpais.com", B), "https://elpais.com");
        assert_eq!(interpretar("elpais.com/a?b=1", B), "https://elpais.com/a?b=1");
        assert_eq!(interpretar("localhost:3000", B), "http://localhost:3000");
        assert_eq!(interpretar("192.168.1.1", B), "http://192.168.1.1");
        assert_eq!(interpretar("qué es rust", B), "https://duckduckgo.com/?q=qu%C3%A9+es+rust");
        assert_eq!(interpretar("3.14", B), "https://duckduckgo.com/?q=3.14");
        assert_eq!(interpretar("42", B), "https://duckduckgo.com/?q=42");
        assert_eq!(interpretar("hola", B), "https://duckduckgo.com/?q=hola");
        assert!(interpretar("javascript:alert(1)", B).starts_with("https://duckduckgo.com/"));
        assert!(interpretar("yo@correo.es", B).starts_with("https://duckduckgo.com/"));
        assert_eq!(interpretar("", B), crate::paginas::INICIO);
    }

    #[test]
    fn limpia() {
        assert_eq!(limpiar("https://a.es/?utm_source=x&id=3&fbclid=9#z").unwrap(), "https://a.es/?id=3#z");
        assert_eq!(limpiar("https://a.es/p?gclid=1").unwrap(), "https://a.es/p");
        assert_eq!(limpiar("https://a.es/?id=%2F+3&b"), None);
        assert_eq!(limpiar("https://a.es/#?utm_source=1"), None);
    }

    #[test]
    fn mejora() {
        assert_eq!(a_https("http://a.es/x").unwrap(), "https://a.es/x");
        for u in ["http://localhost/", "http://192.168.1.1/", "http://nas/", "http://a.es:8080/", "https://a.es/", "http://nas.local/"] {
            assert_eq!(a_https(u), None, "{u}");
        }
    }
}
