//! Vuelca las páginas internas y una tabla de reglas para la prueba con Chromium (pruebas-navegador.py).
use vela::{bloqueo::*, datos::Enlace, paginas};
#[test]
fn volcar() {
    let f: Vec<Enlace> = [("https://es.wikipedia.org/", "Wikipedia"), ("https://www.rtve.es/", "RTVE"), ("https://github.com/", "GitHub"), ("https://elpais.com/", "EL PAÍS: el periódico global en español con un título largo")]
        .iter().map(|x| Enlace { url: x.0.into(), titulo: x.1.into(), cuando: 1_790_000_000, grupo: None }).collect();
    let d = std::env::temp_dir();
    for (n, (h, c)) in [("inicio", paginas::inicio(&f, 12345, false)), ("vacio", paginas::inicio(&[], 0, false)), ("privada", paginas::inicio(&[], 0, true)), ("historial", paginas::historial(&f))] {
        std::fs::write(d.join(format!("vela-{n}.html")), h).unwrap();
        std::fs::write(d.join(format!("vela-{n}.cab")), c).unwrap();
    }
    std::fs::write(d.join("vela-base.js"), GUION_BASE).unwrap();
    let m = Motor::cargar(None);
    std::fs::write(d.join("vela-css.txt"), m.genericas(&["ad_banner".into()], &["AD_300".into()], &Default::default())).unwrap();
}
