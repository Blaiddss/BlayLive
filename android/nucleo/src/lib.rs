//! Motor do BlayLive no Android. O servidor, o MP4 e a fita dos clipes são os mesmos arquivos do
//! Windows; o Java (`android/app`) cuida do que só o Android sabe fazer: tela, som e codificador.
mod guard;
#[path = "../../../src/h264.rs"]
mod h264;
#[path = "../../../src/moq.rs"]
mod moq;
#[path = "../../../src/mp4.rs"]
#[allow(dead_code)]
mod mp4;
#[path = "../../../src/relay.rs"]
mod relay;
#[path = "../../../src/server.rs"]
#[allow(dead_code)]
mod server;
#[path = "../../../src/tape.rs"]
mod tape;

use guard::Hold;
use jni::objects::{JByteBuffer, JClass, JString};
use jni::sys::{jboolean, jfloat, jint, jlong, jstring};
use jni::JNIEnv;
use server::Hub;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use tape::{Format, Tape};

/// Duração anotada em cada quadro (1/90000 s): cobre a espera pelo próximo, que corta o que sobrar.
const STILL: u32 = 90_000 * 16 / 100;

/// Uma saída de vídeo e som: a transmissão ou os clipes.
struct Out {
    to: To,
    size: (u32, u32),
    fps: u32,
    sps: Vec<u8>,
    pps: Vec<u8>,
    /// O formato mudou e ainda não foi avisado.
    fresh: bool,
    seq: u32,
}

#[derive(Clone)]
enum To {
    Link(Arc<Hub>),
    Clip(Arc<Tape>),
}

/// 0 = transmissão, 1 = clipes. Cada um com a sua trava: um nunca espera pelo outro.
static OUT: [Mutex<Option<Out>>; 2] = [Mutex::new(None), Mutex::new(None)];

impl Out {
    fn new(to: To) -> Self {
        Self { to, size: (0, 0), fps: 30, sps: vec![], pps: vec![], fresh: false, seq: 0 }
    }

    fn header(&mut self, nal: &[u8]) {
        let (slot, new) = match nal[0] & 31 {
            7 => (&mut self.sps, h264::no_reorder(nal)),
            8 => (&mut self.pps, nal.to_vec()),
            _ => return,
        };
        if *slot != new {
            *slot = new;
            self.fresh = true;
        }
    }

    /// Recebe o que saiu do codificador (Annex B).
    fn video(&mut self, raw: &[u8], us: u64) {
        let mut data = Vec::with_capacity(raw.len() + 16);
        let mut key = false;
        for nal in h264::annexb(raw) {
            match nal[0] & 31 {
                7 | 8 => self.header(nal),
                t @ (1 | 5) => {
                    key |= t == 5;
                    data.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                    data.extend_from_slice(nal);
                }
                _ => {}
            }
        }
        if data.is_empty() || self.sps.len() < 5 || self.pps.is_empty() {
            return;
        }
        let (w, h) = self.size;
        if key && std::mem::take(&mut self.fresh) {
            match &self.to {
                To::Clip(t) => t.format(Format { size: self.size, fps: self.fps, sps: self.sps.clone(), pps: self.pps.clone() }),
                To::Link(hub) => hub.set_video(
                    format!(r#"{{"t":"cfg","codec":"{}","w":{w},"h":{h},"fps":{}}}"#, mp4::codec_string(&self.sps), self.fps),
                    mp4::video_init(w, h, &self.sps, &self.pps),
                ),
            }
            if let To::Link(hub) = &self.to {
                // Este já é o quadro completo que o formato novo pediria.
                hub.need_key.store(false, Relaxed);
            }
        } else if self.fresh {
            return;
        }
        let time = us * 9 / 100;
        match &self.to {
            To::Clip(t) => t.image(&data, key, time),
            To::Link(hub) => {
                self.seq += 1;
                hub.send_video(mp4::fragment(self.seq, time, &[(&data, STILL.max(135_000 / self.fps.max(1)), key)]), key, time);
            }
        }
    }

    fn sound(&mut self, data: &[u8], at: u64) {
        match &self.to {
            To::Clip(t) => t.sound(data.to_vec(), at),
            To::Link(hub) => {
                self.seq += 1;
                hub.send_audio(mp4::fragment(self.seq, at, &[(data, 1024, true)]));
            }
        }
    }
}

fn with<T>(clip: jint, f: impl FnOnce(&mut Out) -> T) -> Option<T> {
    guard::catch(|| OUT.get(clip as usize)?.hold().as_mut().map(f)).flatten()
}

fn hub() -> Option<Arc<Hub>> {
    match &OUT[0].hold().as_ref()?.to {
        To::Link(h) => Some(h.clone()),
        To::Clip(_) => None,
    }
}

fn film() -> Option<Arc<Tape>> {
    match &OUT[1].hold().as_ref()?.to {
        To::Clip(t) => Some(t.clone()),
        To::Link(_) => None,
    }
}

/// Os bytes que o Android já deixou prontos na memória, sem copiar.
fn bytes<'a>(env: &'a JNIEnv, buf: &'a JByteBuffer, at: jint, len: jint) -> Option<&'a [u8]> {
    let (at, len) = (usize::try_from(at).ok()?, usize::try_from(len).ok()?);
    let (p, size) = (env.get_direct_buffer_address(buf).ok()?, env.get_direct_buffer_capacity(buf).ok()?);
    (at.checked_add(len)? <= size).then(|| unsafe { std::slice::from_raw_parts(p.add(at), len) })
}

fn text(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}

macro_rules! native {
    ($name:ident, ($($arg:ident: $ty:ty),*) $(-> $ret:ty)?, |$env:ident| $body:block) => {
        #[no_mangle]
        pub extern "system" fn $name(#[allow(unused_mut, unused_variables)] mut $env: JNIEnv, _: JClass, $($arg: $ty),*) $(-> $ret)? $body
    };
}

native!(Java_io_github_blaiddss_blaylive_Nucleo_iniciar, (dir: JString), |env| {
    guard::install(PathBuf::from(text(&mut env, &dir)));
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_porta, () -> jint, |env| {
    guard::catch(|| server::port().map_or(0, |p| p as jint)).unwrap_or(0)
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_anotar, (what: JString), |env| {
    let t = text(&mut env, &what);
    guard::note(&t);
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_abrir, (code: JString) -> jint, |env| {
    let code = text(&mut env, &code);
    guard::catch(|| {
        let hub = Arc::new(Hub::new(code, mp4::audio_init(&h264::AAC_CONFIG)));
        let port = server::start(hub.clone()).map_or(0, |p| p as jint);
        *OUT[0].hold() = Some(Out::new(To::Link(hub)));
        port
    })
    .unwrap_or(0)
});

/// 0 = conectando, 1 = no ar, 2 = sem conexão, tentando de novo, 3 = código em uso.
static LINK: Mutex<Option<Arc<AtomicU8>>> = Mutex::new(None);

// Põe a transmissão aberta no link. `port` = a ponte segura do Java (`Rede.java`).
native!(Java_io_github_blaiddss_blaylive_Nucleo_link, (port: jint, key: JString), |env| {
    let key = text(&mut env, &key);
    let state = Arc::new(AtomicU8::new(0));
    *LINK.hold() = Some(state.clone());
    if let Some(hub) = hub() {
        guard::spawn("link", move || {
            relay::run(&hub, &key, || std::net::TcpStream::connect(("127.0.0.1", port as u16)), |e| {
                state.store(match e { relay::Event::Up => 1, relay::Event::Down => 2, relay::Event::Taken => 3 }, Relaxed);
            });
        });
    }
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_linkEstado, () -> jint, |env| {
    LINK.hold().as_ref().map_or(0, |s| s.load(Relaxed) as jint)
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_fechar, (), |env| {
    if let Some(o) = OUT[0].hold().take() {
        if let To::Link(h) = o.to {
            h.close();
        }
    }
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_formato, (clip: jint, w: jint, h: jint, fps: jint), |env| {
    with(clip, |o| {
        (o.size, o.fps) = ((w as u32, h as u32), fps.max(1) as u32);
        (o.sps, o.pps, o.fresh) = (vec![], vec![], false);
    });
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_cabecalho, (clip: jint, buf: JByteBuffer, at: jint, len: jint), |env| {
    if let Some(d) = bytes(&env, &buf, at, len) {
        with(clip, |o| h264::annexb(d).into_iter().for_each(|n| o.header(n)));
    }
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_video, (clip: jint, buf: JByteBuffer, at: jint, len: jint, us: jlong), |env| {
    if let Some(d) = bytes(&env, &buf, at, len) {
        with(clip, |o| o.video(d, us.max(0) as u64));
    }
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_som, (clip: jint, buf: JByteBuffer, at: jint, len: jint, sample: jlong), |env| {
    if let Some(d) = bytes(&env, &buf, at, len) {
        with(clip, |o| o.sound(d, sample.max(0) as u64));
    }
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_assistindo, () -> jint, |env| {
    hub().map_or(0, |h| h.viewers() as jint)
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_pedeQuadro, () -> jboolean, |env| {
    hub().is_some_and(|h| h.need_key.swap(false, Relaxed)) as jboolean
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_ajuste, (agora: jint, alvo: jint) -> jint, |env| {
    hub().map_or(agora, |h| h.tune(agora.max(0) as u32, alvo.max(0) as u32) as jint)
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_enviados, () -> jlong, |env| {
    hub().map_or(0, |h| h.bytes.swap(0, Relaxed) as jlong)
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_fitaAbrir, (secs: jint, limit: jlong, dir: JString), |env| {
    let dir = PathBuf::from(text(&mut env, &dir));
    *OUT[1].hold() = Some(Out::new(To::Clip(Arc::new(Tape::new(secs.max(1) as u32, limit.max(1 << 20) as usize, dir)))));
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_fitaTempo, (secs: jint), |env| {
    if let Some(t) = film() {
        t.secs.store(secs.max(1) as u32, Relaxed);
    }
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_fitaFechar, (), |env| {
    OUT[1].hold().take();
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_fitaTem, () -> jfloat, |env| {
    film().map_or(0.0, |t| t.held())
});

native!(Java_io_github_blaiddss_blaylive_Nucleo_fitaDisco, (), |env| {
    if let Some(t) = film() {
        guard::catch(|| t.spill());
    }
});

// Salva os últimos segundos. Devolve "segundos" ou "!motivo"; vazio = nada gravado ainda.
native!(Java_io_github_blaiddss_blaylive_Nucleo_fitaSalvar, (path: JString) -> jstring, |env| {
    let path = PathBuf::from(text(&mut env, &path));
    let r = guard::catch(|| {
        let Some(c) = film().and_then(|t| t.cut()) else { return String::new() };
        match c.write(&path) {
            Ok(()) => format!("{:.1}", c.secs()),
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                format!("!{e}")
            }
        }
    });
    env.new_string(r.unwrap_or_else(|| "!falha interna".into())).map_or(std::ptr::null_mut(), |s| s.into_raw())
});