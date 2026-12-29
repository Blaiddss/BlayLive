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
    born: Instant,
    saved: Option<Saved>,
}

fn busy() -> Msg {
    msg!(
        "o serviço de link está com limite de uso agora; tente de novo em alguns minutos",
        "the link service is over its usage limit right now; try again in a few minutes"
    )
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

/// O endereço deste PC. A Cloudflare pode levar minutos para publicar um novo (dezembro de 2026),
/// então ele fica guardado e volta na próxima vez que o programa abrir, já pronto. O que muda a
/// cada transmissão é o código, conferido em `server.rs`.
struct Saved {
    file: PathBuf,
    host: String,
    id: String,
    /// Segundos desde 1970 em que foi criado.
    born: u64,
    /// Enquanto está aberto, outro BlayLive não usa o mesmo endereço.
    _lock: std::fs::File,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Valor de texto em um JSON simples, sem aspas dentro.
fn field(json: &str, key: &str) -> Option<String> {
    let v = json.split_once(&format!("\"{key}\":\""))?.1.split_once('"')?.0;
    (!v.is_empty()).then(|| v.replace("\\/", "/"))
}

impl Saved {
    /// O guardado ou, se não houver, um novo. `None` = outro BlayLive está usando.
    fn load() -> Result<Option<Self>, String> {
        use std::io::{Read, Seek, Write};
        use std::os::windows::fs::OpenOptionsExt;
        let file = PathBuf::from(std::env::var("LOCALAPPDATA").map_err(|e| e.to_string())?).join("BlayLive").join("tunel.json");
        const SHARE_READ: u32 = 1;
        let Ok(mut f) = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).share_mode(SHARE_READ).open(&file) else {
            return Ok(None);
        };
        let mut text = String::new();
        let _ = f.read_to_string(&mut text);
        if field(&text, "Host").is_none() {
            text = Self::create()?;
            f.set_len(0).and_then(|_| f.rewind()).and_then(|_| f.write_all(text.as_bytes())).map_err(|e| e.to_string())?;
        }
        let get = |k| field(&text, k).ok_or_else(|| "resposta inesperada".to_string());
        let (host, id) = (get("Host")?, get("TunnelID")?);
        Ok(Some(Self { file, host, id, born: get("Born")?.parse().unwrap_or(0), _lock: f }))
    }

    /// Pede um endereço à Cloudflare, no formato que o cloudflared lê.
    fn create() -> Result<String, String> {
        let r = agent(35)
            .post("https://api.trycloudflare.com/tunnel")
            .send_empty()
            .and_then(|mut r| r.body_mut().read_to_string())
            .map_err(|e| e.to_string())?;
        let get = |k| field(&r, k).ok_or_else(|| "resposta inesperada".to_string());
        let host = get("hostname")?;
        if !host.ends_with(".trycloudflare.com") {
            return Err("resposta inesperada".into());
        }
        Ok(format!(
            r#"{{"AccountTag":"{}","TunnelSecret":"{}","TunnelID":"{}","Host":"{host}","Born":"{}"}}"#,
            get("account_tag")?,
            get("secret")?,
            get("id")?,
            now()
        ))
    }

    /// Não serve mais: da próxima vez, pede outro.
    fn forget(&self) {
        let _ = self._lock.set_len(0);
    }
}

impl Tunnel {
    pub fn open(port: u16) -> Result<Self, Msg> {
        let exe = unpack()?;
        for _ in 0..2 {
            match Saved::load() {
                Ok(Some(s)) => {
                    // Um endereço que já existiu responde em segundos; se sumiu, troca por outro.
                    let fresh = now().saturating_sub(s.born) < 3600;
                    let file = s.file.clone();
                    let mut t = match Self::launch(&exe, port, Some(s)) {
                        Ok(t) => t,
                        // Endereço esquecido: pede outro. Qualquer outra falha é da internet.
                        Err(_) if std::fs::metadata(&file).is_ok_and(|m| m.len() == 0) => continue,
                        Err(e) => return Err(e),
                    };
                    let since = Instant::now();
                    while !fresh && !t.ready && t.alive() && since.elapsed() < Duration::from_secs(12) {
                        if t.check().is_err() {
                            std::thread::sleep(Duration::from_millis(600));
                        }
                    }
                    if fresh || t.ready {
                        return Ok(t);
                    }
                    t.forget();
                }
                Err(e) if e.contains("429") => return Err(busy()),
                _ => break,
            }
        }
        // Do jeito de sempre: o próprio cloudflared pede um endereço, que vale só desta vez.
        Self::launch(&exe, port, None)
    }

    /// Esquece o endereço guardado, porque ele parou de funcionar.
    pub fn forget(&self) {
        if let Some(s) = &self.saved {
            s.forget();
        }
    }

    fn launch(exe: &std::path::Path, port: u16, saved: Option<Saved>) -> Result<Self, Msg> {
        let mut cmd = Command::new(exe);
        cmd.args(["tunnel", "--no-autoupdate", "--config"]).arg(exe.with_file_name("tunnel.yml"));
        if let Some(s) = &saved {
            cmd.args(["--ha-connections", "1", "--credentials-file"]).arg(&s.file);
        }
        cmd.args(["--url", &format!("http://127.0.0.1:{port}")]);
        if let Some(s) = &saved {
            cmd.args(["run", &s.id]);
        }
        let mut child = cmd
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
            url: saved.as_ref().map_or(String::new(), |s| format!("https://{}", s.host)),
            ready: false,
            born: Instant::now(),
            saved,
        };
        let start = Instant::now();
        let mut last = String::new();
        let mut connected = false;
        while start.elapsed() < Duration::from_secs(40) {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(line) => {
                    if let Some(u) = find_url(&line).filter(|_| t.saved.is_none()) {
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
                    // A Cloudflare não conhece mais o endereço guardado.
                    if t.saved.is_some() && (last.contains("Unauthorized") || last.contains("not found")) {
                        t.forget();
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        Err(if last.contains("429") || last.contains("1015") {
            busy()
        } else if last.is_empty() {
            msg!("sem resposta da internet; confira sua conexão", "no answer from the internet; check your connection")
        } else {
            last.into()
        })
    }
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// O endereço já responde de verdade pela internet? Uma tentativa só: um endereço novo costuma
    /// levar segundos para existir no DNS, mas em dias ruins da Cloudflare leva vários minutos.
    pub fn check(&mut self) -> Result<(), Msg> {
        let missing = || msg!("o endereço ainda não apareceu na internet", "the address is not on the internet yet");
        if !self.ready {
            // Pergunta primeiro via HTTPS: consultar cedo demais no DNS do PC faria o Windows
            // guardar a resposta "não existe". Se esse serviço estiver bloqueado na rede do
            // usuário, segue sem ele depois de um tempo.
            match published(self.url.trim_start_matches("https://")) {
                Ok(true) => {}
                Err(_) if self.born.elapsed() > Duration::from_secs(30) => {}
                _ => return Err(missing()),
            }
        }
        match get(&format!("{}/ping", self.url), "text/plain", 8) {
            Ok(b) if b == "blaylive" => {
                self.ready = true;
                Ok(())
            }
            Ok(_) => Err(msg!("resposta inesperada do link", "unexpected answer from the link")),
            Err(e) => Err(e.into()),
        }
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
        while let Err(e) = t.check() {
            assert!(t0.elapsed() < Duration::from_secs(1800), "{e}");
            std::thread::sleep(Duration::from_secs(2));
        }
        println!("respondeu pela internet em {:.1?}", t0.elapsed());
        // De uma transmissão para a outra, é só conferir de novo.
        let again = Instant::now();
        t.check().unwrap();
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
    fn le_a_resposta_do_servico() {
        let r = r#"{"success":true,"result":{"id":"ab-1","hostname":"a-b.trycloudflare.com","secret":"x\/y+z="},"errors":[]}"#;
        assert_eq!(field(r, "hostname").unwrap(), "a-b.trycloudflare.com");
        assert_eq!(field(r, "secret").unwrap(), "x/y+z=");
        assert!(field(r, "account_tag").is_none());
        assert!(field("", "Host").is_none());
    }

    #[test]
    fn codigo_muda_a_cada_transmissao() {
        let v: std::collections::HashSet<_> = (0..200).map(|_| new_code()).collect();
        assert_eq!(v.len(), 200);
        assert!(v.iter().all(|c| c.len() == 6));
    }
}
