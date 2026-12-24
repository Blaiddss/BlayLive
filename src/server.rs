//! Servidor local: entrega o player e distribui o vídeo por WebSocket.
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tungstenite::protocol::Role;
use tungstenite::{Message, WebSocket};

/// Player com a marca embutida (nenhum arquivo separado).
static PLAYER: LazyLock<String> = LazyLock::new(|| {
    let svg = include_str!("../assets/marca.svg").replace('#', "%23").replace('<', "%3C").replace('>', "%3E");
    include_str!("../web/player.html").replace("{{MARCA}}", &format!("data:image/svg+xml,{svg}"))
});
const NOT_FOUND: &str = include_str!("../web/offline.html");
const MAX_CONNECTIONS: usize = 256;

struct Client {
    tx: SyncSender<Message>,
    /// Só começa (ou volta) a receber a partir de um quadro completo.
    waiting: bool,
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
    closed: AtomicBool,
    pub need_key: AtomicBool,
    /// Vezes que alguém não conseguiu acompanhar o vídeo (internet lenta).
    pub drops: AtomicU32,
    pub bytes: AtomicUsize,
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
            closed: AtomicBool::new(false),
            need_key: AtomicBool::new(false),
            drops: AtomicU32::new(0),
            bytes: AtomicUsize::new(0),
        }
    }

    pub fn viewers(&self) -> usize {
        self.viewers.load(Relaxed)
    }

    /// Novo formato de vídeo (início ou mudança de qualidade).
    pub fn set_video(&self, config: String, init: Vec<u8>) {
        let mut st = self.state.lock().unwrap();
        let (c, v) = (Message::text(config), tagged(1, init));
        for cl in &mut st.clients {
            let ok = cl.tx.try_send(c.clone()).is_ok() && cl.tx.try_send(v.clone()).is_ok();
            // Sem o novo cabeçalho o player não decodifica nada: melhor reconectar.
            if !ok {
                cl.tx = sync_channel(0).0;
            }
            cl.waiting = true;
        }
        st.config = Some(c);
        st.video = Some(v);
        self.need_key.store(true, Relaxed);
    }

    pub fn send_video(&self, frag: Vec<u8>, key: bool) {
        self.send(tagged(3, frag), Some(key));
    }

    pub fn send_audio(&self, frag: Vec<u8>) {
        self.send(tagged(4, frag), None);
    }

    fn send(&self, msg: Message, key: Option<bool>) {
        let mut st = self.state.lock().unwrap();
        let before = st.clients.len();
        st.clients.retain_mut(|c| {
            if c.waiting {
                if key != Some(true) {
                    return true;
                }
                c.waiting = false;
            }
            match c.tx.try_send(msg.clone()) {
                Ok(()) => {
                    self.bytes.fetch_add(msg.len(), Relaxed);
                    true
                }
                Err(TrySendError::Full(_)) => {
                    c.waiting = true;
                    self.drops.fetch_add(1, Relaxed);
                    self.need_key.store(true, Relaxed);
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
        self.viewers.store(st.clients.len(), Relaxed);
        let m = Message::text(format!(r#"{{"t":"n","n":{}}}"#, st.clients.len()));
        for c in &st.clients {
            let _ = c.tx.try_send(m.clone());
        }
    }

    /// Avisa todo mundo que a transmissão acabou.
    pub fn close(&self) {
        self.closed.store(true, Relaxed);
        let mut st = self.state.lock().unwrap();
        for c in &st.clients {
            let _ = c.tx.try_send(Message::text(r#"{"t":"end"}"#));
        }
        st.clients.clear();
        self.viewers.store(0, Relaxed);
    }

    fn join(&self) -> Option<std::sync::mpsc::Receiver<Message>> {
        if self.closed.load(Relaxed) {
            return None;
        }
        let (tx, rx) = sync_channel(400);
        let mut st = self.state.lock().unwrap();
        for m in [&st.config, &st.video, &st.audio].into_iter().flatten() {
            let _ = tx.try_send(m.clone());
        }
        st.clients.push(Client { tx, waiting: true });
        self.recount(&st);
        self.need_key.store(true, Relaxed);
        Some(rx)
    }
}

/// A transmissão no ar agora. A porta (e o túnel) continuam os mesmos entre uma
/// transmissão e outra; o que muda é o código, e o código antigo deixa de funcionar.
static CURRENT: Mutex<Option<Arc<Hub>>> = Mutex::new(None);
static PORT: Mutex<Option<u16>> = Mutex::new(None);

/// Coloca a transmissão no ar em uma porta só deste PC (127.0.0.1); quem é de fora
/// entra pelo túnel.
pub fn start(hub: Arc<Hub>) -> std::io::Result<u16> {
    let p = port()?;
    *CURRENT.lock().unwrap() = Some(hub);
    Ok(p)
}

/// Porta do servidor, aberta na primeira vez.
pub fn port() -> std::io::Result<u16> {
    let mut port = PORT.lock().unwrap();
    if let Some(p) = *port {
        return Ok(p);
    }
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let p = listener.local_addr()?.port();
    *port = Some(p);
    std::thread::spawn(move || {
        static OPEN: AtomicUsize = AtomicUsize::new(0);
        for s in listener.incoming().flatten() {
            if OPEN.load(Relaxed) >= MAX_CONNECTIONS {
                continue;
            }
            OPEN.fetch_add(1, Relaxed);
            std::thread::spawn(move || {
                let hub = CURRENT.lock().unwrap().clone();
                let _ = serve(hub.as_deref(), s);
                OPEN.fetch_sub(1, Relaxed);
            });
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
    // Resposta fixa, para conferir se o túnel já funciona pela internet.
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
            let Some(rx) = hub.join() else { return Ok(()) };
            let accept = tungstenite::handshake::derive_accept_key(key.as_bytes());
            write!(
                s,
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            )?;
            let mut ws = WebSocket::from_raw_socket(s, Role::Server, None);
            while let Ok(m) = rx.recv() {
                if ws.write(m).is_err() {
                    return Ok(());
                }
                // Junta o que já está na fila antes de empurrar para a rede.
                while let Ok(m) = rx.try_recv() {
                    if ws.write(m).is_err() {
                        return Ok(());
                    }
                }
                if ws.flush().is_err() {
                    return Ok(());
                }
            }
            let _ = ws.close(None);
            let _ = ws.flush();
            Ok(())
        }
        ("GET" | "HEAD", true, "", _) => reply(&mut s, method, "200 OK", "text/html", &PLAYER),
        _ => reply(&mut s, method, "404 Not Found", "text/html", NOT_FOUND),
    }
}

fn reply(s: &mut TcpStream, method: &str, status: &str, kind: &str, body: &str) -> std::io::Result<()> {
    write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Robots-Tag: noindex\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    if method != "HEAD" {
        s.write_all(body.as_bytes())?;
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
        let rx = hub.join().unwrap();
        assert_eq!(hub.viewers(), 1);
        hub.send_video(vec![1], false);
        hub.send_audio(vec![2]);
        hub.send_video(vec![3], true);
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
}
