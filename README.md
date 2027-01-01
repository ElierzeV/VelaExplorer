# Vela

Navegador personal y ligero para **Windows 10/11 x64**, con ventajas tipo Brave y el menor consumo posible. Versión 0.1.

Hecho en **Rust** sobre **WebView2**, con bloqueo integrado mediante **[adblock-rust](https://github.com/brave/adblock-rust)** y una interfaz nativa **Win32 (GDI/GDI+)**, sin frameworks.

> Proyecto de uso propio. Se comparte con amigos mediante el instalador; sin distribución pública ni firma de código.

## Características

- **Bloqueo de anuncios y rastreadores** integrado (listas de uBlock Origin + EasyList), con escudo por sitio.
- **Grupos de pestañas al estilo Chrome**: con nombre, color y plegado.
- **Bajo consumo de memoria**: suspensión de pestañas, límite de memoria y redirección de marcos bloqueados.
- **Restauración de sesión**, pestañas privadas e historial.
- Limpieza de rastreadores en direcciones y promoción a HTTPS.

## Requisitos para compilar

- Rust con el destino `x86_64-pc-windows-msvc`.
- Herramientas de C++ de Visual Studio con el SDK de Windows.
- En ejecución: runtime de **Microsoft Edge WebView2** (incluido en Windows 10/11).

## Compilar

```powershell
cargo build --release                 # programa: target\release\vela.exe
cargo run --release --features demo   # solo la interfaz, sin WebView2
cargo test --release                  # pruebas
```

Compila con `--locked` para no alterar `Cargo.lock`.

## Instalador

Para compartirlo se genera `Vela-Setup.exe` con [Inno Setup](https://jrsoftware.org/isinfo.php), recompilando antes con el runtime de C estático para que el ejecutable sea autocontenido:

```powershell
$env:RUSTFLAGS = "-C target-feature=+crt-static"
cargo build --release --locked
ISCC instalador\vela.iss              # resultado: instalador\Vela-Setup.exe
```

El instalador se instala por usuario (sin admin), crea accesos directos y se registra con desinstalador. El ejecutable no está firmado, así que Windows SmartScreen muestra un aviso la primera vez.

## Licencia

**GPL-3.0 o posterior**, por los scriptlets de uBlock Origin. `adblock-rust` es MPL-2.0. Ver [LICENSE](LICENSE).
