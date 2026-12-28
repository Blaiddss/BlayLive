//! Avisinho no canto da tela quando um clipe é salvo: aparece por cima do jogo, não rouba o
//! teclado nem o mouse e não sai em nenhuma gravação.
use crate::guard;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Desenha maior e reduz: as letras e os cantos saem lisos.
const FINE: i32 = 3;
const LIFE: f32 = 2.8;

/// O aviso mais novo; os anteriores somem.
static LAST: AtomicU32 = AtomicU32::new(0);

pub fn show(title: String, note: String, ok: bool) {
    let id = LAST.fetch_add(1, Relaxed) + 1;
    guard::spawn("aviso", move || unsafe {
        chime(ok);
        run(id, &title, &note, ok);
    });
}

/// Duas notas curtas e baixas (uma, grave, se algo deu errado).
fn chime(ok: bool) {
    static SOUNDS: [std::sync::OnceLock<Vec<u8>>; 2] = [const { std::sync::OnceLock::new() }; 2];
    let wav = SOUNDS[ok as usize].get_or_init(|| {
        const RATE: u32 = 44_100;
        let notes: &[f32] = if ok { &[880.0, 1318.5] } else { &[330.0] };
        let each = RATE as usize / 11;
        let mut pcm: Vec<u8> = Vec::new();
        for i in 0..each * (notes.len() + 1) {
            let mut v = 0.0;
            for (n, hz) in notes.iter().enumerate() {
                let t = i as f32 - (n * each) as f32;
                if t >= 0.0 {
                    let fade = (t / 200.0).min(1.0) * (-t / each as f32 * 2.2).exp();
                    v += (t * hz * std::f32::consts::TAU / RATE as f32).sin() * fade;
                }
            }
            pcm.extend(((v * 0.10 * 32767.0) as i16).to_le_bytes());
        }
        let mut w = b"RIFF".to_vec();
        w.extend((36 + pcm.len() as u32).to_le_bytes());
        w.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        w.extend(RATE.to_le_bytes());
        w.extend((RATE * 2).to_le_bytes());
        w.extend(b"\x02\0\x10\0data");
        w.extend((pcm.len() as u32).to_le_bytes());
        w.extend(pcm);
        w
    });
    let _ = unsafe { PlaySoundW(windows::core::PCWSTR(wav.as_ptr() as _), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT) };
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, w, l)
}

unsafe fn run(id: u32, title: &str, note: &str, ok: bool) {
    let Ok(me) = GetModuleHandleW(None) else { return };
    let class = w!("BlayLiveAviso");
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: me.into(), lpszClassName: class, ..Default::default() });
    });
    // Na tela onde a pessoa está.
    let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(monitor, &mut info);
    let (mut dpi, mut same) = (96, 96);
    let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
    let k = dpi as f32 / 96.0;
    let Some(card) = Card::draw(title, note, ok, k) else { return };

    let style = WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOOLWINDOW;
    let gap = (22.0 * k) as i32;
    let (x, y) = (info.rcMonitor.right - card.size.cx - gap, info.rcMonitor.top + gap);
    let Ok(h) = CreateWindowExW(style, class, w!("BlayLive"), WS_POPUP, x, y, card.size.cx, card.size.cy, None, None, Some(me.into()), None) else { return };
    if !std::env::args().any(|a| a == "--visivel") {
        let _ = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
    }
    let born = Instant::now();
    let mut shown = false;
    loop {
        let t = born.elapsed().as_secs_f32();
        if t > LIFE || LAST.load(Relaxed) != id {
            break;
        }
        let ease = |t: f32| 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3);
        let (enter, leave) = (ease(t / 0.22), ease((LIFE - t) / 0.3));
        let at = POINT { x: x + ((1.0 - enter) * 40.0 * k) as i32, y };
        card.put(h, at, (enter * leave * 255.0) as u8);
        if !shown {
            shown = true;
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        let mut m = MSG::default();
        while PeekMessageW(&mut m, Some(h), 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&m);
        }
        let still = enter >= 1.0 && t < LIFE - 0.35;
        std::thread::sleep(Duration::from_millis(if still { 60 } else { 14 }));
    }
    let _ = DestroyWindow(h);
}

/// O cartão já desenhado, pronto para o Windows misturar com a tela.
struct Card {
    dc: HDC,
    bmp: HBITMAP,
    size: SIZE,
}

impl Drop for Card {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bmp.into());
        }
    }
}

/// Imagem de 32 bits na memória, com acesso direto aos pontos.
unsafe fn canvas(w: i32, h: i32) -> Option<(HDC, HBITMAP, *mut u32)> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let dc = CreateCompatibleDC(None);
    let mut bits = std::ptr::null_mut();
    match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
        Ok(bmp) if !bits.is_null() => {
            SelectObject(dc, bmp.into());
            Some((dc, bmp, bits as *mut u32))
        }
        _ => {
            let _ = DeleteDC(dc);
            None
        }
    }
}

impl Card {
    unsafe fn draw(title: &str, note: &str, ok: bool, k: f32) -> Option<Self> {
        let s = |v: f32| (v * k) as i32;
        let big = |v: f32| (v * k * FINE as f32) as i32;
        let font = |size: f32, weight: i32| {
            let mut f = LOGFONTW { lfHeight: -big(size), lfWeight: weight, lfQuality: ANTIALIASED_QUALITY, ..Default::default() };
            for (to, c) in f.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
                *to = c;
            }
            CreateFontIndirectW(&f)
        };
        let fonts = [font(15.0, 600), font(12.5, 400)];
        // Largura pelo texto maior.
        let probe = CreateCompatibleDC(None);
        let mut wide = 0;
        for (f, t) in fonts.iter().zip([title, note]) {
            SelectObject(probe, (*f).into());
            let (t, mut size) = (HSTRING::from(t), SIZE::default());
            let _ = GetTextExtentPoint32W(probe, &t, &mut size);
            wide = wide.max(size.cx / FINE);
        }
        let _ = DeleteDC(probe);
        let size = SIZE { cx: (wide + s(82.0)).clamp(s(220.0), s(460.0)), cy: s(66.0) };
        let (w, h) = (size.cx * FINE, size.cy * FINE);
        let (out, large) = (canvas(size.cx, size.cy), canvas(w, h));
        let (Some((dc, bmp, small)), Some((ldc, lbmp, fine))) = (out, large) else {
            for (d, b, _) in [out, large].into_iter().flatten() {
                let _ = DeleteDC(d);
                let _ = DeleteObject(b.into());
            }
            let _ = fonts.map(|f| DeleteObject(f.into()));
            return None;
        };

        let rgb = |r: u32, g: u32, b: u32| COLORREF(r | g << 8 | b << 16);
        let back = CreateSolidBrush(rgb(20, 20, 23));
        FillRect(ldc, &RECT { left: 0, top: 0, right: w, bottom: h }, back);
        let _ = DeleteObject(back.into());
        // Bolinha: amarela é a cor dos clipes; vermelha, erro.
        let dot = CreateSolidBrush(if ok { rgb(255, 186, 73) } else { rgb(255, 84, 72) });
        let old = SelectObject(ldc, dot.into());
        SelectObject(ldc, GetStockObject(NULL_PEN));
        let (cx, cy, r) = (big(33.0), h / 2, big(15.0));
        let _ = Ellipse(ldc, cx - r, cy - r, cx + r, cy + r);
        SelectObject(ldc, old);
        let _ = DeleteObject(dot.into());
        // Um certo (ou um risco) dentro dela.
        let pen = CreatePen(PS_SOLID, big(2.4), rgb(20, 20, 23));
        SelectObject(ldc, pen.into());
        let at = |x: f32, y: f32| POINT { x: cx + big(x), y: cy + big(y) };
        let mark = if ok { vec![at(-6.0, 0.5), at(-1.8, 4.6), at(6.2, -4.4)] } else { vec![at(0.0, -6.0), at(0.0, 6.0)] };
        let _ = Polyline(ldc, &mark);
        SelectObject(ldc, GetStockObject(NULL_PEN));
        let _ = DeleteObject(pen.into());

        SetBkMode(ldc, TRANSPARENT);
        for (i, (f, t)) in fonts.iter().zip([title, note]).enumerate() {
            SelectObject(ldc, (*f).into());
            SetTextColor(ldc, if i == 0 { rgb(246, 246, 248) } else { rgb(178, 178, 186) });
            let top = big(if i == 0 { 12.0 } else { 33.0 });
            let mut area = RECT { left: big(62.0), top, right: w - big(18.0), bottom: h };
            let mut t: Vec<u16> = t.encode_utf16().collect();
            DrawTextW(ldc, &mut t, &mut area, DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
        }
        let _ = GdiFlush();
        shrink(std::slice::from_raw_parts(fine, (w * h) as usize), std::slice::from_raw_parts_mut(small, (size.cx * size.cy) as usize), size, 16.0 * k);
        let _ = DeleteDC(ldc);
        let _ = DeleteObject(lbmp.into());
        let _ = fonts.map(|f| DeleteObject(f.into()));
        Some(Self { dc, bmp, size })
    }

    unsafe fn put(&self, h: HWND, at: POINT, alpha: u8) {
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
        let _ = UpdateLayeredWindow(h, None, Some(&at), Some(&self.size), Some(self.dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
    }
}

/// Reduz pela média e recorta os cantos.
fn shrink(from: &[u32], to: &mut [u32], size: SIZE, radius: f32) {
    let (w, h) = (size.cx as usize, size.cy as usize);
    let n = FINE as usize;
    for y in 0..h {
        for x in 0..w {
            let mut c = [0u32; 3];
            for j in 0..n {
                for i in 0..n {
                    let p = from[(y * n + j) * w * n + x * n + i];
                    c = [c[0] + (p & 255), c[1] + (p >> 8 & 255), c[2] + (p >> 16 & 255)];
                }
            }
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let (dx, dy) = ((radius - px).max(px - (w as f32 - radius)).max(0.0), (radius - py).max(py - (h as f32 - radius)).max(0.0));
            let inside = (radius - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
            let a = inside * 0.95;
            let [b, g, r] = c.map(|v| (v as f32 / (n * n) as f32 * a) as u32);
            to[y * w + x] = b | g << 8 | r << 16 | ((a * 255.0) as u32) << 24;
        }
    }
}
