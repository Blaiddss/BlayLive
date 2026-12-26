//! Captura no Windows 10. Nele, a Windows Graphics Capture desenha sempre uma borda amarela em volta
//! do que captura, então:
//! - a tela inteira vem da duplicação de tela (`Screen`), que não tem borda;
//! - uma janela vem de um espelho dela, feito pelo próprio Windows em uma janela nossa fora da
//!   tela (`Host`): a borda fica em volta do espelho, onde ninguém vê.
//!
//! Se uma delas não funcionar no PC, `Capturer` volta para o jeito comum, com a borda.
use crate::capture::{is_full, Frame};
use crate::gfx::{Gpu, Mark};
use crate::hdr::{Light, Toner, FULL};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{mpsc, LazyLock};
use std::time::{Duration, Instant};
use windows::core::{w, Error, Interface, Result, HRESULT};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::Vector2;

/// Ajuste só de cópias de teste (`BLAYLIVE_FALHA` ao compilar): imita o Windows 10 no 11.
fn asked(what: &str) -> bool {
    option_env!("BLAYLIVE_FALHA").is_some() && std::env::args().any(|a| a == what)
}

/// Este Windows não deixa tirar a borda amarela da captura?
pub fn on() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| {
        use windows::core::h;
        use windows::Foundation::Metadata::ApiInformation;
        asked("win10") || !ApiInformation::IsPropertyPresent(h!("Windows.Graphics.Capture.GraphicsCaptureSession"), h!("IsBorderRequired")).unwrap_or(false)
    });
    *ON
}

/// Nos testes, sem um monitor HDR: finge que há um (`hdr`), ou que ligam e desligam (`hdrvai`).
pub fn hdr() -> Option<bool> {
    static BEGIN: LazyLock<Instant> = LazyLock::new(Instant::now);
    if asked("hdrvai") {
        return Some(BEGIN.elapsed().as_secs() / 4 % 2 == 1);
    }
    asked("hdr").then_some(true)
}

/// Nos testes, para comparar: a captura comum, com a borda que o Windows 10 desenha.
pub fn plain() -> bool {
    asked("comum")
}

/// O espelho saiu vazio neste PC: não tenta de novo.
pub static NO_MIRROR: AtomicBool = AtomicBool::new(false);
/// Já funcionou uma vez: se sair vazio, o problema é da janela (escondida, fechando...).
static MIRROR_OK: AtomicBool = AtomicBool::new(false);

const BGRA: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;

fn fail<T>() -> Result<T> {
    Err(Error::from_hresult(HRESULT(0x80004005u32 as i32)))
}

fn size_of(t: &ID3D11Texture2D) -> (u32, u32) {
    let mut d = D3D11_TEXTURE2D_DESC::default();
    unsafe { t.GetDesc(&mut d) };
    (d.Width, d.Height)
}

// ---------- Cursor: as duas capturas vêm sem ele, então é desenhado por cima.

/// Pontos em volta do cursor que vão junto no retoque.
const EDGE: i32 = 24;

/// Desenho do cursor, em BGRA com transparência já multiplicada.
struct Shape {
    size: (u32, u32),
    hot: (i32, i32),
    color: Vec<u32>,
    /// Pontos que invertem a cor do que está embaixo (a barra de texto, por exemplo).
    invert: Option<Vec<u32>>,
}

/// Junta a máscara e a cor de um cursor do Windows. `mask`: `true` = deixa passar o fundo.
fn blend(color: &[u32], mask: &[bool]) -> (Vec<u32>, Option<Vec<u32>>) {
    let has_alpha = color.iter().any(|c| c >> 24 != 0);
    let mut flip = vec![0u32; color.len()];
    let out = color
        .iter()
        .zip(mask)
        .enumerate()
        .map(|(i, (c, through))| {
            let rgb = c & 0x00FF_FFFF;
            if has_alpha {
                let a = c >> 24;
                let part = |s: u32| ((c >> s & 255) * a + 127) / 255 << s;
                a << 24 | part(16) | part(8) | part(0)
            } else if !through {
                0xFF00_0000 | rgb
            } else {
                if rgb != 0 {
                    flip[i] = 0xFFFF_FFFF;
                }
                0
            }
        })
        .collect();
    let any = flip.iter().any(|f| *f != 0);
    (out, any.then_some(flip))
}

impl Shape {
    fn read(cursor: HCURSOR) -> Option<Self> {
        unsafe {
            let mut info = ICONINFO::default();
            GetIconInfo(HICON(cursor.0), &mut info).ok()?;
            let r = Self::from(&info);
            let _ = DeleteObject(info.hbmMask.into());
            let _ = DeleteObject(info.hbmColor.into());
            r
        }
    }

    unsafe fn from(info: &ICONINFO) -> Option<Self> {
        let pixels = |b: HBITMAP| -> Option<(u32, u32, Vec<u32>)> {
            let mut d = BITMAP::default();
            if GetObjectW(b.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut d as *mut _ as _)) == 0 {
                return None;
            }
            let (w, h) = (d.bmWidth, d.bmHeight);
            if w <= 0 || h <= 0 || w > 1024 || h > 2048 {
                return None;
            }
            let mut head = BITMAPINFO {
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
            let mut px = vec![0u32; (w * h) as usize];
            let dc = GetDC(None);
            let n = GetDIBits(dc, b, 0, h as u32, Some(px.as_mut_ptr() as _), &mut head, DIB_RGB_COLORS);
            ReleaseDC(None, dc);
            (n == h).then_some((w as u32, h as u32, px))
        };
        let lit = |v: &u32| v & 0x00FF_FFFF != 0;
        let (w, h, mask) = pixels(info.hbmMask)?;
        let (h, color, mask): (u32, Vec<u32>, Vec<bool>) = if info.hbmColor.is_invalid() {
            // Preto e branco: em cima a máscara, embaixo a cor.
            let half = (w * (h / 2)) as usize;
            (h / 2, mask[half..half * 2].iter().map(|v| v & 0x00FF_FFFF).collect(), mask[..half].iter().map(lit).collect())
        } else {
            let (cw, ch, color) = pixels(info.hbmColor)?;
            if (cw, ch) != (w, h) {
                return None;
            }
            (h, color, mask.iter().map(lit).collect())
        };
        let (color, invert) = blend(&color, &mask);
        Some(Self { size: (w, h), hot: (info.xHotspot as i32, info.yHotspot as i32), color, invert })
    }
}

struct Drawn {
    size: (u32, u32),
    hot: (i32, i32),
    color: ID2D1Bitmap1,
    invert: Option<ID2D1Bitmap1>,
}

pub struct Pointer {
    gpu: Gpu,
    show: bool,
    brush: Option<ID2D1DeviceContext>,
    drawn: Option<Drawn>,
    /// Cursor e lugar dele (na imagem) no último quadro; `None` = fora dela.
    now: Option<(isize, i32, i32)>,
    shape: isize,
    patch: Option<(ID3D11Texture2D, ID2D1Bitmap1)>,
}

impl Pointer {
    fn new(gpu: &Gpu, show: bool) -> Self {
        Self { gpu: gpu.clone(), show, brush: None, drawn: None, now: None, shape: 0, patch: None }
    }

    /// Olha onde o cursor está. Devolve se algo mudou desde a última vez.
    /// `window`: só conta quando ele está em cima desta janela.
    fn moved(&mut self, area: &RECT, window: Option<HWND>) -> bool {
        if !self.show {
            return false;
        }
        let mut c = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
        let seen = unsafe { GetCursorInfo(&mut c) }.is_ok() && c.flags == CURSOR_SHOWING && !c.hCursor.is_invalid();
        let p = c.ptScreenPos;
        let inside = seen
            && (area.left..area.right).contains(&p.x)
            && (area.top..area.bottom).contains(&p.y)
            && window.is_none_or(|h| unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) } == h);
        let now = inside.then(|| (c.hCursor.0 as isize, p.x - area.left, p.y - area.top));
        now != std::mem::replace(&mut self.now, now)
    }

    fn props(target: bool) -> D2D1_BITMAP_PROPERTIES1 {
        D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: BGRA, alphaMode: if target { D2D1_ALPHA_MODE_IGNORE } else { D2D1_ALPHA_MODE_PREMULTIPLIED } },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: if target { D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW } else { D2D1_BITMAP_OPTIONS_NONE },
            colorContext: Default::default(),
        }
    }

    /// Pedaço de `src` em volta do cursor, já com ele por cima.
    /// Nunca desenhar em `src`: ela é dividida com o Windows, e isso já reiniciou o driver de vídeo.
    fn mark(&mut self, src: &ID3D11Texture2D, content: (u32, u32)) -> Option<Mark> {
        self.now?;
        self.draw(src, content).ok().flatten()
    }

    fn draw(&mut self, src: &ID3D11Texture2D, content: (u32, u32)) -> Result<Option<Mark>> {
        let Some((id, x, y)) = self.now else { return Ok(None) };
        unsafe {
            if self.brush.is_none() {
                let dxgi: IDXGIDevice = self.gpu.device.cast()?;
                self.brush = Some(D2D1CreateDevice(&dxgi, None)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?);
            }
            let brush = self.brush.as_ref().unwrap();
            if self.shape != id {
                self.shape = id;
                self.drawn = None;
                if let Some(s) = Shape::read(HCURSOR(id as _)) {
                    let make = |px: &[u32]| {
                        let size = D2D_SIZE_U { width: s.size.0, height: s.size.1 };
                        brush.CreateBitmap(size, Some(px.as_ptr() as _), s.size.0 * 4, &Self::props(false))
                    };
                    let invert = s.invert.as_deref().map(make).transpose()?;
                    self.drawn = Some(Drawn { size: s.size, hot: s.hot, color: make(&s.color)?, invert });
                }
            }
            let Some(d) = &self.drawn else { return Ok(None) };
            let full = size_of(src);
            let (w, h) = (content.0.min(full.0) as i32, content.1.min(full.1) as i32);
            // O cursor e uma beirada em volta, dentro da imagem.
            let (cx, cy, cw, ch) = (x - d.hot.0, y - d.hot.1, d.size.0 as i32, d.size.1 as i32);
            let cut = |m: i32| RECT { left: (cx - m).clamp(0, w), top: (cy - m).clamp(0, h), right: (cx + cw + m).clamp(0, w), bottom: (cy + ch + m).clamp(0, h) };
            let (cursor, area) = (cut(2), cut(EDGE));
            if cursor.right <= cursor.left || cursor.bottom <= cursor.top {
                return Ok(None);
            }
            let (w, h) = (d.size.0 + 2 * EDGE as u32, d.size.1 + 2 * EDGE as u32);
            if self.patch.as_ref().is_none_or(|(t, _)| size_of(t) != (w, h)) {
                let t = self.gpu.texture(w, h, BGRA, (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32, false)?;
                let b = brush.CreateBitmapFromDxgiSurface(&t.cast::<IDXGISurface>()?, Some(&Self::props(true)))?;
                self.patch = Some((t, b));
            }
            let (patch, target) = self.patch.as_ref().unwrap();
            let from = D3D11_BOX { left: area.left as u32, top: area.top as u32, front: 0, right: area.right as u32, bottom: area.bottom as u32, back: 1 };
            self.gpu.ctx.CopySubresourceRegion(patch, 0, 0, 0, 0, src, 0, Some(&from));
            brush.SetTarget(target);
            brush.BeginDraw();
            let at = Vector2 { X: (cx - area.left) as f32, Y: (cy - area.top) as f32 };
            brush.DrawImage(&d.color, Some(&at), None, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            if let Some(i) = &d.invert {
                brush.DrawImage(i, Some(&at), None, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_MASK_INVERT);
            }
            let r = brush.EndDraw(None, None);
            brush.SetTarget(None::<&ID2D1Image>);
            if let Err(e) = r {
                self.brush = None;
                self.patch = None;
                self.shape = 0;
                return Err(e);
            }
            Ok(Some(Mark { texture: patch.clone(), area, cursor }))
        }
    }
}

// ---------- Tela inteira

/// Monitor ligado em outra placa (notebook com duas): a imagem passa pela memória do PC.
struct Bridge {
    from: Gpu,
    staging: Option<ID3D11Texture2D>,
}

pub struct Screen {
    gpu: Gpu,
    output: IDXGIOutput1,
    monitor: isize,
    bridge: Option<Bridge>,
    dup: Option<IDXGIOutputDuplication>,
    area: RECT,
    clean: Option<ID3D11Texture2D>,
    /// A imagem em `clean` é do Windows e precisa ser devolvida antes de pedir outra.
    held: bool,
    first: bool,
    fresh: bool,
    retry: Instant,
    pointer: Pointer,
    light: Light,
    toner: Toner,
    /// Cópia da imagem em HDR; `clean` é ela já convertida.
    full: Option<ID3D11Texture2D>,
}

impl Screen {
    pub fn new(gpu: &Gpu, monitor: HMONITOR, cursor: bool) -> Result<Self> {
        unsafe {
            let mine = gpu.device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()?.AdapterLuid;
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            let mut found = None;
            for i in 0.. {
                let Ok(a) = factory.EnumAdapters1(i) else { break };
                let luid = a.GetDesc1()?.AdapterLuid;
                for j in 0.. {
                    let Ok(o) = a.EnumOutputs(j) else { break };
                    let d = o.GetDesc()?;
                    // Tela girada: a duplicação entrega deitada. Fica com o jeito comum.
                    let straight = matches!(d.Rotation, DXGI_MODE_ROTATION_IDENTITY | DXGI_MODE_ROTATION_UNSPECIFIED);
                    if d.Monitor == monitor && straight && found.is_none() {
                        found = Some((o.cast::<IDXGIOutput1>()?, luid, d.DesktopCoordinates));
                    }
                }
            }
            let Some((output, luid, area)) = found else { return fail() };
            let bridge = if luid != mine || asked("ponte") {
                Some(Bridge { from: Gpu::new(Some((luid.LowPart, luid.HighPart)))?, staging: None })
            } else {
                None
            };
            let mut s = Self {
                pointer: Pointer::new(gpu, cursor),
                gpu: gpu.clone(),
                output,
                monitor: monitor.0 as isize,
                bridge,
                dup: None,
                area,
                clean: None,
                held: false,
                first: true,
                fresh: false,
                retry: Instant::now(),
                light: Light::new(monitor),
                toner: Toner::new(gpu),
                full: None,
            };
            s.open()?;
            Ok(s)
        }
    }

    fn open(&mut self) -> Result<()> {
        let device = &self.bridge.as_ref().map_or(&self.gpu, |b| &b.from).device;
        // Em HDR, pede a imagem inteira; a comum viria com os claros cortados.
        let full = || unsafe {
            let was = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let r = self.output.cast::<IDXGIOutput5>().and_then(|o| o.DuplicateOutput1(device, 0, &[FULL]));
            SetThreadDpiAwarenessContext(was);
            r.ok()
        };
        self.dup = Some(match self.light.white().and_then(|_| full()) {
            Some(d) => d,
            None => unsafe { self.output.DuplicateOutput(device)? },
        });
        self.full = None;
        self.first = true;
        Ok(())
    }

    /// Espera a próxima mudança na tela, no máximo por `d`.
    pub fn wait(&mut self, d: Duration) -> bool {
        if self.fresh {
            return true;
        }
        let Some(dup) = self.dup.clone() else {
            // O Windows tomou a tela (aviso de administrador, jogo em tela cheia abrindo...).
            std::thread::sleep(d.min(Duration::from_millis(15)));
            if self.retry.elapsed() > Duration::from_millis(100) {
                self.retry = Instant::now();
                if let Ok(d) = unsafe { self.output.GetDesc() } {
                    self.area = d.DesktopCoordinates;
                    self.monitor = d.Monitor.0 as isize;
                    self.light = Light::new(d.Monitor);
                }
                let _ = self.open();
            }
            return false;
        };
        self.give_back();
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut res = None;
        match unsafe { dup.AcquireNextFrame(d.as_millis() as u32, &mut info, &mut res) } {
            Ok(()) => {
                self.held = true;
                let moved = self.pointer.moved(&self.area, None);
                // Mesmo quando só o cursor andou, vem a imagem inteira da tela.
                if info.LastPresentTime != 0 || self.first || moved {
                    let r = res.map(|r| r.cast()).transpose().and_then(|t| t.map_or(Ok(false), |t| self.keep(t).map(|_| true)));
                    self.fresh = matches!(r, Ok(true));
                    self.first &= !self.fresh;
                }
            }
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                self.fresh = false;
            }
            Err(_) => {
                self.dup = None;
                self.retry = Instant::now();
            }
        }
        self.fresh
    }

    fn give_back(&mut self) {
        if std::mem::take(&mut self.held) {
            if self.bridge.is_none() && self.full.is_none() {
                self.clean = None;
            }
            if let Some(d) = &self.dup {
                let _ = unsafe { d.ReleaseFrame() };
            }
        }
    }

    /// A imagem é usada direto; vinda de outra placa, passa pela memória do PC.
    fn keep(&mut self, t: ID3D11Texture2D) -> Result<()> {
        unsafe {
            let (w, h) = size_of(&t);
            let hdr = is_full(&t);
            if self.bridge.is_none() && !hdr {
                self.clean = Some(t);
                return Ok(());
            }
            let format = if hdr { FULL } else { BGRA };
            let own = if hdr { &mut self.full } else { &mut self.clean };
            if own.as_ref().is_none_or(|c| size_of(c) != (w, h)) {
                *own = Some(self.gpu.texture(w, h, format, (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32, false)?);
            }
            let clean = own.clone().unwrap();
            let Some(b) = &mut self.bridge else {
                self.gpu.ctx.CopyResource(&clean, &t);
                return self.tone(&clean);
            };
            if b.staging.as_ref().is_none_or(|c| size_of(c) != (w, h) || is_full(c) != hdr) {
                b.staging = Some(b.from.texture(w, h, format, 0, true)?);
            }
            let staging = b.staging.as_ref().unwrap();
            b.from.ctx.CopyResource(staging, &t);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            b.from.ctx.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            self.gpu.ctx.UpdateSubresource(&clean, 0, None, map.pData, map.RowPitch, 0);
            b.from.ctx.Unmap(staging, 0);
            if hdr {
                self.tone(&clean)
            } else {
                Ok(())
            }
        }
    }

    fn tone(&mut self, full: &ID3D11Texture2D) -> Result<()> {
        self.clean = Some(self.toner.convert(full, size_of(full), self.light.white().unwrap_or(1.0))?);
        Ok(())
    }

    pub fn latest(&mut self) -> Option<Frame> {
        let m = HMONITOR(self.monitor as _);
        self.light.check(|| m);
        if !self.wait(Duration::ZERO) {
            let full = self.full.clone()?;
            self.clean = Some(self.toner.settle(&full, size_of(&full), self.light.white()?)?);
        }
        self.fresh = false;
        let clean = self.clean.clone()?;
        let content = size_of(&clean);
        Some(Frame { content, mark: self.pointer.mark(&clean, content), texture: clean })
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.give_back();
    }
}

// ---------- Uma janela

/// Cor de fundo do espelho: se ela aparecer, o Windows não desenhou a janela nele.
const EMPTY: u32 = 0x00B1_0CA7;

/// Janela nossa, fora da tela, onde o Windows espelha a janela escolhida.
pub struct Host {
    pub hwnd: isize,
}

/// O que se vê da janela (sem a sombra em volta) e onde ela começa dentro do espelho.
fn bounds(h: HWND) -> Option<(RECT, POINT)> {
    unsafe {
        let (mut full, mut seen) = (RECT::default(), RECT::default());
        GetWindowRect(h, &mut full).ok()?;
        let ok = DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut seen as *mut _ as _, std::mem::size_of::<RECT>() as u32);
        if ok.is_err() || seen.right <= seen.left || seen.bottom <= seen.top {
            seen = full;
        }
        Some((seen, POINT { x: seen.left - full.left, y: seen.top - full.top }))
    }
}

/// Minimizada, ou em outra área de trabalho: não há o que espelhar.
fn hidden(h: HWND) -> bool {
    let mut cloaked = 0u32;
    unsafe {
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        cloaked != 0 || IsIconic(h).as_bool() || !IsWindowVisible(h).as_bool()
    }
}

unsafe extern "system" fn host_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_CLOSE => {
            let _ = DestroyWindow(h);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(h, m, w, l),
    }
}

impl Host {
    pub fn new(source: HWND) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let source = source.0 as isize;
        if !crate::guard::spawn("espelho", move || Self::live(HWND(source as _), &tx)) {
            return fail();
        }
        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(hwnd)) => Ok(Self { hwnd }),
            Ok(Err(e)) => Err(e),
            Err(_) => fail(),
        }
    }

    fn live(source: HWND, tx: &mpsc::Sender<Result<isize>>) {
        unsafe {
            let made = Self::make(source);
            let (h, thumb) = match made {
                Ok(m) => m,
                Err(e) => {
                    let _ = tx.send(Err(e));
                    return;
                }
            };
            let mut last = None;
            Self::follow(h, source, thumb, &mut last);
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            SetTimer(Some(h), 1, 50, None);
            if tx.send(Ok(h.0 as isize)).is_err() {
                let _ = DestroyWindow(h);
            }
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                if m.message == WM_TIMER {
                    Self::follow(h, source, thumb, &mut last);
                } else {
                    DispatchMessageW(&m);
                }
            }
            let _ = DwmUnregisterThumbnail(thumb);
        }
    }

    unsafe fn make(source: HWND) -> Result<(HWND, isize)> {
        let class = w!("BlayLiveEspelho");
        let me = GetModuleHandleW(None)?;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(host_proc),
                hInstance: me.into(),
                lpszClassName: class,
                hbrBackground: CreateSolidBrush(COLORREF(EMPTY)),
                ..Default::default()
            });
        });
        let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let h = CreateWindowExW(ex, class, w!("BlayLive espelho"), WS_POPUP, -30_000, -30_000, 64, 64, None, None, Some(me.into()), None)?;
        match DwmRegisterThumbnail(h, source) {
            Ok(t) => Ok((h, t)),
            Err(e) => {
                let _ = DestroyWindow(h);
                Err(e)
            }
        }
    }

    /// Acompanha o tamanho da janela original.
    unsafe fn follow(h: HWND, source: HWND, thumb: isize, last: &mut Option<(i32, i32, POINT)>) {
        if IsIconic(source).as_bool() {
            return;
        }
        let Some((r, skip)) = bounds(source) else { return };
        let (w, t) = (r.right - r.left, r.bottom - r.top);
        if w < 2 || t < 2 || *last == Some((w, t, skip)) {
            return;
        }
        *last = Some((w, t, skip));
        let _ = SetWindowPos(h, None, 0, 0, w, t, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = DwmUpdateThumbnailProperties(
            thumb,
            &DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: RECT { left: 0, top: 0, right: w, bottom: t },
                rcSource: RECT { left: skip.x, top: skip.y, right: skip.x + w, bottom: skip.y + t },
                opacity: 255,
                fVisible: true.into(),
                fSourceClientAreaOnly: false.into(),
            },
        );
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(Some(HWND(self.hwnd as _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

/// Confere o espelho nos primeiros quadros e põe o cursor por cima.
pub struct Mirror {
    pub host: Host,
    gpu: Gpu,
    source: isize,
    clean: Option<(ID3D11Texture2D, (u32, u32))>,
    pointer: Pointer,
    checked: bool,
    since: Instant,
}

impl Mirror {
    pub fn new(gpu: &Gpu, source: HWND, cursor: bool) -> Result<Self> {
        Ok(Self {
            host: Host::new(source)?,
            gpu: gpu.clone(),
            source: source.0 as isize,
            clean: None,
            pointer: Pointer::new(gpu, cursor),
            checked: false,
            since: Instant::now(),
        })
    }

    /// `frame`: o que chegou do espelho, se chegou. Devolve a imagem com o cursor, se algo mudou.
    /// Erro = o espelho não funciona neste PC.
    pub fn latest(&mut self, frame: Option<Frame>) -> Result<Option<Frame>> {
        let new = frame.is_some();
        let h = HWND(self.source as _);
        if !self.checked && (MIRROR_OK.load(Relaxed) || hidden(h)) {
            self.since = Instant::now();
        }
        if let Some(f) = frame {
            if !self.checked {
                if self.empty(&f)? {
                    return if self.since.elapsed() > Duration::from_millis(1000) { fail() } else { Ok(None) };
                }
                self.checked = true;
                MIRROR_OK.store(true, Relaxed);
            }
            self.clean = Some((f.texture, f.content));
        } else if !self.checked && self.since.elapsed() > Duration::from_millis(2500) {
            return fail();
        }
        let moved = bounds(h).is_some_and(|(area, _)| self.pointer.moved(&area, Some(h)));
        let Some((clean, content)) = self.clean.as_ref().filter(|_| new || moved) else { return Ok(None) };
        Ok(Some(Frame { content: *content, mark: self.pointer.mark(clean, *content), texture: clean.clone() }))
    }

    /// Só a cor de fundo do espelho em vários pontos: o Windows não espelhou a janela.
    fn empty(&self, f: &Frame) -> Result<bool> {
        unsafe {
            let (w, h) = (f.content.0.min(size_of(&f.texture).0), f.content.1.min(size_of(&f.texture).1));
            let one = self.gpu.texture(8, 1, BGRA, 0, true)?;
            for i in 0..8u32 {
                let (x, y) = ((w * (i + 1) / 9).min(w - 1), (h * (8 - i) / 9).min(h - 1));
                let from = D3D11_BOX { left: x, top: y, front: 0, right: x + 1, bottom: y + 1, back: 1 };
                self.gpu.ctx.CopySubresourceRegion(&one, 0, i, 0, 0, &f.texture, 0, Some(&from));
            }
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.gpu.ctx.Map(&one, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let px = std::slice::from_raw_parts(map.pData as *const [u8; 4], 8);
            // EMPTY está na ordem do Windows (0x00BBGGRR); a imagem, em B, G, R.
            let (b, g, r) = ((EMPTY >> 16) as u8, (EMPTY >> 8) as u8, EMPTY as u8);
            let all = px.iter().all(|p| p[0].abs_diff(b) < 4 && p[1].abs_diff(g) < 4 && p[2].abs_diff(r) < 4);
            self.gpu.ctx.Unmap(&one, 0);
            Ok(all)
        }
    }
}

// ---------- Prévia da tela inteira

/// Foto da tela no tamanho pedido, em RGBA. Não disputa a duplicação com a transmissão.
pub fn photo(monitor: HMONITOR, (w, h): (u32, u32)) -> Option<Vec<u8>> {
    unsafe {
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(monitor, &mut info).ok().ok()?;
        let r = info.rcMonitor;
        let (sw, sh) = ((r.right - r.left).max(1), (r.bottom - r.top).max(1));
        let k = (w as f64 / sw as f64).min(h as f64 / sh as f64);
        let (dw, dh) = ((sw as f64 * k).round() as i32, (sh as f64 * k).round() as i32);
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let head = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let out = CreateDIBSection(Some(dc), &head, DIB_RGB_COLORS, &mut bits, None, 0).ok().and_then(|b| {
            let old = SelectObject(dc, b.into());
            SetStretchBltMode(dc, HALFTONE);
            let ok = StretchBlt(dc, (w as i32 - dw) / 2, (h as i32 - dh) / 2, dw, dh, Some(screen), r.left, r.top, sw, sh, SRCCOPY).as_bool();
            let _ = GdiFlush();
            let px = ok.then(|| {
                let src = std::slice::from_raw_parts(bits as *const [u8; 4], (w * h) as usize);
                src.iter().flat_map(|p| [p[2], p[1], p[0], 255]).collect()
            });
            SelectObject(dc, old);
            let _ = DeleteObject(b.into());
            px
        });
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        out
    }
}

/// Anota que o espelho não serve neste PC.
pub fn give_up() {
    if !NO_MIRROR.swap(true, Relaxed) {
        crate::guard::note("o espelho da janela saiu vazio; usando a captura comum");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_com_transparencia_mascara_e_inversao() {
        // Com transparência própria, a máscara não conta.
        let (c, i) = blend(&[0x80FF_0000, 0, 0xFF00_00FF], &[true, true, false]);
        assert_eq!((c, i), (vec![0x8080_0000, 0, 0xFF00_00FF], None));
        // Sem ela: preto, branco, transparente e invertido.
        let (c, i) = blend(&[0, 0xFF_FFFF, 0, 0xFF_FFFF], &[false, false, true, true]);
        assert_eq!(c, [0xFF00_0000, 0xFFFF_FFFF, 0, 0]);
        assert_eq!(i, Some(vec![0, 0, 0, 0xFFFF_FFFF]));
    }

    #[test]
    fn le_os_cursores_do_windows() {
        for id in [IDC_ARROW, IDC_IBEAM, IDC_HAND, IDC_SIZEALL] {
            let s = Shape::read(unsafe { LoadCursorW(None, id).unwrap() }).unwrap();
            assert_eq!(s.color.len(), (s.size.0 * s.size.1) as usize);
            assert!(s.color.iter().any(|c| c >> 24 != 0) || s.invert.is_some());
            assert!(s.hot.0 < s.size.0 as i32 && s.hot.1 < s.size.1 as i32);
        }
    }
}
