//! Ícone na setinha da barra de tarefas (com a janela fechada) e início junto com o Windows.
use crate::lang::tr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Fechar a janela deixa o programa na setinha.
pub static KEEP: AtomicBool = AtomicBool::new(false);

const CLASS: PCWSTR = w!("BlayLiveSetinha");
const CLICK: u32 = WM_APP + 1;
const SHOW: u32 = WM_APP + 2;
const OPEN: usize = 1;
const QUIT: usize = 2;

/// O Explorador reiniciou: os ícones precisam ser postos de novo.
static REBORN: AtomicU32 = AtomicU32::new(0);
static LEAVE: AtomicBool = AtomicBool::new(false);

/// Já há um BlayLive na setinha: pede para ele abrir a janela.
pub fn wake_other() -> bool {
    unsafe {
        let Ok(h) = FindWindowW(CLASS, None) else { return false };
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        PostMessageW(Some(h), SHOW, WPARAM(0), LPARAM(0)).is_ok()
    }
}

/// Fica só o ícone, até a pessoa escolher. `true` = abrir a janela; `false` = encerrar.
pub fn wait() -> bool {
    unsafe {
        let Ok(me) = GetModuleHandleW(None) else { return false };
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            REBORN.store(RegisterWindowMessageW(w!("TaskbarCreated")), Relaxed);
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: me.into(), lpszClassName: CLASS, ..Default::default() });
        });
        LEAVE.store(false, Relaxed);
        let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, w!("BlayLive"), WS_POPUP, 0, 0, 0, 0, None, None, Some(me.into()), None) else {
            return false;
        };
        place(h);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
        !LEAVE.load(Relaxed)
    }
}

fn data(h: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 1, ..Default::default() }
}

/// Ligando o PC, a barra de tarefas pode ainda não existir: tenta até conseguir.
unsafe fn place(h: HWND) {
    let mut d = data(h);
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    d.uCallbackMessage = CLICK;
    for (to, c) in d.szTip.iter_mut().zip("BlayLive".encode_utf16()) {
        *to = c;
    }
    static ICON: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
    d.hIcon = HICON(*ICON.get_or_init(|| {
        let mut small = HICON::default();
        if let Ok(exe) = std::env::current_exe() {
            ExtractIconExW(&HSTRING::from(exe.as_os_str()), 0, None, Some(&mut small), 1);
        }
        if small.is_invalid() {
            small = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
        }
        small.0 as isize
    }) as _);
    if Shell_NotifyIconW(NIM_ADD, &d).as_bool() || Shell_NotifyIconW(NIM_MODIFY, &d).as_bool() {
        let _ = KillTimer(Some(h), 1);
    } else {
        SetTimer(Some(h), 1, 1500, None);
    }
}

unsafe fn menu(h: HWND) {
    let Ok(m) = CreatePopupMenu() else { return };
    let _ = AppendMenuW(m, MF_STRING, OPEN, &HSTRING::from(tr("Abrir o BlayLive", "Open BlayLive")));
    let _ = AppendMenuW(m, MF_STRING, QUIT, &HSTRING::from(tr("Encerrar", "Quit")));
    let _ = SetMenuDefaultItem(m, OPEN as u32, 0);
    let mut at = POINT::default();
    let _ = GetCursorPos(&mut at);
    // Sem isto, o menu não some ao clicar fora dele.
    let _ = SetForegroundWindow(h);
    let picked = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, None, h, None);
    let _ = DestroyMenu(m);
    match picked.0 as usize {
        OPEN => leave(h, false),
        QUIT => leave(h, true),
        _ => {}
    }
}

unsafe fn leave(h: HWND, quit: bool) {
    LEAVE.store(quit, Relaxed);
    let _ = DestroyWindow(h);
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        CLICK if l.0 as u32 == WM_LBUTTONUP => leave(h, false),
        CLICK if l.0 as u32 == WM_RBUTTONUP => menu(h),
        SHOW => leave(h, false),
        WM_COMMAND if w.0 == QUIT => leave(h, true),
        WM_CLOSE => leave(h, true),
        WM_TIMER => place(h),
        WM_DESTROY => {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data(h));
            PostQuitMessage(0);
        }
        _ if m != 0 && m == REBORN.load(Relaxed) => place(h),
        _ => return DefWindowProcW(h, m, w, l),
    }
    LRESULT(0)
}

// ---------- Início junto com o Windows

/// Aberto pelo Windows ao ligar o PC.
pub const AT_BOOT: &str = "--inicio";

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
/// Onde o Gerenciador de Tarefas anota o que a pessoa desligou por lá.
const ALLOWED: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run");
const NAME: &str = "BlayLive";

fn command() -> Option<String> {
    Some(format!("\"{}\" {AT_BOOT}", std::env::current_exe().ok()?.display()))
}

fn stored(name: &str) -> Option<String> {
    let (mut buf, mut size) = ([0u16; 1024], 2048u32);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut size)) };
    r.is_ok().then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]))
}

/// Vai abrir junto com o Windows? Se o programa mudou de pasta, corrige o caminho.
pub fn at_boot() -> bool {
    let Some(now) = stored(NAME) else { return false };
    let (mut state, mut size) = ([0u8; 16], 16u32);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, ALLOWED, &HSTRING::from(NAME), RRF_RT_REG_BINARY, None, Some(state.as_mut_ptr() as _), Some(&mut size)) };
    if r.is_ok() && state[0] & 1 == 1 {
        return false;
    }
    if command().is_some_and(|c| c != now) {
        write(NAME, true);
    }
    true
}

pub fn set_at_boot(on: bool) -> bool {
    let ok = write(NAME, on);
    if ok && on {
        let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, ALLOWED, &HSTRING::from(NAME)) };
    }
    ok
}

fn write(name: &str, on: bool) -> bool {
    let name = HSTRING::from(name);
    unsafe {
        if !on {
            let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, &name);
            return r.is_ok() || r == ERROR_FILE_NOT_FOUND;
        }
        let Some(c) = command() else { return false };
        let c: Vec<u16> = c.encode_utf16().chain([0]).collect();
        RegSetKeyValueW(HKEY_CURRENT_USER, RUN, &name, REG_SZ.0, Some(c.as_ptr() as _), c.len() as u32 * 2).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn liga_e_desliga_o_inicio_com_o_windows() {
        let name = format!("BlayLive-teste-{}", std::process::id());
        assert_eq!(stored(&name), None);
        assert!(write(&name, true));
        assert_eq!(stored(&name), command());
        assert!(write(&name, false));
        assert_eq!(stored(&name), None);
        assert!(write(&name, false)); // desligar o que já está desligado
    }
}
