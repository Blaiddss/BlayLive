//! Rede de proteção: uma falha em uma parte não fecha o programa, e o motivo fica anotado em
//! `%LOCALAPPDATA%\BlayLive\falhas.txt` (só neste PC; nada é enviado).
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use windows::Win32::System::Diagnostics::Debug::{SetUnhandledExceptionFilter, EXCEPTION_POINTERS};

/// `lock` que continua valendo mesmo se outra parte falhou enquanto segurava a trava.
pub trait Hold<T> {
    fn hold(&self) -> MutexGuard<'_, T>;
}

impl<T> Hold<T> for Mutex<T> {
    fn hold(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Tamanho máximo das anotações; passou disso, recomeça.
const MAX: u64 = 64 * 1024;

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("BlayLive/falhas.txt"))
}

/// Anota uma falha: hora, versão, parte do programa e motivo.
pub fn note(text: &str) {
    let Some(p) = path() else { return };
    let _ = std::fs::create_dir_all(p.with_file_name(""));
    let fresh = std::fs::metadata(&p).is_ok_and(|m| m.len() > MAX);
    let f = std::fs::OpenOptions::new().create(true).write(true).append(!fresh).truncate(fresh).open(&p);
    if let Ok(mut f) = f {
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let part = std::thread::current().name().unwrap_or("?").to_string();
        let _ = writeln!(
            f,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02} v{} [{part}] {text}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, env!("CARGO_PKG_VERSION")
        );
    }
}

/// Tira do motivo o que pode ser do usuário: o Rust põe o texto que causou a falha entre crases.
fn tidy(why: &str) -> String {
    why.split('`').next().unwrap_or("").replace(['\r', '\n'], " ").chars().take(300).collect()
}

/// Liga as anotações. Chamado uma vez, ao abrir.
pub fn install() {
    std::panic::set_hook(Box::new(|i| {
        let why = i.payload_as_str().unwrap_or("sem detalhe");
        let at = i.location().map_or(String::new(), |l| format!(" em {}:{}", l.file(), l.line()));
        note(&format!("{}{at}", tidy(why)));
    }));
    unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
}

/// Falha fora do Rust (quase sempre no driver de vídeo): não dá para continuar, mas anota onde foi.
unsafe extern "system" fn crashed(info: *const EXCEPTION_POINTERS) -> i32 {
    static ONCE: AtomicBool = AtomicBool::new(false);
    if !ONCE.swap(true, Relaxed) {
        if let Some(r) = info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) {
            let (name, offset) = module(r.ExceptionAddress as usize);
            note(&format!("falha {:08x} em {name}+{offset:x}", r.ExceptionCode.0));
        }
    }
    0 // EXCEPTION_CONTINUE_SEARCH: o Windows registra do jeito dele também.
}

/// Arquivo (sem a pasta) que contém este endereço.
fn module(at: usize) -> (String, usize) {
    use windows::core::PCWSTR;
    use windows::Win32::System::LibraryLoader::*;
    unsafe {
        let mut m = Default::default();
        let how = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        if GetModuleHandleExW(how, PCWSTR(at as *const u16), &mut m).is_err() {
            return ("?".into(), at);
        }
        let mut buf = [0u16; 600];
        let n = GetModuleFileNameW(Some(m), &mut buf) as usize;
        let full = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
        (full.rsplit('\\').next().unwrap_or("?").to_string(), at - m.0 as usize)
    }
}

/// Roda `f`; se ela falhar, anota e devolve `None` em vez de derrubar o programa.
pub fn catch<T>(f: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(f)).ok()
}

/// Roda `f` de novo sempre que ela falhar, até `stop`.
pub fn again(stop: &AtomicBool, mut f: impl FnMut()) {
    while catch(&mut f).is_none() && !stop.load(Relaxed) {
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Abre uma thread protegida. `false` = o Windows não tinha recursos para abrir.
pub fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> bool {
    let r = std::thread::Builder::new().name(name.into()).spawn(move || {
        catch(f);
    });
    if let Err(e) = &r {
        note(&format!("não abriu a parte {name}: {e}"));
    }
    r.is_ok()
}

/// Falhas de propósito, só em cópias de teste (`BLAYLIVE_FALHA` ao compilar).
pub fn drill(part: &str) {
    if option_env!("BLAYLIVE_FALHA").is_none() {
        return;
    }
    static DONE: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let asked = std::env::args().any(|a| a.strip_prefix("falha=").is_some_and(|l| l.split(',').any(|x| x == part)));
    static START: std::sync::LazyLock<std::time::Instant> = std::sync::LazyLock::new(std::time::Instant::now);
    if asked && START.elapsed() > Duration::from_secs(12) && !DONE.hold().iter().any(|d| d == part) {
        DONE.hold().push(part.into());
        panic!("falha de teste em {part}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn falha_em_uma_parte_nao_derruba_as_outras() {
        let m = Arc::new(Mutex::new(1));
        let k = m.clone();
        assert!(catch(move || {
            let _g = k.lock().unwrap();
            panic!("de propósito");
        })
        .is_none());
        assert!(m.is_poisoned());
        *m.hold() += 1;
        assert_eq!(*m.hold(), 2);

        let (stop, mut n) = (AtomicBool::new(false), 0);
        again(&stop, || {
            n += 1;
            assert!(n >= 2, "só a primeira falha");
        });
        assert_eq!(n, 2);
    }

    #[test]
    fn anotacao_nao_leva_texto_do_usuario() {
        assert_eq!(tidy("byte index 1 is not a char boundary; it is inside 'é' of `é o meu título`"), "byte index 1 is not a char boundary; it is inside 'é' of ");
        assert_eq!(tidy("a\r\nb"), "a  b");
    }
}
