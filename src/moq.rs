//! Envio pelo MoQ (Media over QUIC, rascunho 18): quase sem atraso, porque um pedaço que se perde no
//! caminho não segura os outros. Só o necessário para mandar uma transmissão; quem recebe é o
//! `web/player.html`. Quando não dá para usar, o vídeo segue pelo caminho comum (`relay.rs`).
use crate::guard::Hold;
use crate::server::{Feedback, Hub};
use quinn_proto::{ClientConfig, Connection, ConnectionHandle, DatagramEvent, Dir, Endpoint, EndpointConfig, Event, ReadError, StreamEvent, StreamId, TransportConfig, VarInt, WriteError};
use std::collections::{HashMap, VecDeque};
use std::io::{Error, ErrorKind, Result};
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::Message;

const HOST: &str = "draft-18.cloudflare.mediaoverquic.com";
/// O nome da faixa dentro do canal, que já é só desta transmissão.
const SPACE: [&str; 2] = ["blay", "live"];
/// Som sem imagem nova espera no máximo isto para sair.
const SLICE: Duration = Duration::from_millis(20);
/// Com isto ainda por entrar na conexão, a fila espera no `Hub`, que sabe pular.
const FULL: usize = 256 * 1024;

/// O que os dois caminhos contam um para o outro.
#[derive(Default)]
pub struct Side {
    /// A entrada do canal desta transmissão, dada pelo servidor do link.
    pub token: Mutex<Option<String>>,
    /// O canal está pronto para quem assiste.
    pub up: AtomicBool,
    pub quit: AtomicBool,
}

/// Vários quadros e sons em uma mensagem. Formato lido por `servidor/worker.js` e `web/player.html`:
/// 5, sinais (1 = começa em um quadro completo, 2 = tem vídeo), instante do último quadro (8 bytes)
/// e, para cada parte, o tamanho (4 bytes) e o conteúdo.
#[derive(Default)]
pub struct Pack {
    pub data: Vec<u8>,
    pub since: Option<Instant>,
}

impl Pack {
    pub fn add(&mut self, part: &[u8], video: Option<(bool, u64)>) {
        if self.data.is_empty() {
            self.data.extend([5, 0]);
            self.data.extend([0; 8]);
            self.since = Some(Instant::now());
        }
        if let Some((key, time)) = video {
            self.data[1] |= 2 | key as u8;
            self.data[2..10].copy_from_slice(&time.to_be_bytes());
        }
        self.data.extend((part.len() as u32).to_be_bytes());
        self.data.extend(part);
    }

    pub fn due(&self, slice: Duration) -> bool {
        self.since.is_some_and(|t| t.elapsed() >= slice)
    }

    pub fn take(&mut self) -> Vec<u8> {
        self.since = None;
        std::mem::take(&mut self.data)
    }
}

/// Instante e tipo do quadro, lidos do próprio pedaço de MP4 (`mp4::fragment`, sempre igual).
pub fn frame(part: &[u8]) -> Option<(bool, u64)> {
    if part.first() != Some(&3) || part.len() < 101 {
        return None;
    }
    let time = u64::from_be_bytes(part[61..69].try_into().ok()?);
    Some((part[97..101] == [2, 0, 0, 0], time))
}

/// Um pedaço pronto: o objeto `object` do grupo `group`. Cada quadro completo começa um grupo.
struct Piece {
    group: u64,
    object: u64,
    time: Option<u64>,
    body: Vec<u8>,
}

/// Mantém a transmissão no canal até ela acabar, tentando de novo quando cai.
pub fn run(hub: &Hub, side: &Side) {
    let over = || hub.closed() || side.quit.load(Relaxed);
    let (mut group, mut wait) = (0, 500);
    while !over() {
        let Some(token) = side.token.hold().clone() else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        let began = Instant::now();
        if let Ok(mut m) = Moq::open(&token, &over) {
            side.up.store(true, Relaxed);
            let _ = pump(hub, &mut m, &mut group, &|| over() || side.token.hold().as_ref() != Some(&token));
            side.up.store(false, Relaxed);
            m.close();
        }
        // Rede que não deixa passar (algumas de empresa): tenta cada vez menos.
        wait = if began.elapsed() > Duration::from_secs(20) { 500 } else { (wait * 2).min(60_000) };
        let until = Instant::now() + Duration::from_millis(wait);
        while Instant::now() < until && !over() {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn pump(hub: &Hub, m: &mut Moq, group: &mut u64, over: &dyn Fn() -> bool) -> Result<()> {
    let mut feed: Option<(Receiver<Message>, Arc<Feedback>)> = None;
    let mut head = [vec![], vec![], vec![]]; // formato, vídeo e som: vão no começo de cada grupo
    let mut pack = Pack::default();
    let mut ready: VecDeque<Piece> = VecDeque::new();
    let mut object = 0;
    let mut newest = 0;
    while !over() {
        m.step()?;
        if !m.watching {
            if feed.take().is_some() {
                pack = Pack::default();
                ready.clear();
            }
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        if feed.is_none() {
            feed = hub.moq();
            (object, newest) = (0, 0);
        }
        let Some((rx, back)) = &feed else { return Ok(()) };
        for t in m.arrived.drain(..) {
            newest = newest.max(t);
            back.arrived(newest);
        }
        // A internet ficou para trás: desiste do que é velho e segue do próximo quadro completo.
        if back.take_stale() {
            m.forget();
            ready.clear();
            pack = Pack::default();
            for m in rx.try_iter() {
                if !keep(&mut head, &m) {
                    back.left();
                }
            }
        }
        while let Some(p) = ready.front() {
            if m.waiting() > FULL || !m.send(p) {
                break;
            }
            ready.pop_front();
        }
        if !ready.is_empty() {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        let mut close = |pack: &mut Pack, time| {
            if !pack.data.is_empty() {
                ready.push_back(Piece { group: *group, object, time, body: pack.take() });
                object += 1;
            }
        };
        match rx.recv_timeout(Duration::from_millis(2)) {
            Ok(msg) if keep(&mut head, &msg) => {}
            Ok(msg) => {
                back.left();
                let part = msg.into_data();
                let video = frame(&part);
                if let Some((true, _)) = video {
                    close(&mut pack, None);
                    // Quantos pedaços teve o grupo que acabou: o player sabe se falta algum.
                    let mut end = vec![7];
                    end.extend((object as u32).to_be_bytes());
                    *group += 1;
                    object = 0;
                    pack.add(&end, None);
                    head.iter().filter(|h| !h.is_empty()).for_each(|h| pack.add(h, None));
                    pack.add(&part, video);
                    ready.push_back(Piece { group: *group, object, time: video.map(|v| v.1), body: pack.take() });
                    object += 1;
                    continue;
                }
                pack.add(&part, video);
                if let Some((_, time)) = video {
                    close(&mut pack, Some(time));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            // O `Hub` desistiu desta fila (o formato mudou com ela cheia): pega outra.
            Err(RecvTimeoutError::Disconnected) => {
                feed = None;
                continue;
            }
        }
        if pack.due(SLICE) {
            close(&mut pack, None);
        }
    }
    Ok(())
}

/// Guarda o formato do vídeo e do som. `false` = é um quadro ou um som.
fn keep(head: &mut [Vec<u8>; 3], m: &Message) -> bool {
    let d = m.clone().into_data();
    if m.is_text() {
        head[0] = [&[6], &d[..]].concat();
    } else if let Some(k @ (1 | 2)) = d.first() {
        head[*k as usize] = d.to_vec();
    } else {
        return false;
    }
    true
}

// ---------- o protocolo

/// Número do MoQ: os primeiros bits dizem quantos bytes vêm.
fn num(v: &mut Vec<u8>, n: u64) {
    let Some(len) = (1..9).find(|l| n < 1 << (7 * l)) else {
        v.push(0xff);
        return v.extend(n.to_be_bytes());
    };
    let at = v.len();
    v.extend(&n.to_be_bytes()[8 - len..]);
    v[at] |= !(0xff_u16 >> (len - 1)) as u8;
}

fn text(v: &mut Vec<u8>, s: &str) {
    num(v, s.len() as u64);
    v.extend(s.as_bytes());
}

fn message(kind: u64, body: &[u8]) -> Vec<u8> {
    let mut v = vec![];
    num(&mut v, kind);
    v.extend((body.len() as u16).to_be_bytes());
    v.extend(body);
    v
}

/// `None` = o número ainda não chegou inteiro.
fn read(d: &mut &[u8]) -> Option<u64> {
    let len = d.first()?.leading_ones() as usize + 1;
    // Nove bytes: o primeiro só diz o tamanho.
    let (n, rest) = (d.get(1..len)?, d.get(len..)?);
    let first = if len < 8 { (d[0] & (0x7f >> (len - 1))) as u64 } else { 0 };
    let n = n.iter().fold(first, |n, b| n << 8 | *b as u64);
    *d = rest;
    Some(n)
}

struct Out {
    data: Vec<u8>,
    at: usize,
    /// É um pedaço da transmissão (e o instante dele), e não um aviso.
    piece: Option<Option<u64>>,
}

struct Moq {
    sock: UdpSocket,
    ep: Endpoint,
    ch: ConnectionHandle,
    conn: Connection,
    to: SocketAddr,
    /// O que ainda não coube na conexão, na ordem.
    out: VecDeque<(StreamId, Out)>,
    /// Pedaços a caminho.
    flying: HashMap<StreamId, Option<u64>>,
    asks: HashMap<StreamId, Vec<u8>>,
    request: Option<StreamId>,
    ready: bool,
    /// Alguém pediu a transmissão: o pedido, e o apelido que ela ganhou nele.
    watching: bool,
    watcher: Option<StreamId>,
    alias: u64,
    /// Instantes dos quadros que já chegaram ao servidor.
    arrived: Vec<u64>,
}

fn bad(e: impl ToString) -> Error {
    Error::other(e.to_string())
}

impl Moq {
    fn open(token: &str, over: &dyn Fn() -> bool) -> Result<Moq> {
        #[allow(unused_mut)]
        let mut all: Vec<_> = (HOST, 443).to_socket_addrs()?.collect();
        // Só no programa de testes: passa por uma internet ruim de mentira.
        #[cfg(debug_assertions)]
        if let Ok(a) = std::env::var("BLAY_PONTE_MOQ") {
            all = a.to_socket_addrs()?.collect();
        }
        // IPv4 primeiro: por IPv6, algumas conexões morrem sozinhas.
        all.sort_by_key(|a| a.is_ipv6());
        let to = *all.first().ok_or(ErrorKind::NotFound)?;
        let sock = UdpSocket::bind(if to.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" })?;
        sock.connect(to)?;
        sock.set_nonblocking(true)?;

        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        #[allow(deprecated)] // sem a proteção contra computadores quânticos, que dobraria a entrada
        let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(bad)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        tls.alpn_protocols = vec![b"moqt-18".to_vec()];
        let mut config = ClientConfig::new(Arc::new(quinn_proto::crypto::rustls::QuicClientConfig::try_from(tls).map_err(bad)?));
        let mut t = TransportConfig::default();
        t.keep_alive_interval(Some(Duration::from_secs(2)));
        t.max_idle_timeout(Some(VarInt::from_u32(6000).into()));
        t.initial_rtt(Duration::from_millis(60));
        t.enable_segmentation_offload(false);
        t.send_fairness(false); // o mais antigo primeiro
        // Mede quanto passa na internet em vez de frear a cada pacote perdido, comum em wi-fi.
        t.congestion_controller_factory(Arc::new(quinn_proto::congestion::BbrConfig::default()));
        config.transport_config(Arc::new(t));
        let mut ep = Endpoint::new(Arc::new(EndpointConfig::default()), None, true, None);
        let (ch, conn) = ep.connect(Instant::now(), config, to, HOST).map_err(bad)?;
        let mut m = Moq {
            sock,
            ep,
            ch,
            conn,
            to,
            out: VecDeque::new(),
            flying: HashMap::new(),
            asks: HashMap::new(),
            request: None,
            ready: false,
            watching: false,
            watcher: None,
            alias: 6,
            arrived: vec![],
        };
        let since = Instant::now();
        while !m.ready {
            m.step()?;
            if m.request.is_none() && !m.conn.is_handshaking() {
                m.hello(token)?;
            }
            if over() || since.elapsed() > Duration::from_secs(5) {
                return Err(ErrorKind::TimedOut.into());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(m)
    }

    /// Entra no canal (SETUP, com o caminho e o endereço) e diz o que vai transmitir (PUBLISH_NAMESPACE).
    fn hello(&mut self, token: &str) -> Result<()> {
        let mut setup = vec![];
        num(&mut setup, 1);
        text(&mut setup, &format!("/{token}"));
        num(&mut setup, 4);
        text(&mut setup, HOST);
        let id = self.conn.streams().open(Dir::Uni).ok_or(ErrorKind::ConnectionRefused)?;
        self.put(id, message(0x2F00, &setup), None);

        let mut name = vec![];
        num(&mut name, 0);
        num(&mut name, SPACE.len() as u64);
        SPACE.iter().for_each(|s| text(&mut name, s));
        num(&mut name, 0);
        let id = self.conn.streams().open(Dir::Bi).ok_or(ErrorKind::ConnectionRefused)?;
        self.request = Some(id);
        self.put(id, message(6, &name), None);
        Ok(())
    }

    fn put(&mut self, id: StreamId, data: Vec<u8>, piece: Option<Option<u64>>) {
        self.out.push_back((id, Out { data, at: 0, piece }));
        self.push();
    }

    fn push(&mut self) {
        while let Some((id, o)) = self.out.front_mut() {
            let mut s = self.conn.send_stream(*id);
            match s.write(&o.data[o.at..]) {
                Ok(n) => {
                    o.at += n;
                    if o.at < o.data.len() {
                        continue;
                    }
                    if let Some(time) = o.piece {
                        let _ = s.finish();
                        self.flying.insert(*id, time);
                    }
                }
                Err(WriteError::Blocked) => return,
                Err(_) => {}
            }
            self.out.pop_front();
        }
    }

    /// Manda um pedaço, no fluxo dele. `false` = o servidor pediu para esperar.
    fn send(&mut self, p: &Piece) -> bool {
        let Some(id) = self.conn.streams().open(Dir::Uni) else { return false };
        // Os pedidos e avisos passam na frente.
        let _ = self.conn.send_stream(id).set_priority(-1);
        let mut v = Vec::with_capacity(p.body.len() + 32);
        for n in [0x54, self.alias, p.group, p.object] {
            num(&mut v, n);
        }
        v.push(if p.object == 0 { 64 } else { 128 });
        num(&mut v, p.object);
        num(&mut v, p.body.len() as u64);
        v.extend(&p.body);
        self.put(id, v, Some(p.time));
        true
    }

    /// Desiste dos pedaços que ainda não chegaram.
    fn forget(&mut self) {
        let mut old: Vec<_> = self.flying.drain().map(|(id, _)| id).collect();
        old.extend(self.out.iter().filter(|(_, o)| o.piece.is_some()).map(|(id, _)| *id));
        self.out.retain(|(_, o)| o.piece.is_none());
        for id in old {
            let _ = self.conn.send_stream(id).reset(VarInt::from_u32(0));
        }
    }

    /// Bytes que ainda nem entraram na conexão.
    fn waiting(&self) -> usize {
        self.out.iter().map(|(_, o)| o.data.len() - o.at).sum()
    }

    fn close(&mut self) {
        self.conn.close(Instant::now(), VarInt::from_u32(0), Default::default());
        let _ = self.flush(Instant::now());
    }

    fn flush(&mut self, now: Instant) -> Result<()> {
        let mut buf = vec![];
        while let Some(t) = self.conn.poll_transmit(now, 1, &mut buf) {
            match self.sock.send(&buf[..t.size]) {
                // O que não coube na placa de rede conta como perdido, e vai de novo.
                Err(e) if !passing(&e) => return Err(e),
                _ => buf.clear(),
            }
        }
        Ok(())
    }

    /// Faz a conexão andar: chamar a cada poucos milissegundos.
    fn step(&mut self) -> Result<()> {
        let now = Instant::now();
        let mut buf = [0u8; 2048];
        loop {
            match self.sock.recv(&mut buf) {
                Ok(n) => {
                    if let Some(DatagramEvent::ConnectionEvent(_, e)) = self.ep.handle(now, self.to, None, None, buf[..n].into(), &mut vec![]) {
                        self.conn.handle_event(e);
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if passing(&e) => {}
                Err(e) => return Err(e),
            }
        }
        if self.conn.poll_timeout().is_some_and(|t| t <= now) {
            self.conn.handle_timeout(now);
        }
        while let Some(e) = self.conn.poll_endpoint_events() {
            if let Some(e) = self.ep.handle_event(self.ch, e) {
                self.conn.handle_event(e);
            }
        }
        while let Some(e) = self.conn.poll() {
            match e {
                Event::ConnectionLost { reason } => return Err(bad(reason)),
                Event::Stream(StreamEvent::Opened { .. } | StreamEvent::Readable { .. }) => self.listen()?,
                Event::Stream(StreamEvent::Finished { id }) => self.arrived.extend(self.flying.remove(&id).flatten()),
                Event::Stream(StreamEvent::Stopped { id, .. }) => {
                    self.flying.remove(&id);
                    self.out.retain(|(i, _)| *i != id);
                    let _ = self.conn.send_stream(id).reset(VarInt::from_u32(0));
                    self.gone(id);
                }
                _ => {}
            }
        }
        self.push();
        self.flush(now)
    }

    /// Quem pediu a transmissão desistiu.
    fn gone(&mut self, id: StreamId) {
        if self.watcher == Some(id) {
            self.watcher = None;
            self.watching = false;
        }
    }

    fn listen(&mut self) -> Result<()> {
        for d in [Dir::Uni, Dir::Bi] {
            while let Some(id) = self.conn.streams().accept(d) {
                self.asks.insert(id, vec![]);
            }
        }
        if let Some(id) = self.request {
            self.asks.entry(id).or_default();
        }
        let ids: Vec<_> = self.asks.keys().copied().collect();
        for id in ids {
            let mut got = self.asks.remove(&id).unwrap_or_default();
            let mut open = true;
            match self.conn.recv_stream(id).read(true) {
                Ok(mut c) => {
                    loop {
                        match c.next(65536) {
                            Ok(Some(x)) => got.extend(&x.bytes),
                            Err(ReadError::Blocked) => break,
                            Ok(None) | Err(ReadError::Reset(_)) => {
                                open = false;
                                break;
                            }
                        }
                    }
                    let _ = c.finalize();
                }
                Err(_) => open = false,
            }
            while let Some((kind, body, used)) = whole(&got) {
                got.drain(..used);
                self.on(id, kind, &body)?;
            }
            if open {
                self.asks.insert(id, got);
            } else if self.request == Some(id) {
                return Err(bad("o servidor encerrou o canal"));
            } else {
                self.gone(id);
            }
        }
        Ok(())
    }

    fn on(&mut self, id: StreamId, kind: u64, body: &[u8]) -> Result<()> {
        match kind {
            7 if self.request == Some(id) => self.ready = true,
            5 if self.request == Some(id) => return Err(bad(String::from_utf8_lossy(body))),
            // SUBSCRIBE: há alguém assistindo. SUBSCRIBE_OK com o apelido e nenhum parâmetro.
            3 => {
                self.alias += 1;
                self.watcher = Some(id);
                self.watching = true;
                let mut ok = vec![];
                num(&mut ok, self.alias);
                num(&mut ok, 0);
                self.put(id, message(4, &ok), None);
            }
            0x10 => return Err(bad("o servidor pediu para sair")),
            _ => {}
        }
        Ok(())
    }
}

/// Uma mensagem inteira no começo do que chegou: tipo, conteúdo e tamanho total.
fn whole(got: &[u8]) -> Option<(u64, Vec<u8>, usize)> {
    let mut d = got;
    let kind = read(&mut d)?;
    let len = u16::from_be_bytes(d.get(..2)?.try_into().ok()?) as usize;
    let body = d.get(2..2 + len)?.to_vec();
    Some((kind, body, got.len() - d.len() + 2 + len))
}

/// Falha que passa sozinha: a rede engasgou ou trocou. Quem decide se a conexão morreu é o QUIC.
fn passing(e: &Error) -> bool {
    use ErrorKind::*;
    matches!(e.kind(), WouldBlock | Interrupted | ConnectionReset | ConnectionRefused | NetworkUnreachable | HostUnreachable | NetworkDown)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(key: bool, time: u64) -> Vec<u8> {
        let mut v = vec![3];
        v.extend(crate::mp4::fragment(1, time, &[(b"abc", 1500, key)]));
        v
    }

    #[test]
    fn le_o_instante_e_o_tipo_do_quadro() {
        assert_eq!(frame(&part(true, 90_000)), Some((true, 90_000)));
        assert_eq!(frame(&part(false, 5 << 33)), Some((false, 5 << 33)));
        assert_eq!(frame(&[4; 200]), None);
    }

    #[test]
    fn pacote_no_formato_do_servidor() {
        let mut p = Pack::default();
        let (a, b) = (part(true, 7), part(false, 8));
        p.add(&a, frame(&a));
        p.add(&[4, 1, 2], None);
        p.add(&b, frame(&b));
        let d = p.take();
        assert_eq!(d[..2], [5, 3]);
        assert_eq!(u64::from_be_bytes(d[2..10].try_into().unwrap()), 8);
        let (mut at, mut parts) = (10, vec![]);
        while at < d.len() {
            let n = u32::from_be_bytes(d[at..at + 4].try_into().unwrap()) as usize;
            parts.push(d[at + 4..at + 4 + n].to_vec());
            at += 4 + n;
        }
        assert_eq!(parts, vec![a, vec![4, 1, 2], b]);
        assert!(p.take().is_empty() && !p.due(Duration::ZERO));
        // Só som: sem o sinal de vídeo.
        p.add(&[4], None);
        assert_eq!(p.take()[1], 0);
    }

    #[test]
    fn numeros_vao_e_voltam() {
        for n in [0, 1, 127, 128, 16_383, 16_384, 0x2F00, 1 << 28, 1 << 42, 1 << 49, 1 << 56, u64::MAX] {
            let mut v = vec![];
            num(&mut v, n);
            assert_eq!(read(&mut &v[..v.len() - 1]), None);
            v.push(9);
            let mut d = &v[..];
            assert_eq!(read(&mut d), Some(n));
            assert_eq!(d, [9]);
        }
        // Exemplos do próprio rascunho do protocolo.
        let mut v = vec![];
        num(&mut v, 0x2F00);
        assert_eq!(v, [0xaf, 0]);
    }

    #[test]
    fn mensagem_so_quando_chega_inteira() {
        let m = message(0x2F00, b"abc");
        assert!((0..m.len()).all(|n| whole(&m[..n]).is_none()));
        assert_eq!(whole(&m), Some((0x2F00, b"abc".to_vec(), m.len())));
    }
}
