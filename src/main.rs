#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod dibujo;
#[cfg(windows)]
mod red;
#[cfg(windows)]
mod ventana;

#[cfg(windows)]
fn main() {
    ventana::iniciar();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Vela solo funciona en Windows.");
}
