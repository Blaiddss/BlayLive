//! Acesso à internet pelo Windows: a conexão segura do link (`relay.rs`), o código de cada
//! transmissão e o aviso de servidores disponíveis.
use crate::guard;
use crate::relay::{self, Wire};
use std::io::{Error, ErrorKind};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

pub type Secure = native_tls::TlsStream<TcpStream>;

impl Wire for Secure {
    fn raw(&self) -> &TcpStream {
        self.get_ref()
    }
}

/// Acesso à internet com os certificados do Windows.
pub fn agent_builder(timeout: u64) -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout)))
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
}

/// Conexão segura com o servidor do link.
pub fn connect() -> std::io::Result<Secure> {
    let mut all: Vec<_> = (relay::host(), 443).to_socket_addrs()?.collect();
    // Muita rede tem IPv6 pela metade: o IPv4 vai primeiro.
    all.sort_by_key(|a| a.is_ipv6());
    let mut last = Error::from(ErrorKind::NotFound);
    for a in all {
        match TcpStream::connect_timeout(&a, Duration::from_secs(4)) {
            Ok(s) => {
                s.set_read_timeout(Some(Duration::from_secs(8)))?;
                s.set_write_timeout(Some(Duration::from_secs(8)))?;
                let tls = native_tls::TlsConnector::new().map_err(Error::other)?;
                return tls.connect(relay::host(), s).map_err(|e| Error::other(e.to_string()));
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn random() -> u128 {
    unsafe { windows::Win32::System::Com::CoCreateGuid() }.unwrap_or_default().to_u128()
}

/// Prova, só entre este PC e o servidor, de que o código é desta transmissão.
pub fn new_key() -> String {
    format!("{:032x}", random())
}

/// Código de 6 letras/números, sem os que se confundem (0/O, 1/I/L).
pub fn new_code() -> String {
    const CHARS: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
    let g = random();
    let mut n = g ^ (g >> 64);
    (0..6)
        .map(|_| {
            let c = CHARS[(n % CHARS.len() as u128) as usize] as char;
            n /= CHARS.len() as u128;
            c
        })
        .collect()
}

/// 0 = ainda não perguntou, 1 = disponíveis, 2 = indisponíveis.
static ONLINE: AtomicU8 = AtomicU8::new(0);
static ASKING: AtomicBool = AtomicBool::new(false);
static ASKED: AtomicU64 = AtomicU64::new(0);
static BORN: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Os servidores do link respondem? Pergunta sozinho de vez em quando, sem travar quem chama; só é
/// chamado com a janela à vista, então escondido na setinha ele não gasta nada.
pub fn online() -> Option<bool> {
    let now = ONLINE.load(Relaxed);
    let every = if now == 1 { 120 } else { 10 };
    let secs = BORN.elapsed().as_secs() + 1;
    let asked = ASKED.load(Relaxed);
    if (asked == 0 || secs >= asked + every) && !ASKING.swap(true, Relaxed) {
        ASKED.store(secs, Relaxed);
        if !guard::spawn("servidores", || {
            let ok = guard::catch(ask).unwrap_or(false);
            ONLINE.store(if ok { 1 } else { 2 }, Relaxed);
            ASKING.store(false, Relaxed);
        }) {
            ASKING.store(false, Relaxed);
        }
    }
    (now != 0).then_some(now == 1)
}

/// Uma falha sozinha pode ser um soluço da rede: só vale depois da segunda.
fn ask() -> bool {
    let one = || {
        let agent: ureq::Agent = agent_builder(6).build().into();
        let r = agent.get(format!("https://{}/estado", relay::host())).call();
        r.and_then(|mut r| r.body_mut().read_to_string()).is_ok_and(|t| t == "blaylive")
    };
    one() || {
        std::thread::sleep(Duration::from_millis(700));
        one()
    }
}

/// Até a 1.9.2 o link usava um programa à parte (cloudflared, 60 MB): apaga o que ele deixou.
pub fn clean() {
    let Ok(dir) = std::env::var("LOCALAPPDATA") else { return };
    let Ok(all) = std::fs::read_dir(std::path::Path::new(&dir).join("BlayLive")) else { return };
    for f in all.flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if name.starts_with("cloudflared-") || name == "tunnel.yml" || name == "tunel.json" {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codigo_muda_a_cada_transmissao() {
        let v: std::collections::HashSet<_> = (0..200).map(|_| new_code()).collect();
        assert_eq!(v.len(), 200);
        assert!(v.iter().all(|c| c.len() == 6));
        assert!(new_key().len() == 32 && new_key() != new_key());
    }

    /// Usa a internet: a prévia do perfil do Discord chega ao link, e some quando a transmissão acaba.
    #[test]
    #[ignore]
    fn previa_chega_ao_link() {
        use crate::guard::Hold;
        let hub = std::sync::Arc::new(crate::server::Hub::new(new_code(), vec![0]));
        *hub.photo.hold() = Some(b"previa".to_vec());
        hub.photo_new.store(true, Relaxed);
        let live = hub.clone();
        let relay = std::thread::spawn(move || relay::run(&live, &new_key(), connect, |_| {}));
        let get = || {
            let agent: ureq::Agent = agent_builder(6).build().into();
            let r = agent.get(format!("https://{}/{}/previa.jpg", relay::host(), hub.code)).call();
            r.and_then(|mut r| r.body_mut().read_to_vec()).ok()
        };
        let mut got = None;
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(250));
            got = get();
            if got.is_some() {
                break;
            }
        }
        assert_eq!(got.as_deref(), Some(&b"previa"[..]));
        hub.close();
        relay.join().unwrap();
        assert_eq!(get(), None);
    }

    /// Usa a internet: `.\build.ps1 test '--' --ignored servidor_responde`.
    #[test]
    #[ignore]
    fn servidor_responde() {
        assert!(ask());
        connect().unwrap();
    }
}
