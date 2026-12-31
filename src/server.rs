//! Servidor local: entrega o player e distribui o vídeo por WebSocket.
use crate::guard::{self, Hold};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tungstenite::protocol::Role;
use tungstenite::{Message, WebSocket};

/// Player com a marca embutida (nenhum arquivo separado).
static PLAYER: LazyLock<String> = LazyLock::new(|| {
    let svg = include_str!("../assets/marca.svg").replace('#', "%23").replace('<', "%3C").replace('>', "%3E");
    include_str!("../web/player.html").replace("{{MARCA}}", &format!("data:image/svg+xml,{svg}"))
});
const NOT_FOUND: &str = include_str!("../web/offline.html");
const MAX_CONNECTIONS: usize = 256;

/// Quanto vídeo pode estar a caminho (em 1/90000 s). Uma falha curta da internet cabe aqui e na
/// folga do player; passou disso, pula para o agora em vez de assistir cada vez mais atrasado.
const MAX_LAG: u64 = 90_000 * 4;
/// No MoQ, que quase não tem atraso, espera menos.
const MAX_LAG_MOQ: u64 = 90_000 * 5 / 2;
/// O mesmo limite, contado em mensagens ainda na fila deste PC: 60 quadros e 47 sons por segundo.
const MAX_QUEUE: usize = 480;
/// Atraso no envio a partir do qual o vídeo fica mais leve, antes de precisar pular qualquer coisa.
const HEAVY: u64 = 90_000 / 2;
const HEAVY_MOQ: u64 = 90_000 / 4;

/// O que o ajuste à internet lembra de um segundo para o outro.
struct Tuning {
    calm: u32,
    late: u32,
    acked: u64,
    at: Instant,
    /// Peso em que a internet deixou de acompanhar.
    top: f32,
    /// Maior peso que passou sem atrasar.
    good: f32,
}

/// O que a conexão conta de volta para quem envia.
pub struct Feedback {
    queued: AtomicUsize,
    /// Instante do último quadro que chegou ao espectador (`u64::MAX` = ainda não disse).
    acked: AtomicU64,
    gone: AtomicBool,
    /// O que está na fila ficou velho: quem envia joga fora.
    stale: AtomicBool,
}

impl Feedback {
    /// Um quadro ou som saiu da fila.
    pub fn left(&self) {
        self.queued.fetch_sub(1, Relaxed);
    }

    pub fn take_stale(&self) -> bool {
        self.stale.swap(false, Relaxed)
    }

    pub fn arrived(&self, time: u64) {
        self.acked.store(time.min(u64::MAX - 1), Relaxed);
    }
}

/// Quem recebe a fila.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Alguém neste aparelho.
    Person,
    /// O servidor do link (`relay.rs`).
    Link,
    /// O canal do MoQ (`moq.rs`).
    Moq,
}

struct Client {
    kind: Kind,
    tx: SyncSender<Message>,
    back: Arc<Feedback>,
    /// Já recebeu o primeiro quadro completo.
    started: bool,
    /// Só começa (ou volta) a receber vídeo a partir de um quadro completo.
    waiting: bool,
    /// Já pediu esse quadro completo.
    asked: bool,
    sent: u64,
    /// Primeiro quadro desde o último pulo.
    from: u64,
}

impl Client {
    fn queued(&self) -> usize {
        self.back.queued.load(Relaxed)
    }

    /// Vídeo enviado que ainda não chegou lá.
    fn lag(&self) -> u64 {
        match self.back.acked.load(Relaxed) {
            u64::MAX => 0,
            t => self.sent.saturating_sub(t.max(self.from)),
        }
    }
}

#[derive(Default)]
struct State {
    clients: Vec<Client>,
    config: Option<Message>,
    video: Option<Message>,
    audio: Option<Message>,
}

pub struct Hub {
    pub code: String,
    state: Mutex<State>,
    viewers: AtomicUsize,
    /// Quem assiste pelo link.
    remote: AtomicUsize,
    closed: AtomicBool,
    pub need_key: AtomicBool,
    /// Vezes que alguém não conseguiu acompanhar o vídeo (internet lenta).
    drops: AtomicU32,
    /// Quantos estão com a internet sofrendo.
    slow: AtomicUsize,
    /// Quanto do vídeo passa na internet do pior deles, em %.
    pace: AtomicU32,
    tuning: Mutex<Tuning>,
    pub bytes: AtomicUsize,
    /// Prévia (JPEG) para o perfil do Discord; vazia com a opção desligada.
    pub photo: Mutex<Option<Vec<u8>>>,
    pub photo_new: AtomicBool,
}

fn tagged(tag: u8, data: Vec<u8>) -> Message {
    let mut v = Vec::with_capacity(data.len() + 1);
    v.push(tag);
    v.extend(data);
    Message::binary(v)
}

impl Hub {
    pub fn new(code: String, audio_init: Vec<u8>) -> Self {
        Self {
            code,
            state: Mutex::new(State {
                audio: Some(tagged(2, audio_init)),
                ..Default::default()
            }),
            viewers: AtomicUsize::new(0),
            remote: AtomicUsize::new(0),
            closed: AtomicBool::new(false),
            need_key: AtomicBool::new(false),
            drops: AtomicU32::new(0),
            slow: AtomicUsize::new(0),
            pace: AtomicU32::new(100),
            tuning: Mutex::new(Tuning { calm: 0, late: 0, acked: u64::MAX, at: Instant::now(), top: f32::MAX, good: 0.0 }),
            bytes: AtomicUsize::new(0),
            photo: Mutex::new(None),
            photo_new: AtomicBool::new(false),
        }
    }

    pub fn viewers(&self) -> usize {
        self.viewers.load(Relaxed) + self.remote.load(Relaxed)
    }

    pub fn set_remote(&self, n: usize) {
        self.remote.store(n, Relaxed);
    }

    pub fn dropped(&self) {
        self.drops.fetch_add(1, Relaxed);
    }

    pub fn set_slow(&self, n: usize) {
        self.slow.store(n, Relaxed);
    }

    /// Alguém não acompanha pelo MoQ: `n` % do vídeo consegue chegar a ele.
    pub fn set_pace(&self, n: u32) {
        self.pace.fetch_min(n, Relaxed);
        self.slow.fetch_max(1, Relaxed);
    }

    /// Peso para começar: o que já se provou que passa, ou um pouco abaixo do escolhido, que sobe em segundos.
    pub fn begin(&self, target: u32) -> u32 {
        (target as f32 * 0.6).max(self.tuning.hold().good).min(target as f32) as u32
    }

    /// Chamado uma vez por segundo: o peso do vídeo (bits por segundo) que a internet aguenta agora.
    /// Baixa assim que o envio começa a atrasar, antes de travar, e volta quando tudo se acalma.
    pub fn tune(&self, now: u32, target: u32) -> u32 {
        // Entre o link e o MoQ, manda o que estiver pior.
        let (waiting, heavy, lag, acked) = {
            let st = self.state.hold();
            let away = st.clients.iter().filter(|c| c.kind != Kind::Person);
            away.map(|c| {
                let heavy = if c.kind == Kind::Moq { HEAVY_MOQ } else { HEAVY };
                (c.waiting && c.started, c.lag() > heavy, c.lag(), c.back.acked.load(Relaxed))
            })
            .max_by_key(|c| (c.0, c.1, c.2))
            .unwrap_or((false, false, 0, u64::MAX))
        };
        let mut t = self.tuning.hold();
        // Segundos de vídeo que chegaram por segundo: menos de 1, a internet não acompanha.
        let speed = if acked == u64::MAX || t.acked == u64::MAX {
            1.0
        } else {
            acked.saturating_sub(t.acked) as f32 / 90_000.0 / t.at.elapsed().as_secs_f32().max(0.1)
        };
        (t.acked, t.at) = (acked, Instant::now());
        let drops = self.drops.swap(0, Relaxed) as usize;
        let slow = self.slow.swap(0, Relaxed).max(drops);
        let pace = self.pace.swap(100, Relaxed) as f32 / 100.0;
        let (rate, full) = (now as f32, target as f32);
        let new = if waiting || heavy {
            (t.calm, t.late) = (0, t.late + 1);
            if speed > 1.1 && !waiting {
                rate // já está recuperando
            } else {
                t.good = 0.0;
                if t.late > 1 && speed > 0.1 {
                    t.top = rate * speed.min(1.0);
                } else if t.late == 1 {
                    t.top = t.top.min(rate);
                }
                let cut = if t.late == 1 { 0.8 } else { (speed * 0.75).clamp(0.5, 0.85) };
                rate.min((rate * cut).max(full * 0.15))
            }
        } else if slow > 0 {
            // Se é só de alguém, todos cedem um pouco, mas a imagem continua boa.
            let floor = if slow * 2 >= self.viewers().max(1) { 0.25 } else { 0.6 };
            if t.calm > 0 {
                t.top = rate * pace.max(0.3);
            }
            (t.calm, t.late) = (0, 0);
            let cut = if pace < 1.0 { (pace * 0.95).clamp(0.55, 0.85) } else { 0.8 };
            rate.min((rate * cut).max(full * floor))
        } else {
            (t.calm, t.late) = (t.calm + 1, 0);
            if t.calm > 3 && lag > 0 {
                t.good = t.good.max(rate);
            }
            // Volta depressa até perto de onde travou, e dali em diante tateando.
            if t.calm > 3 && rate * 1.1 < t.top * 0.95 {
                rate * 1.1
            } else if t.calm > 3 && t.calm % 6 == 0 {
                t.top = t.top.max(rate * 1.1);
                rate * 1.05
            } else {
                rate
            }
        };
        new.min(full) as u32
    }
    pub fn closed(&self) -> bool {
        self.closed.load(Relaxed)
    }

    /// Novo formato de vídeo (início ou mudança de qualidade).
    pub fn set_video(&self, config: String, init: Vec<u8>) {
        let mut st = self.state.hold();
        let (c, v) = (Message::text(config), tagged(1, init));
        for cl in &mut st.clients {
            let ok = cl.tx.try_send(c.clone()).is_ok() && cl.tx.try_send(v.clone()).is_ok();
            // Sem o novo cabeçalho o player não decodifica nada: melhor reconectar.
            if !ok {
                cl.tx = sync_channel(0).0;
            }
            cl.waiting = true;
            cl.asked = false;
            cl.sent = 0;
        }
        st.config = Some(c);
        st.video = Some(v);
        self.need_key.store(true, Relaxed);
    }

    /// `time` = instante do quadro, em 1/90000 s.
    pub fn send_video(&self, frag: Vec<u8>, key: bool, time: u64) {
        self.send(tagged(3, frag), Some((key, time)));
    }

    pub fn send_audio(&self, frag: Vec<u8>) {
        self.send(tagged(4, frag), None);
    }

    fn send(&self, msg: Message, video: Option<(bool, u64)>) {
        let mut st = self.state.hold();
        let before = st.clients.len();
        st.clients.retain_mut(|c| {
            if c.back.gone.load(Relaxed) {
                return false;
            }
            let full = c.queued() > MAX_QUEUE;
            match video {
                None if !c.started || full => return true,
                None => {}
                Some((key, time)) => {
                    if !c.waiting && (full || c.lag() > if c.kind == Kind::Moq { MAX_LAG_MOQ } else { MAX_LAG }) {
                        c.waiting = true;
                        c.asked = false;
                        c.back.stale.store(c.kind != Kind::Person, Relaxed);
                        self.drops.fetch_add(1, Relaxed);
                    }
                    if c.waiting {
                        // Espera o que estava a caminho chegar e recomeça de um quadro completo.
                        // No link, o que está velho nem sai deste aparelho: recomeça logo.
                        if c.queued() > 4 || c.kind == Kind::Person && c.lag() > 0 {
                            c.asked = false;
                            return true;
                        }
                        if !key {
                            if !c.asked {
                                c.asked = true;
                                self.need_key.store(true, Relaxed);
                            }
                            return true;
                        }
                        c.waiting = false;
                        c.started = true;
                        c.from = time;
                    }
                    c.sent = time;
                }
            }
            c.back.queued.fetch_add(1, Relaxed);
            match c.tx.try_send(msg.clone()) {
                Ok(()) => {
                    self.bytes.fetch_add(msg.len(), Relaxed);
                    true
                }
                Err(TrySendError::Full(_)) => {
                    c.back.queued.fetch_sub(1, Relaxed);
                    c.waiting = true;
                    c.asked = false;
                    true
                }
                Err(TrySendError::Disconnected(_)) => false,
            }
        });
        if st.clients.len() != before {
            self.recount(&st);
        }
    }

    fn recount(&self, st: &State) {
        let people = st.clients.iter().filter(|c| c.kind == Kind::Person).count();
        self.viewers.store(people, Relaxed);
        let m = Message::text(format!(r#"{{"t":"n","n":{people}}}"#));
        for c in st.clients.iter().filter(|c| c.kind == Kind::Person) {
            let _ = c.tx.try_send(m.clone());
        }
    }

    /// Avisa todo mundo que a transmissão acabou.
    pub fn close(&self) {
        self.closed.store(true, Relaxed);
        let mut st = self.state.hold();
        for c in &st.clients {
            let _ = c.tx.try_send(Message::text(r#"{"t":"end"}"#));
        }
        st.clients.clear();
        self.viewers.store(0, Relaxed);
        self.set_remote(0);
    }

    fn join(&self) -> Option<(std::sync::mpsc::Receiver<Message>, Arc<Feedback>)> {
        self.enter(Kind::Person)
    }

    /// A fila do servidor do link: substitui a anterior.
    pub fn relay(&self) -> Option<(std::sync::mpsc::Receiver<Message>, Arc<Feedback>)> {
        self.only(Kind::Link)
    }

    /// A fila do MoQ: substitui a anterior.
    pub fn moq(&self) -> Option<(std::sync::mpsc::Receiver<Message>, Arc<Feedback>)> {
        self.only(Kind::Moq)
    }

    fn only(&self, kind: Kind) -> Option<(std::sync::mpsc::Receiver<Message>, Arc<Feedback>)> {
        self.state.hold().clients.retain(|c| c.kind != kind);
        self.enter(kind)
    }

    fn enter(&self, kind: Kind) -> Option<(std::sync::mpsc::Receiver<Message>, Arc<Feedback>)> {
        if self.closed.load(Relaxed) {
            return None;
        }
        let (tx, rx) = sync_channel(700);
        let mut st = self.state.hold();
        for m in [&st.config, &st.video, &st.audio].into_iter().flatten() {
            let _ = tx.try_send(m.clone());
        }
        let back = Arc::new(Feedback {
            queued: AtomicUsize::new(0),
            acked: AtomicU64::new(u64::MAX),
            gone: AtomicBool::new(false),
            stale: AtomicBool::new(false),
        });
        st.clients.push(Client {
            kind,
            tx,
            back: back.clone(),
            started: false,
            waiting: true,
            asked: true,
            sent: 0,
            from: 0,
        });
        self.recount(&st);
        self.need_key.store(true, Relaxed);
        Some((rx, back))
    }
}

/// A transmissão no ar agora. A porta continua a mesma entre uma
/// transmissão e outra; o que muda é o código, e o código antigo deixa de funcionar.
static CURRENT: Mutex<Option<Arc<Hub>>> = Mutex::new(None);
static PORT: Mutex<Option<u16>> = Mutex::new(None);

/// Coloca a transmissão no ar em uma porta só deste PC (127.0.0.1); quem é de fora
/// entra pelo link (`relay.rs`).
pub fn start(hub: Arc<Hub>) -> std::io::Result<u16> {
    let p = port()?;
    *CURRENT.hold() = Some(hub);
    Ok(p)
}

/// Porta do servidor, aberta na primeira vez.
pub fn port() -> std::io::Result<u16> {
    let mut port = PORT.hold();
    if let Some(p) = *port {
        return Ok(p);
    }
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let p = listener.local_addr()?.port();
    *port = Some(p);
    guard::spawn("servidor", move || {
        static OPEN: AtomicUsize = AtomicUsize::new(0);
        for s in listener.incoming().flatten() {
            if OPEN.load(Relaxed) >= MAX_CONNECTIONS {
                continue;
            }
            OPEN.fetch_add(1, Relaxed);
            let opened = guard::spawn("espectador", move || {
                let hub = CURRENT.hold().clone();
                guard::catch(|| serve(hub.as_deref(), s));
                OPEN.fetch_sub(1, Relaxed);
            });
            if !opened {
                OPEN.fetch_sub(1, Relaxed);
            }
        }
    });
    Ok(p)
}
fn serve(hub: Option<&Hub>, mut s: TcpStream) -> std::io::Result<()> {
    s.set_nodelay(true)?;
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    s.set_write_timeout(Some(Duration::from_secs(15)))?;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 2048];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = s.read(&mut tmp)?;
        if n == 0 || buf.len() > 16_384 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let head = String::from_utf8_lossy(&buf);
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let (method, path) = (first.next().unwrap_or(""), first.next().unwrap_or("/"));
    let path = path.split('?').next().unwrap_or("/").trim_matches('/');
    // Resposta fixa, para conferir se o servidor já funciona.
    if path == "ping" {
        return reply(&mut s, method, "200 OK", "text/plain", "blaylive");
    }
    let Some(hub) = hub else {
        return reply(&mut s, method, "404 Not Found", "text/html", NOT_FOUND);
    };
    let mut parts = path.split('/');
    let code_ok = parts
        .next()
        .is_some_and(|c| c.eq_ignore_ascii_case(&hub.code));
    let code_ok = code_ok && !hub.closed.load(Relaxed);
    let action = parts.next().unwrap_or("");
    let ws_key = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("sec-websocket-key"))
        .map(|(_, v)| v.trim().to_string());

    match (method, code_ok, action, ws_key) {
        ("GET", true, "ws", Some(key)) => {
            let Some((rx, back)) = hub.join() else { return Ok(()) };
            let accept = tungstenite::handshake::derive_accept_key(key.as_bytes());
            write!(
                s,
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            )?;
            s.set_read_timeout(None)?;
            let reader = s.try_clone()?;
            std::thread::scope(|sc| {
                sc.spawn(|| listen(hub, &back, reader));
                let end = s.try_clone();
                let mut ws = WebSocket::from_raw_socket(s, Role::Server, None);
                let _ = deliver(&mut ws, &rx, &back);
                back.gone.store(true, Relaxed);
                // Também destrava quem está lendo.
                if let Ok(s) = end {
                    let _ = s.shutdown(std::net::Shutdown::Both);
                }
            });
            Ok(())
        }
        ("GET" | "HEAD", true, "", _) => reply(&mut s, method, "200 OK", "text/html", PLAYER.as_str()),
        ("GET" | "HEAD", true, "previa.jpg", _) if hub.photo.hold().is_some() => {
            let photo = hub.photo.hold().clone().unwrap_or_default();
            reply(&mut s, method, "200 OK", "image/jpeg", photo)
        }
        _ => reply(&mut s, method, "404 Not Found", "text/html", NOT_FOUND),
    }
}

/// Manda as mensagens da fila até a transmissão acabar ou a conexão cair.
fn deliver(ws: &mut WebSocket<TcpStream>, rx: &std::sync::mpsc::Receiver<Message>, back: &Feedback) -> tungstenite::Result<()> {
    let count = |m: &Message| {
        if m.is_binary() && matches!(m.clone().into_data().first(), Some(3 | 4)) {
            back.queued.fetch_sub(1, Relaxed);
        }
    };
    while let Ok(m) = rx.recv() {
        count(&m);
        ws.write(m)?;
        // Junta o que já está na fila antes de empurrar para a rede.
        while let Ok(m) = rx.try_recv() {
            count(&m);
            ws.write(m)?;
        }
        ws.flush()?;
    }
    ws.close(None)?;
    ws.flush()
}

/// Escuta o espectador: "a123" = o quadro do instante 123 chegou; "k" = precisa de um completo.
fn listen(hub: &Hub, back: &Feedback, s: TcpStream) {
    let cfg = tungstenite::protocol::WebSocketConfig::default().max_message_size(Some(256)).max_frame_size(Some(256));
    let mut ws = WebSocket::from_raw_socket(s, Role::Server, Some(cfg));
    let mut last_key = Instant::now();
    loop {
        match ws.read() {
            Ok(Message::Text(t)) => {
                if let Some(n) = t.strip_prefix('a').and_then(|n| n.parse::<u64>().ok()) {
                    back.arrived(n);
                } else if t.as_str() == "k" && last_key.elapsed() > Duration::from_secs(1) {
                    last_key = Instant::now();
                    hub.need_key.store(true, Relaxed);
                }
            }
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(_) => {}
        }
    }
    back.gone.store(true, Relaxed);
}

fn reply(s: &mut TcpStream, method: &str, status: &str, kind: &str, body: impl AsRef<[u8]>) -> std::io::Result<()> {
    let body = body.as_ref();
    let charset = if kind.starts_with("text/") { "; charset=utf-8" } else { "" };
    write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}{charset}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Robots-Tag: noindex\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    if method != "HEAD" {
        s.write_all(body)?;
    }
    s.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(port: u16, path: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut r = String::new();
        s.read_to_string(&mut r).unwrap();
        r
    }

    #[test]
    fn so_o_codigo_certo_abre() {
        let hub = Arc::new(Hub::new("29KG9F".into(), vec![0]));
        let port = start(hub.clone()).unwrap();
        assert!(get(port, "/29KG9F").starts_with("HTTP/1.1 200"));
        assert!(get(port, "/29kg9f/?a=1").starts_with("HTTP/1.1 200"));
        assert!(get(port, "/ping").ends_with("blaylive"));
        assert!(get(port, "/AAAAAA").starts_with("HTTP/1.1 404"));
        assert!(get(port, "/").starts_with("HTTP/1.1 404"));

        // A prévia do Discord só existe com a opção ligada, e só com o código certo.
        assert!(get(port, "/29KG9F/previa.jpg").starts_with("HTTP/1.1 404"));
        *hub.photo.hold() = Some(b"foto".to_vec());
        assert!(get(port, "/29KG9F/previa.jpg?n=2").ends_with("\r\n\r\nfoto"));
        assert!(get(port, "/AAAAAA/previa.jpg").starts_with("HTTP/1.1 404"));

        // Parou e começou outra: mesma porta, código novo, link antigo morto.
        hub.close();
        assert!(get(port, "/29KG9F").starts_with("HTTP/1.1 404"));
        let again = start(Arc::new(Hub::new("NOVO22".into(), vec![0]))).unwrap();
        assert_eq!(again, port);
        assert!(get(port, "/NOVO22").starts_with("HTTP/1.1 200"));
        assert!(get(port, "/29KG9F").starts_with("HTTP/1.1 404"));
    }

    #[test]
    fn espectador_comeca_no_quadro_chave_e_recebe_o_fim() {
        let hub = Hub::new("A".into(), vec![9]);
        hub.set_video("{}".into(), vec![8]);
        let (rx, _back) = hub.join().unwrap();
        assert_eq!(hub.viewers(), 1);
        hub.send_video(vec![1], false, 1);
        hub.send_audio(vec![2]);
        hub.send_video(vec![3], true, 2);
        hub.send_audio(vec![4]);
        hub.close();
        let got: Vec<_> = rx
            .iter()
            .map(|m| m.into_data().to_vec())
            .collect();
        assert_eq!(
            got,
            vec![
                b"{}".to_vec(),
                vec![1, 8],
                vec![2, 9],
                br#"{"t":"n","n":1}"#.to_vec(),
                vec![3, 3],
                vec![4, 4],
                br#"{"t":"end"}"#.to_vec(),
            ]
        );
    }

    #[test]
    fn internet_lenta_pula_para_o_agora() {
        let hub = Hub::new("A".into(), vec![9]);
        let (rx, back) = hub.join().unwrap();
        let videos = || rx.try_iter().filter(|m| m.clone().into_data().first() == Some(&3)).count();
        let frame = |i: u64, key: bool| {
            hub.send_video(vec![0], key, i * 1500); // 60 quadros por segundo
            back.queued.store(0, Relaxed);
        };
        frame(0, true);
        back.acked.store(0, Relaxed);
        // O espectador parou de confirmar: depois de 4 s nada mais é mandado para ele.
        (1..300).for_each(|i| frame(i, false));
        assert_eq!(videos(), 242);
        assert_eq!(hub.drops.load(Relaxed), 1);
        // Tudo chegou: pede um quadro completo, uma vez só, e recomeça por ele.
        back.acked.store(241 * 1500, Relaxed);
        hub.need_key.store(false, Relaxed);
        frame(300, false);
        assert!(hub.need_key.swap(false, Relaxed));
        frame(301, false);
        assert!(!hub.need_key.load(Relaxed));
        assert_eq!(videos(), 0);
        frame(302, true);
        assert_eq!(videos(), 1);
        back.gone.store(true, Relaxed);
        frame(303, false);
        assert_eq!(hub.viewers(), 0);
    }

    #[test]
    fn video_fica_leve_antes_de_travar_e_volta() {
        let hub = Hub::new("A".into(), vec![9]);
        let (_rx, back) = hub.relay().unwrap();
        hub.set_remote(3);
        hub.send_video(vec![0], true, 0);
        back.arrived(0);
        assert_eq!(hub.tune(1000, 1000), 1000);
        // O envio atrasou 1 s: baixa sem ter pulado nada.
        hub.send_video(vec![0], false, 90_000);
        assert_eq!(hub.tune(1000, 1000), 800);
        assert_eq!((0..20).fold(800, |b, _| hub.tune(b, 1000)), 150);
        back.arrived(90_000);
        assert_eq!((0..40).fold(150, |b, _| hub.tune(b, 1000)), 1000);
        // Um de três com a internet ruim: ninguém desce abaixo de 60%, e quem já está abaixo fica.
        let one = |b| {
            hub.set_slow(1);
            hub.tune(b, 1000)
        };
        assert_eq!((0..20).fold(1000, |b, _| one(b)), 600);
        assert_eq!(one(250), 250);
        // Acalmou: espera um pouco e volta inteiro.
        assert_eq!((0..3).fold(250, |b, _| hub.tune(b, 1000)), 250);
        assert_eq!((0..200).fold(250, |b, _| hub.tune(b, 1000)), 1000);
        // Pelo MoQ, quem assiste diz quanto passa: baixa de uma vez só.
        hub.set_remote(1);
        hub.set_pace(60);
        assert_eq!(hub.tune(1000, 1000), 570);
    }
}