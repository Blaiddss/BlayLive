//! Lista de telas/janelas e captura pela Windows Graphics Capture (a mesma API do Discord/OBS).
use crate::gfx::{Gpu, Scaler};
use crate::lang::Msg;
use crate::{msg, procs};
use std::time::{Duration, Instant};
use windows::core::{Interface, Result, BOOL, PWSTR};
use windows::Foundation::TimeSpan;
use windows::Graphics::Capture::*;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Target {
    /// HMONITOR
    Screen(isize),
    /// HWND
    Window(isize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub target: Target,
    /// Título da janela; nas telas, só o número (vazio quando há uma). Para mostrar, use `name`.
    pub title: String,
    /// Nome do executável, ou a resolução no caso de telas.
    pub detail: String,
    pub pid: u32,
    pub minimized: bool,
}

impl Source {
    pub fn name(&self) -> Msg {
        let n = &self.title;
        match self.target {
            Target::Window(_) => n.clone().into(),
            Target::Screen(_) if n.is_empty() => msg!("Tela inteira", "Entire screen"),
            Target::Screen(_) => msg!("Tela {n}", "Screen {n}"),
        }
    }
}

pub fn screens() -> Vec<Source> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, p: LPARAM) -> BOOL {
        let list = &mut *(p.0 as *mut Vec<(bool, Source)>);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(m, &mut info.monitorInfo as *mut _ as *mut _).as_bool() {
            let r = info.monitorInfo.rcMonitor;
            let mut mode = DEVMODEW {
                dmSize: std::mem::size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            let name = windows::core::PCWSTR(info.szDevice.as_ptr());
            let _ = EnumDisplaySettingsW(name, ENUM_CURRENT_SETTINGS, &mut mode);
            list.push((
                info.monitorInfo.dwFlags & 1 != 0,
                Source {
                    target: Target::Screen(m.0 as isize),
                    title: String::new(),
                    detail: format!(
                        "{}×{} · {} Hz",
                        r.right - r.left,
                        r.bottom - r.top,
                        mode.dmDisplayFrequency
                    ),
                    pid: 0,
                    minimized: false,
                },
            ));
        }
        true.into()
    }
    let mut list: Vec<(bool, Source)> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut list as *mut _ as isize));
    }
    list.sort_by_key(|(primary, _)| !*primary);
    let many = list.len() > 1;
    list.into_iter()
        .enumerate()
        .map(|(i, (_, mut s))| {
            s.title = if many {
                (i + 1).to_string()
            } else {
                String::new()
            };
            s
        })
        .collect()
}

pub fn windows() -> Vec<Source> {
    unsafe extern "system" fn each(h: HWND, p: LPARAM) -> BOOL {
        (*(p.0 as *mut Vec<HWND>)).push(h);
        true.into()
    }
    let mut handles: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut handles as *mut _ as isize));
    }
    let me = std::process::id();
    handles
        .into_iter()
        .filter_map(|h| unsafe {
            if !IsWindowVisible(h).as_bool() || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
                return None;
            }
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TOOLWINDOW.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0 {
                return None;
            }
            // Janelas de apps da loja suspensos ficam "visíveis", porém ocultas pelo DWM.
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
            if cloaked != 0 {
                return None;
            }
            let mut buf = [0u16; 512];
            let n = GetWindowTextW(h, &mut buf);
            if n == 0 {
                return None;
            }
            let title = String::from_utf16_lossy(&buf[..n as usize]);
            let mut cls = [0u16; 64];
            let n = GetClassNameW(h, &mut cls);
            if matches!(
                String::from_utf16_lossy(&cls[..n as usize]).as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd"
            ) {
                return None;
            }
            let minimized = IsIconic(h).as_bool();
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            if !minimized && (r.right - r.left < 80 || r.bottom - r.top < 60) {
                return None;
            }
            let pid = window_pid(h);
            if pid == me || pid == 0 {
                return None;
            }
            let detail = exe_name(pid);
            Some(Source {
                target: Target::Window(h.0 as isize),
                title,
                detail,
                pid,
                minimized,
            })
        })
        .collect()
}

/// PID real da janela. Apps da loja ficam dentro do ApplicationFrameHost.exe, então é
/// preciso achar a janela filha para capturar o som do programa certo.
fn window_pid(h: HWND) -> u32 {
    unsafe extern "system" fn child(h: HWND, p: LPARAM) -> BOOL {
        let (host, found) = &mut *(p.0 as *mut (u32, u32));
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid != 0 && pid != *host {
            *found = pid;
            return false.into();
        }
        true.into()
    }
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if exe_name(pid).eq_ignore_ascii_case("ApplicationFrameHost.exe") {
            let mut st = (pid, 0u32);
            let _ = EnumChildWindows(Some(h), Some(child), LPARAM(&mut st as *mut _ as isize));
            if st.1 != 0 {
                return st.1;
            }
        }
        pid
    }
}

pub fn exe_name(pid: u32) -> String {
    use windows::Win32::System::Threading::*;
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return procs::name_of(pid).unwrap_or_default();
        };
        let mut buf = [0u16; 600];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = CloseHandle(p);
        if ok.is_err() {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        path.rsplit('\\').next().unwrap_or("").to_string()
    }
}

pub fn alive(t: Target) -> bool {
    match t {
        Target::Screen(_) => true,
        Target::Window(h) => unsafe { IsWindow(Some(HWND(h as _))).as_bool() },
    }
}

/// Se a janela é um jogo em tela cheia *exclusiva* e está na frente, devolve o monitor dela.
pub fn exclusive_fullscreen_monitor(t: Target) -> Option<Target> {
    let Target::Window(h) = t else { return None };
    unsafe {
        let h = HWND(h as _);
        if GetForegroundWindow() != h
            || SHQueryUserNotificationState().ok()? != QUNS_RUNNING_D3D_FULL_SCREEN
        {
            return None;
        }
        Some(Target::Screen(
            MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST).0 as isize,
        ))
    }
}

pub struct Capturer {
    gpu: Gpu,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
    /// Mantém o quadro vivo enquanto a textura dele está em uso.
    held: Option<Direct3D11CaptureFrame>,
}

pub struct Frame {
    pub texture: ID3D11Texture2D,
    pub content: (u32, u32),
}

const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

impl Capturer {
    pub fn new(gpu: &Gpu, target: Target, cursor: bool, fps: u32) -> Result<Self> {
        unsafe {
            let interop =
                windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = match target {
                Target::Screen(m) => interop.CreateForMonitor(HMONITOR(m as _))?,
                Target::Window(h) => interop.CreateForWindow(HWND(h as _))?,
            };
            let mut size = item.Size()?;
            size.Width = size.Width.max(2);
            size.Height = size.Height.max(2);
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&gpu.winrt, FORMAT, 3, size)?;
            let session = pool.CreateCaptureSession(&item)?;
            let _ = session.SetIsCursorCaptureEnabled(cursor);
            // Windows 11: sem a borda amarela e sem o limite padrão de 60 quadros.
            let _ = session.SetIsBorderRequired(false);
            let _ = session.SetMinUpdateInterval(TimeSpan {
                Duration: 10_000_000 / (fps.max(1) as i64 * 2),
            });
            session.StartCapture()?;
            Ok(Self {
                gpu: gpu.clone(),
                pool,
                session,
                size,
                held: None,
            })
        }
    }

    /// Quadro mais novo disponível, se houver algum desde a última chamada.
    pub fn latest(&mut self) -> Option<Frame> {
        let mut newest = None;
        while let Ok(f) = self.pool.TryGetNextFrame() {
            newest = Some(f);
        }
        let frame = newest?;
        let content = frame.ContentSize().ok()?;
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface().ok()?.cast().ok()?;
        let texture: ID3D11Texture2D = unsafe { access.GetInterface().ok()? };
        if content.Width > 0
            && content.Height > 0
            && (content.Width != self.size.Width || content.Height != self.size.Height)
        {
            self.size = content;
            let _ = self.pool.Recreate(&self.gpu.winrt, FORMAT, 3, content);
        }
        self.held = Some(frame);
        Some(Frame {
            texture,
            content: (content.Width.max(1) as u32, content.Height.max(1) as u32),
        })
    }
}

impl Drop for Capturer {
    fn drop(&mut self) {
        self.held = None;
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

pub const THUMB: (u32, u32) = (800, 450);

/// Tira uma "foto" pequena de uma janela ou tela, redimensionada pela GPU.
pub struct Thumbnailer {
    gpu: Gpu,
    scaler: Scaler,
    small: ID3D11Texture2D,
    staging: ID3D11Texture2D,
}

impl Thumbnailer {
    pub fn new() -> Result<Self> {
        let gpu = Gpu::new(None)?;
        let (w, h) = THUMB;
        let fmt = DXGI_FORMAT_B8G8R8A8_UNORM;
        Ok(Self {
            scaler: Scaler::new(&gpu, w, h, false),
            small: gpu.texture(w, h, fmt, D3D11_BIND_RENDER_TARGET.0 as u32, false)?,
            staging: gpu.texture(w, h, fmt, 0, true)?,
            gpu,
        })
    }

    pub fn lost(&self) -> bool {
        self.gpu.lost()
    }

    /// Devolve pixels RGBA no tamanho [`THUMB`].
    pub fn shot(&mut self, target: Target) -> Option<Vec<u8>> {
        let mut cap = Capturer::new(&self.gpu, target, false, 60).ok()?;
        let start = Instant::now();
        let frame = loop {
            if let Some(f) = cap.latest() {
                break f;
            }
            if start.elapsed() > Duration::from_millis(400) {
                return None;
            }
            std::thread::sleep(Duration::from_millis(8));
        };
        self.scaler
            .convert(&frame.texture, frame.content, &self.small)
            .ok()?;
        let (w, h) = (THUMB.0 as usize, THUMB.1 as usize);
        let mut out = vec![255u8; w * h * 4];
        unsafe {
            self.gpu.ctx.CopyResource(&self.staging, &self.small);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.gpu
                .ctx
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
                .ok()?;
            for y in 0..h {
                let row = std::slice::from_raw_parts(
                    (map.pData as *const u8).add(y * map.RowPitch as usize),
                    w * 4,
                );
                for (o, i) in out[y * w * 4..].chunks_exact_mut(4).zip(row.chunks_exact(4)) {
                    o[0] = i[2];
                    o[1] = i[1];
                    o[2] = i[0];
                }
            }
            self.gpu.ctx.Unmap(&self.staging, 0);
        }
        Some(out)
    }
}
