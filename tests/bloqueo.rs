use vela::bloqueo::*;

#[test]
fn bloquea_lo_que_debe() {
    let t = std::time::Instant::now();
    let m = Motor::cargar(None);
    println!("carga: {:?}", t.elapsed());
    let p = "https://www.elpais.com/";
    let bloq = |u: &str, tipo: &str, p: &str| !matches!(m.decidir(u, p, tipo, "GET"), Decision::Permitir);
    for (u, t) in [
        ("https://securepubads.g.doubleclick.net/tag/js/gpt.js", "script"),
        ("https://www.google-analytics.com/analytics.js", "script"),
        ("https://connect.facebook.net/en_US/fbevents.js", "script"),
        ("https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js", "script"),
        ("https://static.criteo.net/js/ld/publishertag.js", "script"),
        ("https://sb.scorecardresearch.com/beacon.js", "script"),
        ("https://cdn.taboola.com/libtrc/x/loader.js", "script"),
        ("https://script.hotjar.com/modules.js", "script"),
    ] {
        assert!(bloq(u, t, p), "debería bloquear {u}");
    }
    for (u, t, p) in [
        ("https://www.elpais.com/estilo.css", "stylesheet", p),
        ("https://upload.wikimedia.org/a.png", "image", "https://es.wikipedia.org/"),
        ("https://github.githubassets.com/assets/app.js", "script", "https://github.com/"),
        ("https://cdn.jsdelivr.net/npm/vue@3/dist/vue.global.js", "script", p),
        ("https://rr1---sn-abc.googlevideo.com/videoplayback?id=1", "media", "https://www.youtube.com/"),
        ("https://js.stripe.com/v3/", "script", "https://tienda.es/"),
        ("https://accounts.google.com/gsi/client", "script", "https://tienda.es/"),
    ] {
        assert!(!bloq(u, t, p), "no debería bloquear {u}");
    }
    // Un sustituto inocuo evita que se rompa la web.
    assert!(matches!(m.decidir("https://www.googletagservices.com/tag/js/gpt.js", p, "script", "GET"), Decision::Sustituir(..)));

    let t = std::time::Instant::now();
    for i in 0..10_000 {
        m.decidir(&format!("https://cdn{}.ejemplo.com/a/b/c{i}.js?x={i}", i % 50), p, "script", "GET");
    }
    println!("por petición: {:?}", t.elapsed() / 10_000);
}

#[test]
fn cosmetica_y_scriptlets() {
    let m = Motor::cargar(None);
    let y = m.cosmetica("https://www.youtube.com/watch?v=1", "www.youtube.com");
    let g = y.guion.expect("YouTube necesita guion");
    println!("guion YouTube: {} KB", g.len() / 1024);
    std::fs::write(std::env::temp_dir().join("youtube.js"), &g).ok();
    for s in ["adPlacements", "function safeSelf", "json"] {
        assert!(g.contains(s), "falta {s}");
    }
    assert!(m.genericas(&["ad_banner".into(), "contenido".into()], &["AD_300".into()], &Default::default()).contains("display:none"));
    std::fs::write(std::env::temp_dir().join("elpais.js"),m.cosmetica("https://elpais.com/", "elpais.com").guion.unwrap_or_default()).ok();
}

#[test]
fn condiciones_e_inclusiones() {
    let mut b = |u: &str| Ok(format!("de {u}\n"));
    let t = "a\n!#if env_firefox\nno\n!#else\nsi\n!#endif\n!#if !env_mobile\n!#include h.txt\n!#if ext_ubol\nno2\n!#endif\n!#endif\n!#if (ext_ublock || adguard)\nok\n!#endif\n!#include ../x.txt\n";
    assert_eq!(preprocesar("https://s/l/f.txt", t, &mut b, 0).unwrap(), "a\nsi\nde https://s/l/h.txt\nok\n");
}

/// `adblock-rust` descarta las reglas con `denyallow`: se convierten al compilar.
#[test]
fn denyallow_se_convierte() {
    let relleno = format!("! lista\n! {}\n", "x".repeat(6000));
    let reglas = "||medidor.net^\n*$script,3p,denyallow=cdn.bueno.com|medidor.net,_____,domain=videos.es\n*$script,3p,denyallow=cdn.bueno.com,from=roto.es\n*$script,3p,denyallow=cdn.bueno.com,from=roto.es,badfilter\n";
    let d = compilar(&mut |u| Ok(if u == LISTAS[0].url { format!("{relleno}{reglas}") } else { relleno.clone() })).unwrap();
    let m = Motor::cargar(Some(d));
    let bloq = |u: &str, tipo: &str, p: &str| !matches!(m.decidir(u, p, tipo, "GET"), Decision::Permitir);
    assert!(bloq("https://anuncios-1234.cfd/a.js", "script", "https://videos.es/"));
    assert!(!bloq("https://cdn.bueno.com/a.js", "script", "https://videos.es/"));
    assert!(!bloq("https://videos.es/a.js", "script", "https://videos.es/"));
    assert!(!bloq("https://anuncios-1234.cfd/a.png", "image", "https://videos.es/"));
    assert!(!bloq("https://anuncios-1234.cfd/a.js", "script", "https://otra.es/"));
    // La excepción no permite lo que ya bloquea otra regla, y `badfilter` sigue anulando la suya.
    assert!(bloq("https://medidor.net/a.js", "script", "https://videos.es/"));
    assert!(!bloq("https://anuncios-1234.cfd/a.js", "script", "https://roto.es/"));
}

/// Con las listas integradas: ventanas abiertas con un clic y guiones de una red cambiante.
#[test]
fn ventanas_y_redes_cambiantes() {
    let m = Motor::cargar(None);
    let bloq = |u: &str, tipo: &str, p: &str| !matches!(m.decidir(u, p, tipo, "GET"), Decision::Permitir);
    assert!(bloq("https://ad.doubleclick.net/ddm/clk/1", "popup", "https://ejemplo.es/"));
    for u in ["https://accounts.google.com/o/oauth2/v2/auth?client_id=1", "https://login.microsoftonline.com/common/oauth2/v2.0/authorize", "https://appleid.apple.com/auth/authorize", "https://www.facebook.com/v19.0/dialog/oauth", "https://github.com/login/oauth/authorize", "https://es.wikipedia.org/"] {
        assert!(!bloq(u, "popup", "https://tienda.es/"), "no debería cerrar {u}");
    }
    assert!(bloq("https://ui.eruptcapone.com/rcH87lwBrdMvW/128512", "script", "https://jkanime.net/"));
    assert!(!bloq("https://cdn.jkdesa.com/assets3/js/main.js", "script", "https://jkanime.net/"));
}

#[test]
fn descarga_mala_no_sirve() {
    assert!(compilar(&mut |_| Ok("<html>".repeat(5000))).is_err());
    assert!(compilar(&mut |_| Err("sin red".into())).is_err());
    // Un fichero guardado dañado no impide arrancar.
    let m = Motor::cargar(Some(vec![1, 2, 3]));
    assert!(!matches!(m.decidir("https://www.google-analytics.com/analytics.js", "https://a.es/", "script", "GET"), Decision::Permitir));
}
