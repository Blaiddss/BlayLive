//! A mesma rede de proteção do Windows (`src/guard.rs`): uma falha não fecha o aplicativo.
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};

pub trait Hold<T> {
    fn hold(&self) -> MutexGuard<'_, T>;
}

impl<T> Hold<T> for Mutex<T> {
    fn hold(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| e.into_inner())
    }
}

static DIR: OnceLock<PathBuf> = OnceLock::new();

/// Onde ficam as anotações de falha (só neste celular) e a fita.
pub fn dir() -> PathBuf {
    DIR.get().cloned().unwrap_or_else(std::env::temp_dir)
}

pub fn note(text: &str) {
    let p = dir().join("falhas.txt");
    let fresh = std::fs::metadata(&p).is_ok_and(|m| m.len() > 64 * 1024);
    let f = std::fs::OpenOptions::new().create(true).write(true).append(!fresh).truncate(fresh).open(&p);
    if let Ok(mut f) = f {
        let t = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs());
        let part = std::thread::current().name().unwrap_or("?").to_string();
        let _ = writeln!(f, "{t} v{} [{part}] {text}", env!("CARGO_PKG_VERSION"));
    }
}

pub fn install(dir: PathBuf) {
    if DIR.set(dir).is_ok() {
        std::panic::set_hook(Box::new(|i| {
            let at = i.location().map_or(String::new(), |l| format!(" em {}:{}", l.file(), l.line()));
            note(&format!("{}{at}", i.payload_as_str().unwrap_or("sem detalhe")));
        }));
    }
}

pub fn catch<T>(f: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(f)).ok()
}

pub fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> bool {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            catch(f);
        })
        .is_ok()
}