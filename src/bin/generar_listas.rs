//! Prepara los ficheros integrados en el ejecutable. Se usa al compilar, no al navegar.
//! generar_listas scriptlets.json   →  recursos/{motor.dat,scriptlets.json}.gz
use std::process::Command;
fn main() {
    let s = std::fs::read(std::env::args().nth(1).expect("falta scriptlets.json")).unwrap();
    std::fs::write("recursos/scriptlets.json.gz", vela::bloqueo::comprimir(&s)).unwrap();
    let d = vela::bloqueo::compilar(&mut |u| {
        eprintln!("{u}");
        let o = Command::new("curl").args(["-sfL", "-m", "90", u]).output().map_err(|e| e.to_string())?;
        if !o.status.success() {
            return Err(format!("no se pudo bajar {u}"));
        }
        String::from_utf8(o.stdout).map_err(|e| e.to_string())
    })
    .unwrap();
    std::fs::write("recursos/motor.dat.gz", vela::bloqueo::comprimir(&d)).unwrap();
    println!("motor: {} KB", d.len() / 1024);
}
