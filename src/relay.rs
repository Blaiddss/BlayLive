//! O caminho do link: manda a transmissão, uma vez só, para `servidor/worker.js`, que entrega a quem
//! assiste. Não cria endereço nenhum, então o link abre na hora. O mesmo arquivo serve ao Android;
//! só a conexão segura muda (`Wire`). Sem ninguém assistindo, nada é enviado.
use crate::guard::Hold;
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

/// Vários quadros e sons em uma mensagem. Formato lido por `servidor/worker.js` e `web/player.html`:
/// 5, sinais (1 = começa em um quadro completo, 2 = tem vídeo), instante do último quadro (8 bytes)
/// e, para cada parte, o tamanho (4 bytes) e o conteúdo.
#[derive(Default)]
struct Pack {
    data: Vec<u8>,
    since: Option<Instant>,
}

impl Pack {
    fn add(&mut self, part: &[u8], video: Option<(bool, u64)>) {
        if self.data.is_empty() {
            self.data.extend([5, 0]);
            self.data.extend([0; 8]);
            self.since = Some(Instant::now());
            if matches!(video, Some((true, _))) {
                self.data[1] |= 1;
            }
        }
        if let Some((_, time)) = video {
            self.data[1] |= 2;
            self.data[2..10].copy_from_slice(&time.to_be_bytes());
        }
        self.data.extend((part.len() as u32).to_be_bytes());
        self.data.extend(part);
    }

    fn due(&self) -> bool {
        self.since.is_some_and(|t| t.elapsed() >= SLICE)
    }

    fn take(&mut self) -> Option<Message> {
        self.since = None;
        (!self.data.is_empty()).then(|| Message::binary(std::mem::take(&mut self.data)))
    }
}

/// Instante e tipo do quadro, lidos do próprio pedaço de MP4 (`mp4::fragment`, sempre igual).
fn frame(part: &[u8]) -> Option<(bool, u64)> {
    if part.first() != Some(&3) || part.len() < 101 {
        return None;
    }
    let time = u64::from_be_bytes(part[61..69].try_into().ok()?);
    Some((part[97..101] == [2, 0, 0, 0], time))
}

/// Mantém a transmissão no link até ela acabar. `connect` abre uma conexão nova com o servidor.
pub fn run<S: Wire>(hub: &Hub, key: &str, connect: impl Fn() -> std::io::Result<S>, on: impl Fn(Event)) {
    let mut wait = 300;
    while !hub.closed() {
        let began = Instant::now();
        match open(hub, key, &connect) {
            Ok(mut ws) => {
                on(Event::Up);
                let _ = pump(hub, &mut ws);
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

fn pump<S: Wire>(hub: &Hub, ws: &mut WebSocket<S>) -> Result<(), Error> {
    let mut feed: Option<(Receiver<Message>, Arc<Feedback>)> = None;
    let mut pack = Pack::default();
    let mut next: Option<Message> = None; // quadro completo, que começa o próximo pacote
    let mut clear = true;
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
                        if n == 0 {
                            (feed, next) = (None, None);
                            pack = Pack::default();
                        } else if feed.is_none() {
                            pack = Pack::default();
                            feed = hub.relay();
                        }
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
                if let Some(p) = pack.take() {
                    clear &= done(ws.write(p))?;
                }
                clear &= done(ws.send(m))?;
            }
            Ok(m) => {
                let part = m.clone().into_data();
                let video = frame(&part);
                if matches!(video, Some((true, _))) && !pack.data.is_empty() {
                    next = Some(m);
                    clear &= done(ws.send(pack.take().unwrap()))?;
                    continue;
                }
                back.left();
                pack.add(&part, video);
            }
            Err(RecvTimeoutError::Timeout) => {}
            // O `Hub` desistiu desta fila (o formato mudou com ela cheia): pega outra.
            Err(RecvTimeoutError::Disconnected) => feed = hub.relay(),
        }
        if pack.due() {
            clear &= done(ws.send(pack.take().unwrap()))?;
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
        let d = p.take().unwrap().into_data();
        assert_eq!(d[..2], [5, 3]);
        assert_eq!(u64::from_be_bytes(d[2..10].try_into().unwrap()), 8);
        let (mut at, mut parts) = (10, vec![]);
        while at < d.len() {
            let n = u32::from_be_bytes(d[at..at + 4].try_into().unwrap()) as usize;
            parts.push(d[at + 4..at + 4 + n].to_vec());
            at += 4 + n;
        }
        assert_eq!(parts, vec![a, vec![4, 1, 2], b]);
        assert!(p.take().is_none());
        // Só som: sem o sinal de vídeo.
        p.add(&[4], None);
        assert_eq!(p.take().unwrap().into_data()[1], 0);
    }
}
