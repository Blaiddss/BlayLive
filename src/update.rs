//! Atualização pelo GitHub: vê se saiu versão nova, baixa, confere e troca o próprio .exe.
use crate::guard::{self, Hold};
use crate::tunnel::agent_builder;
use crate::{lang::Msg, msg};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// De onde vêm as versões (`BLAYLIVE_SITE` muda isso ao compilar, só para testes).
const SITE: &str = match option_env!("BLAYLIVE_SITE") {
    Some(s) => s,
    None => "https://github.com/Blaiddss/BlayLive",
};
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Passado ao programa novo, para ele avisar que a troca deu certo.
pub const UPDATED: &str = "--atualizado";

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Current,
    /// Saiu esta versão.
    Available(String),
    /// Baixando esta versão (0 a 1).
    Downloading(String, f32),
    /// O programa novo já abriu: este aqui pode fechar.
    Replaced,
}

static STATE: Mutex<State> = Mutex::new(State::Current);

pub fn state() -> State {
    STATE.hold().clone()
}

fn set(s: State) {
    *STATE.hold() = s;
}

pub fn parse(v: &str) -> Option<[u32; 3]> {
    let mut n = v.trim().trim_start_matches('v').split('.').map(|x| x.parse().ok());
    let r = [n.next()??, n.next()??, n.next()??];
    n.next().is_none().then_some(r)
}

/// A versão mais nova publicada. Lê o endereço para onde o GitHub manda, e não a API, que
/// bloqueia redes com muita gente no mesmo IP.
fn latest(site: &str) -> Result<String, String> {
    let agent: ureq::Agent = agent_builder(15).max_redirects(0).max_redirects_will_error(false).build().into();
    let r = agent.get(format!("{site}/releases/latest")).call().map_err(|e| e.to_string())?;
    let to = r.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or("");
    let v = to.rsplit("/tag/v").next().unwrap_or("");
    parse(v).map(|n| format!("{}.{}.{}", n[0], n[1], n[2])).ok_or("sem versão publicada".into())
}

/// Verifica ao abrir e de seis em seis horas. `wake` redesenha a janela.
pub fn watch(wake: impl Fn() + Send + 'static) {
    guard::spawn("versões", move || {
        clean();
        loop {
            if let Ok(v) = latest(SITE) {
                if parse(&v) > parse(VERSION) && matches!(state(), State::Current | State::Available(_)) {
                    set(State::Available(v));
                    wake();
                }
            }
            std::thread::sleep(Duration::from_secs(6 * 3600));
        }
    });
}

fn beside(exe: &Path, end: &str) -> PathBuf {
    let mut s = exe.as_os_str().to_owned();
    s.push(end);
    s.into()
}

/// De qual versão a pessoa veio: lê o programa antigo, que fica ao lado até ser apagado.
/// Precisa ser chamado antes de `watch`.
pub fn previous() -> Option<[u32; 3]> {
    file_version(&beside(&std::env::current_exe().ok()?, ".antigo"))
}

/// Versão gravada em um .exe do Windows.
fn file_version(exe: &Path) -> Option<[u32; 3]> {
    use windows::core::{w, HSTRING};
    use windows::Win32::Storage::FileSystem::*;
    unsafe {
        let name = HSTRING::from(exe.as_os_str());
        let mut data = vec![0u8; GetFileVersionInfoSizeW(&name, None) as usize];
        if data.is_empty() {
            return None;
        }
        GetFileVersionInfoW(&name, None, data.len() as u32, data.as_mut_ptr() as _).ok()?;
        let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
        let ok = VerQueryValueW(data.as_ptr() as _, w!("\\"), &mut p, &mut n).as_bool();
        if !ok || p.is_null() || (n as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>() {
            return None;
        }
        let i = (p as *const VS_FIXEDFILEINFO).read_unaligned();
        Some([i.dwFileVersionMS >> 16, i.dwFileVersionMS & 0xffff, i.dwFileVersionLS >> 16])
    }
}

/// Apaga o programa antigo, que só libera o arquivo depois de fechar.
fn clean() {
    let Ok(exe) = std::env::current_exe() else { return };
    let _ = std::fs::remove_file(beside(&exe, ".novo"));
    let old = beside(&exe, ".antigo");
    for _ in 0..40 {
        if !old.exists() || std::fs::remove_file(&old).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Baixa e troca em segundo plano; `fail` recebe o motivo se não der.
pub fn install(version: String, wake: impl Fn() + Send + 'static, fail: impl FnOnce(Msg) + Send + 'static) {
    set(State::Downloading(version.clone(), 0.0));
    guard::spawn("atualização", move || {
        let progress = |k: f32| {
            set(State::Downloading(version.clone(), k));
            wake();
        };
        let done = download(SITE, &version, progress).and_then(|data| {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            replace(&exe, &data)?;
            open(&exe)
        });
        match done {
            Ok(()) => set(State::Replaced),
            Err(e) => {
                set(State::Available(version.clone()));
                fail(msg!("Não consegui atualizar: {e}. A versão atual continua funcionando.", "Could not update: {e}. The current version still works."));
            }
        }
        wake();
    });
}

fn download(site: &str, version: &str, progress: impl Fn(f32)) -> Result<Vec<u8>, Msg> {
    let agent: ureq::Agent = agent_builder(900).build().into();
    let url = format!("{site}/releases/download/v{version}/BlayLive.exe");
    let text = |e: ureq::Error| e.to_string();
    let sum = agent.get(format!("{url}.sha256")).call().map_err(text)?.body_mut().read_to_string().map_err(text)?;
    let mut r = agent.get(&url).call().map_err(text)?;
    let total = r.body().content_length().unwrap_or(30_000_000).max(1);
    let mut body = r.body_mut().as_reader().take(300_000_000);
    let (mut data, mut buf, mut told) = (Vec::with_capacity(total.min(300_000_000) as usize), vec![0u8; 65_536], 0);
    loop {
        let n = body.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        let pct = data.len() as u64 * 100 / total;
        if pct != told {
            told = pct;
            progress((pct as f32 / 100.0).min(1.0));
        }
    }
    let want = sum.split_whitespace().next().unwrap_or("");
    if want.len() != 64 || !want.eq_ignore_ascii_case(&sha256(&data)) || !data.starts_with(b"MZ") {
        return Err(msg!("o arquivo chegou incompleto ou diferente do publicado", "the file arrived incomplete or different from the published one"));
    }
    Ok(data)
}

fn sha256(data: &[u8]) -> String {
    use windows::Win32::Security::Cryptography::*;
    let mut out = [0u8; 32];
    let ok = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) }.is_ok();
    if ok { out.iter().map(|b| format!("{b:02x}")).collect() } else { String::new() }
}

/// O Windows não deixa sobrescrever um programa aberto, mas deixa mudar o nome dele.
fn replace(exe: &Path, data: &[u8]) -> Result<(), Msg> {
    let (new, old) = (beside(exe, ".novo"), beside(exe, ".antigo"));
    let why = |e: std::io::Error| msg!("a pasta do programa não aceita mudanças ({e})", "the program folder does not allow changes ({e})");
    std::fs::write(&new, data).map_err(why)?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).map_err(why)?;
    std::fs::rename(&new, exe).map_err(|e| {
        let _ = std::fs::rename(&old, exe);
        why(e)
    })
}

/// Abre o programa novo; se ele não abrir, o antigo volta para o lugar.
fn open(exe: &Path) -> Result<(), Msg> {
    let args = std::env::args().skip(1).filter(|a| a != UPDATED);
    std::process::Command::new(exe).args(args).arg(UPDATED).spawn().map(|_| ()).map_err(|e| {
        let _ = std::fs::remove_file(exe);
        let _ = std::fs::rename(beside(exe, ".antigo"), exe);
        msg!("o programa novo não abriu ({e})", "the new version did not open ({e})")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    #[test]
    fn le_a_versao_de_um_programa() {
        let win = std::env::var("SystemRoot").unwrap();
        // Nos arquivos do Windows, ele troca o começo (10.0) por 6.2, por compatibilidade: vale o resto.
        let v = file_version(&Path::new(&win).join("System32/notepad.exe"));
        assert!(v.is_some_and(|v| v[2] >= 19041), "{v:?}");
        assert_eq!(file_version(Path::new("nao-existe.exe")), None);
        assert_eq!(file_version(Path::new("Cargo.toml")), None);
    }

    #[test]
    fn compara_versoes() {
        assert!(parse("1.10.0") > parse("v1.9.9"));
        assert!(parse("1.1.0") == parse("v1.1.0"));
        assert_eq!(parse("2.0"), None);
        assert_eq!(parse("1.2.3-beta"), None);
        assert!(parse(VERSION).is_some());
    }

    /// GitHub de mentira: versão 9.0.0 boa e 9.0.1 com o arquivo estragado.
    fn site() -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let base = url.clone();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut b = [0u8; 4096];
                let n = s.read(&mut b).unwrap_or(0);
                let path = String::from_utf8_lossy(&b[..n]).split(' ').nth(1).unwrap_or("").to_string();
                let (head, body) = if path == "/releases/latest" {
                    (format!("302 Found\r\nLocation: {base}/releases/tag/v9.0.0"), String::new())
                } else if path.ends_with(".sha256") {
                    ("200 OK".into(), format!("{}  BlayLive.exe", sha256(b"MZ programa novo")))
                } else if path.contains("v9.0.1") {
                    ("200 OK".into(), "MZ programa estragado".into())
                } else {
                    ("200 OK".into(), "MZ programa novo".into())
                };
                let _ = write!(s, "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        url
    }

    #[test]
    fn baixa_confere_e_troca() {
        let site = site();
        assert_eq!(latest(&site).unwrap(), "9.0.0");
        let data = download(&site, "9.0.0", |_| {}).unwrap();
        assert!(download(&site, "9.0.1", |_| {}).is_err());

        let dir = std::env::temp_dir().join(format!("blaylive-troca-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Meu BlayLive.exe");
        std::fs::write(&exe, "velho").unwrap();
        replace(&exe, &data).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ programa novo");
        assert_eq!(std::fs::read(beside(&exe, ".antigo")).unwrap(), b"velho");
        assert!(!beside(&exe, ".novo").exists());
        // Não abre (não é um programa de verdade): o antigo volta.
        assert!(open(&exe).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"velho");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
