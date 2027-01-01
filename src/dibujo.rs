//! Dibujo de la barra con GDI y GDI+.
use windows::{
    Win32::{Foundation::*, Graphics::{Gdi::*, GdiPlus::*}, System::Com::IStream},
};

pub const FONDO: u32 = 0x15171C;
pub const BARRA: u32 = 0x252932;
pub const CAMPO: u32 = 0x181B21;
pub const ENCIMA: u32 = 0x343A46;
pub const PESTANA_ENCIMA: u32 = 0x20242C;
pub const TEXTO: u32 = 0xE6E8EC;
pub const TENUE: u32 = 0x9BA3B1;
pub const APAGADO: u32 = 0x757D8B;
pub const ACENTO: u32 = 0xE9A84C;
pub const PRIVADO: u32 = 0xB79CF2;

/// Colores de los grupos de pestañas. El índice guardado en la sesión apunta aquí.
pub const GRUPOS: &[u32] = &[0x6EA8FE, 0x5FD0A0, 0xE9A84C, 0xF17A7A, 0xB79CF2, 0xF0A6D8, 0x6FD6E2, 0x9BA3B1];

pub fn cr(c: u32) -> COLORREF {
    COLORREF((c & 0xFF) << 16 | (c & 0xFF00) | c >> 16)
}

/// Mezcla dos colores `0xRRGGBB`: `t` = 0 da `a`, `t` = 1 da `b`.
pub fn mezcla(a: u32, b: u32, t: f32) -> u32 {
    let canal = |d: u32| {
        let (x, y) = ((a >> d) & 0xFF, (b >> d) & 0xFF);
        ((x as f32 + (y as f32 - x as f32) * t).round() as u32).min(255) << d
    };
    canal(16) | canal(8) | canal(0)
}

/// Ancho en píxeles del texto con esa fuente (para dimensionar los chips de grupo).
pub fn medir(f: HFONT, t: &str) -> i32 {
    unsafe {
        let dc = CreateCompatibleDC(None);
        let previo = SelectObject(dc, f.into());
        let w: Vec<u16> = t.encode_utf16().collect();
        let mut s = SIZE::default();
        let _ = GetTextExtentPoint32W(dc, &w, &mut s);
        SelectObject(dc, previo);
        let _ = DeleteDC(dc);
        s.cx
    }
}

pub struct Imagen(*mut GpImage);
impl Imagen {
    pub fn de_flujo(s: &IStream) -> Option<Imagen> {
        unsafe {
            let mut p: *mut GpBitmap = core::ptr::null_mut();
            let r = GdipCreateBitmapFromStream(s, &mut p);
            (r == BIEN && !p.is_null()).then_some(Imagen(p as *mut GpImage))
        }
    }
}
impl Drop for Imagen {
    fn drop(&mut self) {
        unsafe {
            GdipDisposeImage(self.0);
        }
    }
}
const BIEN: Status = Status(0);

pub fn iniciar() {
    unsafe {
        let mut t = 0;
        let e = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
        GdiplusStartup(&mut t, &e, core::ptr::null_mut());
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Icono {
    Atras,
    Adelante,
    Recargar,
    Parar,
    Mas,
    Cerrar,
    Escudo(bool),
    Estrella(bool),
    Menu,
    Sonido,
    Candado(bool),
}

/// Lienzo en memoria: se pinta entero y se copia de una vez para que no parpadee.
pub struct Lienzo {
    pub dc: HDC,
    bmp: HBITMAP,
    previo: HGDIOBJ,
    g: *mut GpGraphics,
    pub e: f32,
}

impl Lienzo {
    pub fn nuevo(destino: HDC, w: i32, h: i32, escala: f32) -> Lienzo {
        unsafe {
            let dc = CreateCompatibleDC(Some(destino));
            let bmp = CreateCompatibleBitmap(destino, w.max(1), h.max(1));
            let previo = SelectObject(dc, bmp.into());
            SetBkMode(dc, TRANSPARENT);
            let mut g = core::ptr::null_mut();
            GdipCreateFromHDC(dc, &mut g);
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
            GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
            Lienzo { dc, bmp, previo, g, e: escala }
        }
    }

    pub fn rect(&self, r: RECT, c: u32) {
        unsafe {
            GdipFlush(self.g, FlushIntentionSync);
            let b = CreateSolidBrush(cr(c));
            FillRect(self.dc, &r, b);
            let _ = DeleteObject(b.into());
        }
    }

    /// Rectángulo redondeado; con `solo_arriba`, las esquinas de abajo quedan rectas.
    pub fn redondo(&self, r: RECT, radio: f32, c: u32, solo_arriba: bool) {
        let (x, y, w, h) = (r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
        let d = (radio * 2.0).min(w).min(h);
        if d <= 0.0 {
            return;
        }
        unsafe {
            let mut p = core::ptr::null_mut();
            GdipCreatePath(FillModeAlternate, &mut p);
            GdipAddPathArc(p, x, y, d, d, 180.0, 90.0);
            GdipAddPathArc(p, x + w - d, y, d, d, 270.0, 90.0);
            if solo_arriba {
                GdipAddPathLine(p, x + w, y + h, x, y + h);
            } else {
                GdipAddPathArc(p, x + w - d, y + h - d, d, d, 0.0, 90.0);
                GdipAddPathArc(p, x, y + h - d, d, d, 90.0, 90.0);
            }
            GdipClosePathFigure(p);
            let mut b = core::ptr::null_mut();
            GdipCreateSolidFill(0xFF000000 | c, &mut b);
            GdipFillPath(self.g, b as *mut GpBrush, p);
            GdipDeleteBrush(b as *mut GpBrush);
            GdipDeletePath(p);
        }
    }

    pub fn imagen(&self, i: &Imagen, r: RECT) {
        unsafe {
            GdipDrawImageRectI(self.g, i.0, r.left, r.top, r.right - r.left, r.bottom - r.top);
        }
    }

    pub fn texto(&self, t: &str, mut r: RECT, f: HFONT, c: u32, centrado: bool) {
        let mut v: Vec<u16> = t.encode_utf16().collect();
        if v.is_empty() {
            return;
        }
        unsafe {
            GdipFlush(self.g, FlushIntentionSync);
            let p = SelectObject(self.dc, f.into());
            SetTextColor(self.dc, cr(c));
            DrawTextW(
                self.dc,
                &mut v,
                &mut r,
                DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | if centrado { DT_CENTER } else { DT_LEFT },
            );
            SelectObject(self.dc, p);
        }
    }

    /// Icono de trazo sobre una cuadrícula de 16 × 16 centrada en `r`.
    pub fn icono(&self, i: Icono, r: RECT, c: u32) {
        let e = self.e;
        let ox = (r.left + r.right) as f32 / 2.0 - 8.0 * e;
        let oy = (r.top + r.bottom) as f32 / 2.0 - 8.0 * e;
        unsafe {
            let mut p = core::ptr::null_mut();
            GdipCreatePen1(0xFF000000 | c, 1.5 * e, UnitPixel, &mut p);
            GdipSetPenStartCap(p, LineCapRound);
            GdipSetPenEndCap(p, LineCapRound);
            GdipSetPenLineJoin(p, LineJoinRound);
            let puntos = |v: &[(f32, f32)]| -> Vec<PointF> { v.iter().map(|q| PointF { X: ox + q.0 * e, Y: oy + q.1 * e }).collect() };
            let lin = |v: &[(f32, f32)]| {
                let q = puntos(v);
                GdipDrawLines(self.g, p, q.as_ptr(), q.len() as i32);
            };
            let arco = |x: f32, y: f32, d: f32, a: f32, b: f32| {
                GdipDrawArc(self.g, p, ox + x * e, oy + y * e, d * e, d * e, a, b);
            };
            let poli = |v: &[(f32, f32)], lleno: bool| {
                let q = puntos(v);
                if lleno {
                    let mut b = core::ptr::null_mut();
                    GdipCreateSolidFill(0xFF000000 | c, &mut b);
                    GdipFillPolygon(self.g, b as *mut GpBrush, q.as_ptr(), q.len() as i32, FillModeAlternate);
                    GdipDeleteBrush(b as *mut GpBrush);
                }
                GdipDrawPolygon(self.g, p, q.as_ptr(), q.len() as i32);
            };
            match i {
                Icono::Atras => {
                    lin(&[(13.5, 8.0), (2.5, 8.0)]);
                    lin(&[(7.0, 3.5), (2.5, 8.0), (7.0, 12.5)]);
                }
                Icono::Adelante => {
                    lin(&[(2.5, 8.0), (13.5, 8.0)]);
                    lin(&[(9.0, 3.5), (13.5, 8.0), (9.0, 12.5)]);
                }
                Icono::Recargar => {
                    arco(2.5, 2.5, 11.0, -20.0, -300.0);
                    lin(&[(13.4, 2.4), (13.2, 6.1), (9.6, 5.8)]);
                }
                Icono::Parar => {
                    lin(&[(3.5, 3.5), (12.5, 12.5)]);
                    lin(&[(12.5, 3.5), (3.5, 12.5)]);
                }
                Icono::Cerrar => {
                    lin(&[(4.8, 4.8), (11.2, 11.2)]);
                    lin(&[(11.2, 4.8), (4.8, 11.2)]);
                }
                Icono::Mas => {
                    lin(&[(8.0, 3.0), (8.0, 13.0)]);
                    lin(&[(3.0, 8.0), (13.0, 8.0)]);
                }
                Icono::Menu => {
                    for y in [4.0, 8.0, 12.0] {
                        lin(&[(2.5, y), (13.5, y)]);
                    }
                }
                Icono::Escudo(activo) => {
                    poli(&[(8.0, 1.5), (13.5, 3.6), (13.2, 8.6), (11.4, 12.0), (8.0, 14.6), (4.6, 12.0), (2.8, 8.6), (2.5, 3.6)], false);
                    if activo {
                        lin(&[(5.4, 7.8), (7.3, 9.8), (10.7, 5.8)]);
                    } else {
                        lin(&[(1.5, 14.5), (14.5, 1.5)]);
                    }
                }
                Icono::Estrella(llena) => {
                    let v: Vec<(f32, f32)> = (0..10)
                        .map(|k| {
                            let a = std::f32::consts::PI * (k as f32 / 5.0 - 0.5);
                            let d = if k % 2 == 0 { 6.9 } else { 3.1 };
                            (8.0 + d * a.cos(), 8.4 + d * a.sin())
                        })
                        .collect();
                    poli(&v, llena);
                }
                Icono::Sonido => {
                    poli(&[(2.5, 6.2), (4.8, 6.2), (8.0, 3.4), (8.0, 12.6), (4.8, 9.8), (2.5, 9.8)], false);
                    arco(6.0, 4.0, 8.0, -45.0, 90.0);
                }
                Icono::Candado(cerrado) => {
                    poli(&[(3.8, 7.4), (12.2, 7.4), (12.2, 13.2), (3.8, 13.2)], false);
                    arco(5.3, 2.8, 5.4, 180.0, if cerrado { 180.0 } else { 130.0 });
                    lin(&[(5.3, 5.5), (5.3, 7.4)]);
                    if cerrado {
                        lin(&[(10.7, 5.5), (10.7, 7.4)]);
                    }
                }
            }
            GdipDeletePen(p);
        }
    }

    pub fn copiar(&self, a: HDC, w: i32, h: i32) {
        unsafe {
            GdipFlush(self.g, FlushIntentionSync);
            let _ = BitBlt(a, 0, 0, w, h, Some(self.dc), 0, 0, SRCCOPY);
        }
    }
}

impl Drop for Lienzo {
    fn drop(&mut self) {
        unsafe {
            GdipDeleteGraphics(self.g);
            SelectObject(self.dc, self.previo);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}
