//! O caminho do link: manda a transmissão, uma vez só, para `servidor/worker.js`, que entrega a quem
//! assiste. Não cria endereço nenhum, então o link abre na hora. O mesmo arquivo serve ao Android;
//! só a conexão segura muda (`Wire`). Sem ninguém assistindo, nada é enviado. Quem consegue recebe o
//! vídeo pelo MoQ (`moq.rs`), quase sem atraso; esta conexão fica para os avisos e para os outros.
use crate::guard::{self, Hold};
use crate::moq::{self, frame, Pack, Side};
use crate::server::{Feedback, Hub};
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tungstenite::client::IntoClientRequest;
use tungstenite::{Error, Message, WebSocket};

/// Onde fica o servidor, por exemplo `live.blay.workers.dev`.
const HOST: &str = include_str!("../servidor/endereco.txt");

pub fn host() -> &'static str {
    HOST.trim()
}

/// Uma conexão segura já aberta com o servidor.
pub trait Wire: Read + Write {
    fn raw(&self) -> &TcpStream;
}

impl Wire for TcpStream {
    fn raw(&self) -> &TcpStream {
        self
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Event {
    /// O link está no ar.
    Up,
    /// Sem conexão: tentando de novo no mesmo link.
    Down,
    /// O código já é de outra transmissão.
    Taken,
}

/// Junta o que sai neste intervalo em uma mensagem só: o plano grátis conta mensagens.
const SLICE: Duration = Duration::from_millis(45);
const PING: Duration = Duration::from_secs(20);
const PING_LIVE: Duration = Duration::from_secs(2);
/// Sem notícia do servidor por este tempo, a conexão morreu. Com alguém assistindo, percebe logo.
const SILENT: Duration = Duration::from_secs(50);
const SILENT_LIVE: Duration = Duration::from_secs(8);

/// Mantém a transmissão no link até ela acabar. `connect` abre uma conexão nova com o servidor.
pub fn run<S: Wire>(hub: &Hub, key: &str, connect: impl Fn() -> std::io::Result<S>, on: impl Fn(Event)) {
    let side = Side::default();
    std::thread::scope(|s| {
        s.spawn(|| guard::catch(|| moq::run(hub, &side)));
        guard::catch(|| hold(hub, &side, key, connect, on));
        side.quit.store(true, Relaxed);
    });
}

fn hold<S: Wire>(hub: &Hub, side: &Side, key: &str, connect: impl Fn() -> std::io::Result<S>, on: impl Fn(Event)) {
    let mut wait = 300;
    while !hub.closed() {
        let began = Instant::now();
        match open(hub, key, &connect) {
            Ok(mut ws) => {
                on(Event::Up);
                let _ = pump(hub, side, &mut ws);
                hub.set_remote(0);
                if hub.closed() {
                    finish(&mut ws);
                    return;
                }
            }
            Err(Error::Http(r)) if r.status().as_u16() == 409 => return on(Event::Taken),
            Err(_) => {}
        }
        on(Event::Down);
        wait = if began.elapsed() > Duration::from_secs(20) { 300 } else { (wait * 2).min(5000) };
        let until = Instant::now() + Duration::from_millis(wait);
        while Instant::now() < until && !hub.closed() {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn open<S: Wire>(hub: &Hub, key: &str, connect: &impl Fn() -> std::io::Result<S>) -> Result<WebSocket<S>, Error> {
    let mut request = format!("wss://{}/{}/up", host(), hub.code).into_client_request()?;
    request.headers_mut().insert("x-blay-key", key.parse().map_err(|_| Error::AttackAttempt)?);
    request.headers_mut().insert("x-blay-moq", tungstenite::http::HeaderValue::from_static("18"));
    let wire = connect()?;
    let raw = wire.raw().try_clone()?;
    raw.set_nodelay(true)?;
    raw.set_read_timeout(Some(Duration::from_secs(8)))?;
    raw.set_write_timeout(Some(Duration::from_secs(8)))?;
    let (ws, _) = tungstenite::client::client(request, wire).map_err(|e| match e {
        tungstenite::HandshakeError::Failure(e) => e,
        tungstenite::HandshakeError::Interrupted(_) => Error::Io(ErrorKind::TimedOut.into()),
    })?;
    // Daqui em diante a mesma linha de execução lê e escreve, sem esperar parada em nenhuma das duas.
    raw.set_nonblocking(true)?;
    Ok(ws)
}

/// `Ok(false)` = a internet ainda não aceitou tudo; continua depois.
fn done(r: Result<(), Error>) -> Result<bool, Error> {
    match r {
        Ok(()) => Ok(true),
        Err(Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => Ok(false),
        Err(e) => Err(e),
    }
}

fn pump<S: Wire>(hub: &Hub, side: &Side, ws: &mut WebSocket<S>) -> Result<(), Error> {
    let mut feed: Option<(Receiver<Message>, Arc<Feedback>)> = None;
    let mut pack = Pack::default();
    let mut next: Option<Message> = None; // quadro completo, que começa o próximo pacote
    let mut clear = true;
    let mut here: Option<usize> = None; // quantos precisam do vídeo por aqui; sem resposta, todos
    let mut told: Option<bool> = None; // o que o servidor sabe do MoQ
    let (mut heard, mut pinged) = (Instant::now(), Instant::now());
    while !hub.closed() {
        // 1. O que o servidor conta.
        loop {
            match ws.read() {
                Ok(Message::Text(t)) => {
                    heard = Instant::now();
                    let t = t.as_str();
                    if let Some(n) = t.strip_prefix('n').and_then(|n| n.parse::<usize>().ok()) {
                        hub.set_remote(n);
                        if here.unwrap_or(n) == 0 {
                            (feed, next) = (None, None);
                            pack = Pack::default();
                        } else if feed.is_none() {
                            pack = Pack::default();
                            feed = hub.relay();
                        }
                    } else if let Some(n) = t.strip_prefix('w').and_then(|n| n.parse().ok()) {
                        here = Some(n); // logo em seguida vem o "n"
                    } else if let Some(token) = t.strip_prefix('m') {
                        *side.token.hold() = Some(token.to_string());
                        told = Some(false);
                    } else if let Some(n) = t.strip_prefix('a').and_then(|n| n.parse::<u64>().ok()) {
                        if let Some((_, back)) = &feed {
                            back.arrived(n);
                        }
                    } else if t == "k" {
                        hub.need_key.store(true, Relaxed);
                    } else if t == "h" {
                        next = None;
                        pack = Pack::default();
                        feed = hub.relay();
                    } else if t == "d" {
                        hub.dropped();
                    } else if let Some(n) = t.strip_prefix('l').and_then(|n| n.parse().ok()) {
                        hub.set_slow(n);
                    } else if let Some(n) = t.strip_prefix('v').and_then(|n| n.parse().ok()) {
                        hub.set_pace(n);
                    }
                }
                Ok(Message::Close(_)) => return Ok(()),
                Ok(_) => heard = Instant::now(),
                Err(Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        if heard.elapsed() > if feed.is_some() { SILENT_LIVE } else { SILENT } {
            return Err(Error::Io(ErrorKind::TimedOut.into()));
        }

        // 2. O que ainda não saiu vai primeiro. Enquanto isso a fila cresce, e o `Hub` pula quadros.
        if !clear {
            clear = done(ws.flush())?;
            if !clear {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
        }
        if pinged.elapsed() > if feed.is_some() { PING_LIVE } else { PING } {
            pinged = Instant::now();
            clear = done(ws.send(Message::Ping(Default::default())))?;
        }
        let up = side.up.load(Relaxed);
        if told.is_some_and(|t| t != up) {
            told = Some(up);
            clear = done(ws.send(Message::text(if up { "M1" } else { "M0" })))?;
        }
        if hub.photo_new.swap(false, Relaxed) {
            let mut v = vec![9];
            v.extend(hub.photo.hold().iter().flatten());
            clear &= done(ws.send(Message::binary(v)))?;
        }

        // 3. Junta e manda.
        let Some((rx, back)) = &feed else {
            std::thread::sleep(Duration::from_millis(25));
            continue;
        };
        // A internet ficou muito para trás: joga fora o que ainda não saiu e segue do próximo quadro completo.
        if back.take_stale() {
            pack = Pack::default();
            for m in next.take().into_iter().chain(rx.try_iter()) {
                if m.is_text() || matches!(m.clone().into_data().first(), Some(1 | 2)) {
                    clear &= done(ws.write(m))?;
                } else {
                    back.left();
                }
            }
        }
        let got = match next.take() {
            Some(m) => Ok(m),
            None => rx.recv_timeout(Duration::from_millis(4)),
        };
        match got {
            // Formato do vídeo e do som: vai sozinho, na ordem.
            Ok(m) if m.is_text() || matches!(m.clone().into_data().first(), Some(1 | 2)) => {
                if !pack.data.is_empty() {
                    clear &= done(ws.write(Message::binary(pack.take())))?;
                }
                clear &= done(ws.send(m))?;
            }
            Ok(m) => {
                let part = m.clone().into_data();
                let video = frame(&part);
                if matches!(video, Some((true, _))) && !pack.data.is_empty() {
                    next = Some(m);
                    clear &= done(ws.send(Message::binary(pack.take())))?;
                    continue;
                }
                back.left();
                pack.add(&part, video);
            }
            Err(RecvTimeoutError::Timeout) => {}
            // O `Hub` desistiu desta fila (o formato mudou com ela cheia): pega outra.
            Err(RecvTimeoutError::Disconnected) => feed = hub.relay(),
        }
        if pack.due(SLICE) {
            clear &= done(ws.send(Message::binary(pack.take())))?;
        }
    }
    Ok(())
}

/// Avisa que acabou, para o link parar de funcionar na hora.
fn finish<S: Wire>(ws: &mut WebSocket<S>) {
    let raw = ws.get_ref().raw();
    let _ = raw.set_nonblocking(false);
    let _ = raw.set_write_timeout(Some(Duration::from_secs(2)));
    let _ = raw.set_read_timeout(Some(Duration::from_millis(500)));
    let since = Instant::now();
    if ws.send(Message::text(r#"{"t":"end"}"#)).is_ok() {
        while since.elapsed() < Duration::from_secs(2) && ws.read().is_ok() {}
    }
}
