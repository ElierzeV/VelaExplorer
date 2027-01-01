//! Descarga de listas con WinHTTP. No envía ningún dato personal: el agente es «Vela/0.1».
use windows::{core::*, Win32::Networking::WinHttp::*};

struct Asa(*mut core::ffi::c_void);
impl Drop for Asa {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}
fn asa(p: *mut core::ffi::c_void) -> std::result::Result<Asa, String> {
    if p.is_null() {
        Err(Error::from_thread().message())
    } else {
        Ok(Asa(p))
    }
}

const MAXIMO: usize = 32 << 20;

pub fn bajar(url: &str) -> std::result::Result<String, String> {
    let resto = url.strip_prefix("https://").ok_or("solo se admite https")?;
    let (host, ruta) = resto.split_once('/').ok_or("dirección no válida")?;
    let e = |e: Error| format!("{host}: {}", e.message());
    unsafe {
        let s = asa(WinHttpOpen(w!("Vela/0.1"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(s.0, 10_000, 10_000, 30_000, 30_000).map_err(e)?;
        let c = asa(WinHttpConnect(s.0, &HSTRING::from(host), 443, 0))?;
        let p = asa(WinHttpOpenRequest(c.0, w!("GET"), &HSTRING::from(format!("/{ruta}")), PCWSTR::null(), PCWSTR::null(), core::ptr::null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSendRequest(p.0, None, None, 0, 0, 0).map_err(e)?;
        WinHttpReceiveResponse(p.0, core::ptr::null_mut()).map_err(e)?;
        let (mut est, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(
            p.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut est as *mut _ as *mut _),
            &mut n,
            core::ptr::null_mut(),
        )
        .map_err(e)?;
        if est != 200 {
            return Err(format!("{host} respondió {est}"));
        }
        let mut v = Vec::new();
        let mut b = vec![0u8; 64 << 10];
        loop {
            let mut leido = 0;
            WinHttpReadData(p.0, b.as_mut_ptr() as *mut _, b.len() as u32, &mut leido).map_err(e)?;
            if leido == 0 {
                break;
            }
            v.extend_from_slice(&b[..leido as usize]);
            if v.len() > MAXIMO {
                return Err("lista demasiado grande".into());
            }
        }
        String::from_utf8(v).map_err(|e| e.to_string())
    }
}
