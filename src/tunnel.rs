//! Link público: Cloudflare Tunnel (embutido no programa) + encurtador próprio opcional.
use crate::{lang::Msg, msg};
use std::io::{BufRead, BufReader};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::*;

static PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/cloudflared.z"));
const FULL_SIZE: u64 = include!(concat!(env!("OUT_DIR"), "/cloudflared.len"));
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct Tunnel {
    child: Child,
    job: HANDLE,
    pub url: String,
    /// Já foi visto funcionando pela internet.
    pub ready: bool,
}

unsafe impl Send for Tunnel {}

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

fn agent(timeout: u64) -> ureq::Agent {
    agent_builder(timeout).build().into()
}

fn get(url: &str, accept: &str, timeout: u64) -> Result<String, String> {
    agent(timeout)
        .get(url)
        .header("accept", accept)
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| e.to_string())
}

/// Extrai o cloudflared na primeira transmissão (cerca de meio segundo).
fn unpack() -> Result<PathBuf, String> {
    let dir = PathBuf::from(std::env::var("LOCALAPPDATA").map_err(|e| e.to_string())?).join("BlayLive");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let exe = dir.join(concat!("cloudflared-", env!("CLOUDFLARED_TAG"), ".exe"));
    if std::fs::metadata(&exe).map_or(true, |m| m.len() != FULL_SIZE) {
        let data = miniz_oxide::inflate::decompress_to_vec(PACKED).map_err(|e| e.to_string())?;
        let tmp = dir.join(format!("cloudflared-{}.tmp", std::process::id()));
        std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &exe).map_err(|e| e.to_string())?;
    }
    // Configuração vazia, para não herdar a de quem já usa o cloudflared no PC.
    std::fs::write(dir.join("tunnel.yml"), "").map_err(|e| e.to_string())?;
    Ok(exe)
}

impl Tunnel {
    pub fn open(port: u16) -> Result<Self, Msg> {
        let exe = unpack()?;
        let mut child = Command::new(&exe)
            .args(["tunnel", "--no-autoupdate", "--config"])
            .arg(exe.with_file_name("tunnel.yml"))
            .args(["--url", &format!("http://127.0.0.1:{port}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| msg!("não consegui abrir o túnel: {e}", "could not open the tunnel: {e}"))?;

        // Se o BlayLive fechar (ou travar), o Windows encerra o túnel junto.
        let job = unsafe {
            let job = CreateJobObjectW(None, None).unwrap_or_default();
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let _ = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of_val(&info) as u32,
            );
            let _ = AssignProcessToJobObject(job, HANDLE(child.as_raw_handle()));
            job
        };

        let err = child.stderr.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            // Continua lendo até o fim, para o cloudflared nunca travar com o pipe cheio.
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
        let mut t = Self {
            child,
            job,
            url: String::new(),
            ready: false,
        };
        let start = Instant::now();
        let mut last = String::new();
        let mut connected = false;
        while start.elapsed() < Duration::from_secs(40) {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(line) => {
                    if let Some(u) = find_url(&line) {
                        t.url = u;
                    }
                    connected |= line.contains("Registered tunnel connection");
                    // O aviso de configuração vazia é esperado; a recusa por excesso (429) vem sem "ERR".
                    if (line.contains(" ERR ") && !line.contains("was empty")) || line.contains("failed with status") {
                        last = line;
                    }
                    if connected && !t.url.is_empty() {
                        return Ok(t);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        Err(if last.contains("429") || last.contains("1015") {
            msg!(
                "o serviço de link está com limite de uso agora; tente de novo em alguns minutos",
                "the link service is over its usage limit right now; try again in a few minutes"
            )
        } else if last.is_empty() {
            msg!("sem resposta da internet; confira sua conexão", "no answer from the internet; check your connection")
        } else {
            last.into()
        })
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Espera o endereço novo existir no DNS e responder de verdade pela internet
    /// (costuma levar uns 10 segundos depois que o túnel abre).
    pub fn verify(&mut self, cancelled: impl Fn() -> bool) -> Result<(), Msg> {
        let host = self.url.trim_start_matches("https://");
        let start = Instant::now();
        // Pergunta primeiro via HTTPS: consultar cedo demais no DNS do PC faria o Windows
        // guardar a resposta "não existe". Se esse serviço estiver bloqueado na rede do
        // usuário, segue sem ele depois de um tempo.
        while !self.ready && start.elapsed() < Duration::from_secs(30) && !cancelled() {
            if published(host).unwrap_or(false) {
                break;
            }
            std::thread::sleep(Duration::from_millis(600));
        }
        let mut last = msg!("o endereço ainda não apareceu na internet", "the address is not on the internet yet");
        while start.elapsed() < Duration::from_secs(90) && !cancelled() {
            match get(&format!("{}/ping", self.url), "text/plain", 8) {
                Ok(b) if b == "blaylive" => {
                    self.ready = true;
                    return Ok(());
                }
                Ok(_) => last = msg!("resposta inesperada do link", "unexpected answer from the link"),
                Err(e) => last = e.into(),
            }
            std::thread::sleep(Duration::from_millis(800));
        }
        Err(last)
    }
}

/// O endereço já existe no DNS público?
fn published(host: &str) -> Result<bool, String> {
    let q = format!("https://cloudflare-dns.com/dns-query?name={host}&type=A");
    // Só este tipo: com mais de um no cabeçalho, o serviço responde erro 400.
    get(&q, "application/dns-json", 5).map(|r| r.contains("\"Answer\""))
}
impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        unsafe {
            let _ = CloseHandle(self.job);
        }
    }
}

fn find_url(line: &str) -> Option<String> {
    let i = line.find("https://")?;
    let u: String = line[i..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || "-.:/".contains(*c))
        .collect();
    (u.ends_with(".trycloudflare.com") && !u.contains("//api.")).then_some(u)
}

/// Encurtador próprio (veja `servidor/`), por exemplo `blaylives.seunome.workers.dev`.
/// Vazio = mostra o endereço completo do túnel.
const SHORT_HOST: &str = include_str!("../servidor/endereco.txt");

/// Registra o código no encurtador próprio: `SHORT_HOST/29KG9F`.
pub fn shorten(url: &str, code: &str) -> Result<Option<String>, String> {
    let host = SHORT_HOST.trim();
    if host.is_empty() {
        return Ok(None);
    }
    let mut last = String::new();
    for _ in 0..2 {
        match agent(8).put(format!("https://{host}/{code}")).send(url) {
            Ok(_) => return Ok(Some(format!("https://{host}/{code}"))),
            Err(e) => last = e.to_string(),
        }
        std::thread::sleep(Duration::from_millis(600));
    }
    Err(last)
}
/// Código de 6 letras/números, sem os que se confundem (0/O, 1/I/L).
pub fn new_code() -> String {
    const CHARS: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
    let g = unsafe { windows::Win32::System::Com::CoCreateGuid() }.unwrap_or_default();
    let mut n = g.to_u128() ^ (g.to_u128() >> 64);
    (0..6)
        .map(|_| {
            let c = CHARS[(n % CHARS.len() as u128) as usize] as char;
            n /= CHARS.len() as u128;
            c
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Usa a internet: `.\build.ps1 test '--' --ignored link_abre`.
    #[test]
    #[ignore]
    fn link_abre_pela_internet() {
        let port = crate::server::port().unwrap();
        let t0 = Instant::now();
        let mut t = Tunnel::open(port).unwrap();
        println!("túnel aberto em {:.1?}", t0.elapsed());
        // A consulta precisa funcionar (e não só "dar erro e esperar").
        published("cloudflare.com").map(|ok| assert!(ok)).unwrap();
        t.verify(|| false).unwrap();
        println!("respondeu pela internet em {:.1?}", t0.elapsed());
        assert!(t0.elapsed() < Duration::from_secs(45));
        // De uma transmissão para a outra, é só conferir de novo.
        let again = Instant::now();
        t.verify(|| false).unwrap();
        println!("segunda conferência em {:.1?}", again.elapsed());
        assert!(again.elapsed() < Duration::from_secs(8));
    }
    #[test]
    fn acha_o_endereco_no_log() {
        let l = "2026 INF |  https://uma-duas-tres.trycloudflare.com   |";
        assert_eq!(find_url(l).unwrap(), "https://uma-duas-tres.trycloudflare.com");
        assert!(find_url("INF https://api.trycloudflare.com").is_none());
        assert!(find_url("https://developers.cloudflare.com/x").is_none());
    }

    #[test]
    fn codigo_muda_a_cada_transmissao() {
        let v: std::collections::HashSet<_> = (0..200).map(|_| new_code()).collect();
        assert_eq!(v.len(), 200);
        assert!(v.iter().all(|c| c.len() == 6));
    }
}
