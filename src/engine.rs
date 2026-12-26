//! O motor da transmissão: junta captura, codificação, som, servidor e link.
use crate::capture::{self, Capturer, Source, Target};
use crate::encoder::{Encoder, Packet, VideoConfig, AAC_CONFIG};
use crate::gfx::{Gpu, Scaler};
use crate::guard::{self, Hold};
use crate::server::{self, Hub};
use crate::tunnel::{self, Tunnel};
use crate::lang::Msg;
use crate::{audio, mp4, msg};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Quality {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

impl Quality {
    /// Taxa de bits recomendada para H.264 ao vivo.
    pub fn bitrate(&self) -> u32 {
        let px = (self.width * self.height) as f64;
        // 1080p60 ≈ 8 Mbps; cresce menos do que proporcionalmente.
        let k = (px / 2_073_600.0).powf(0.8) * (self.fps as f64 / 60.0).powf(0.65);
        (8_000_000.0 * k).clamp(1_000_000.0, 45_000_000.0) as u32
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Device {
    Gpu((u32, i32)),
    Cpu,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Wanted {
    pub source: Source,
    pub quality: Quality,
    pub device: Device,
    pub cursor: bool,
}

impl Source {
    /// PID para gravar só o som do aplicativo; `None` = som do PC inteiro.
    pub fn app_pid(&self) -> Option<u32> {
        matches!(self.target, Target::Window(_)).then_some(self.pid)
    }
}

#[derive(Clone, Default, Debug)]
pub struct Status {
    pub step: Msg,
    pub link: Option<String>,
    pub error: Option<Msg>,
    pub notice: Option<(Instant, Msg)>,
    pub fps: f32,
    pub mbps: f32,
    pub encoder: String,
}

pub struct Shared {
    pub hub: Hub2,
    pub clock: Instant,
    pub stop: AtomicBool,
    pub wanted: Mutex<Wanted>,
    /// Aumenta a cada troca feita pelo usuário.
    pub version: AtomicU64,
    pub status: Mutex<Status>,
    port: u16,
}

type Hub2 = Arc<Hub>;

impl Shared {
    pub fn notice(&self, text: Msg) {
        self.status.hold().notice = Some((Instant::now(), text));
    }

    pub fn status(&self) -> Status {
        self.status.hold().clone()
    }

    /// Troca tela, qualidade ou processador sem interromper a transmissão nem mudar o link.
    pub fn change(&self, w: Wanted) {
        let mut cur = self.wanted.hold();
        if *cur != w {
            *cur = w;
            self.version.fetch_add(1, Relaxed);
        }
    }

    pub fn finish(&self) {
        self.stop.store(true, Relaxed);
        self.hub.close();
    }

    pub fn local_url(&self) -> String {
        format!("http://127.0.0.1:{}/{}", self.port, self.hub.code)
    }
}

/// Começa uma transmissão nova, sempre com um código novo.
pub fn start(wanted: Wanted, public: bool) -> Result<Arc<Shared>, Msg> {
    let hub = Arc::new(Hub::new(tunnel::new_code(), mp4::audio_init(&AAC_CONFIG)));
    let port = server::start(hub.clone()).map_err(|e| msg!("Não consegui abrir o servidor: {e}", "Could not start the server: {e}"))?;
    let sh = Arc::new(Shared {
        hub,
        clock: Instant::now(),
        stop: AtomicBool::new(false),
        wanted: Mutex::new(wanted),
        version: AtomicU64::new(1),
        status: Mutex::new(Status {
            step: msg!("Preparando", "Getting ready"),
            ..Default::default()
        }),
        port,
    });
    let s = sh.clone();
    guard::spawn("vídeo", move || keep_video(&s));
    let s = sh.clone();
    guard::spawn("som", move || audio::run(s));
    if public {
        let s = sh.clone();
        guard::spawn("link", move || {
            if guard::catch(|| link(&s)).is_none() {
                s.status.hold().error = Some(msg!("O link falhou. Pare e comece de novo para gerar outro.", "The link failed. Stop and start again to get a new one."));
            }
        });
    } else {
        sh.status.hold().link = Some(sh.local_url());
    }
    Ok(sh)
}

/// O túnel abre junto com o programa e fica até fechar: um endereço novo leva uns 15
/// segundos para funcionar, e assim a espera corre enquanto o usuário escolhe o que
/// transmitir. Parado, ele não usa processador.
static TUNNEL: Mutex<Option<Tunnel>> = Mutex::new(None);

/// Garante um túnel aberto e conferido pela internet.
fn open_tunnel(
    slot: &mut Option<Tunnel>,
    port: u16,
    step: &dyn Fn(Msg),
    cancelled: &dyn Fn() -> bool,
) -> Result<(), Msg> {
    if slot.as_mut().is_none_or(|t| !t.alive()) {
        step(msg!("Criando o link", "Creating the link"));
        *slot = None;
        *slot = Some(Tunnel::open(port)?);
    }
    let tunnel = slot.as_mut().unwrap();
    step(if tunnel.ready {
        msg!("Testando o link", "Testing the link")
    } else {
        msg!("Liberando o link", "Activating the link")
    });
    let r = tunnel.verify(cancelled);
    if r.is_err() && !cancelled() {
        *slot = None;
    }
    r
}

/// Chamado quando o programa abre.
pub fn prepare() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        guard::spawn("túnel", || {
        if let Ok(port) = server::port() {
            let mut slot = TUNNEL.hold();
            let _ = open_tunnel(&mut slot, port, &|_| {}, &|| false);
        }
        });
    });
}

/// Confere se o link abre de verdade pela internet e só então mostra ao usuário.
fn link(sh: &Shared) {
    let step = |t: Msg| sh.status.hold().step = t;
    let stopped = || sh.stop.load(Relaxed);
    step(msg!("Liberando o link", "Activating the link"));
    let mut slot = TUNNEL.hold();
    let mut last = Msg::default();
    for _ in 0..3 {
        if stopped() {
            return;
        }
        if let Err(e) = open_tunnel(&mut slot, sh.port, &step, &stopped) {
            last = e;
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }
        let tunnel = slot.as_mut().unwrap();
        let long = format!("{}/{}", tunnel.url, sh.hub.code);
        let link = match tunnel::shorten(&long, &sh.hub.code) {
            Ok(short) => short.unwrap_or(long),
            Err(_) => {
                sh.notice(msg!(
                    "O encurtador não respondeu, então desta vez o link é o completo.",
                    "The link shortener did not answer, so this time you get the full link."
                ));
                long
            }
        };
        sh.status.hold().link = Some(link);
        while !stopped() {
            if !tunnel.alive() {
                sh.status.hold().error =
                    Some(msg!("O link caiu. Pare e comece de novo para gerar outro.", "The link went down. Stop and start again to get a new one."));
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        return;
    }
    if !stopped() {
        sh.status.hold().error = Some(msg!("Não consegui criar o link: {last}", "Could not create the link: {last}"));
    }
}
/// Relógio de alta precisão; o `sleep` comum erra demais para 120 quadros por segundo.
struct Pacer(HANDLE);

impl Pacer {
    fn new() -> Self {
        unsafe {
            Self(
                CreateWaitableTimerExW(
                    None,
                    None,
                    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                    TIMER_ALL_ACCESS.0,
                )
                .unwrap_or_default(),
            )
        }
    }

    fn sleep(&self, d: Duration) {
        unsafe {
            let due = -((d.as_nanos() / 100) as i64);
            if self.0.is_invalid() || SetWaitableTimer(self.0, &due, 0, None, None, false).is_err() {
                std::thread::sleep(d);
            } else {
                WaitForSingleObject(self.0, 200);
            }
        }
    }
}

impl Drop for Pacer {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Pede ao Windows o relógio de 1 ms e desliga a economia de energia deste processo. Sem
/// isso, com um jogo cobrindo o BlayLive, o driver da placa cai pela metade dos quadros.
struct FullSpeed;

impl FullSpeed {
    fn throttle(off: bool) {
        let what = PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION;
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: if off { what } else { 0 },
            StateMask: 0,
        };
        unsafe {
            let _ = SetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                &state as *const _ as *const _,
                std::mem::size_of_val(&state) as u32,
            );
        }
    }

    fn new() -> Self {
        Self::throttle(true);
        unsafe { windows::Win32::Media::timeBeginPeriod(1) };
        Self
    }
}

impl Drop for FullSpeed {
    fn drop(&mut self) {
        unsafe { windows::Win32::Media::timeEndPeriod(1) };
        Self::throttle(false);
    }
}

/// Tudo que depende da resolução e da placa escolhidas.
struct Pipeline {
    gpu: Gpu,
    enc: Encoder,
    scaler: Scaler,
    ring: Vec<ID3D11Texture2D>,
    fps: u32,
    target_bitrate: u32,
    device: Device,
    quality: Quality,
}

const RING: usize = 8;

impl Pipeline {
    fn build(gpu: Option<Gpu>, w: &Wanted, sh: &Shared) -> Result<Self, String> {
        let hw = match w.device {
            Device::Gpu(l) => Some(l),
            Device::Cpu => None,
        };
        let q = w.quality;
        // Se a placa não aguentar o pedido, tenta 60 quadros e depois o processador.
        let mut tries = vec![(hw, q.fps)];
        if q.fps > 60 {
            tries.push((hw, 60));
        }
        if hw.is_some() {
            tries.push((None, q.fps.min(60)));
        }
        let gpu = match gpu {
            Some(g) => g,
            None => Gpu::new(hw).map_err(|e| e.to_string())?,
        };
        let mut last = String::new();
        for (i, (hw, fps)) in tries.into_iter().enumerate() {
            let quality = Quality { fps, ..q };
            let cfg = VideoConfig {
                width: q.width,
                height: q.height,
                fps,
                bitrate: quality.bitrate(),
            };
            match Encoder::new(&gpu, hw, cfg) {
                Ok(enc) => {
                    if i > 0 {
                        let (h, f) = (q.height, q.fps);
                        sh.notice(if hw.is_some() {
                            msg!("Sua placa não codifica {h}p a {f} fps; usando {fps} fps.", "Your GPU cannot encode {h}p at {f} fps; using {fps} fps.")
                        } else {
                            msg!("Sua placa não codifica {h}p; usando o processador.", "Your GPU cannot encode {h}p; using the CPU.")
                        });
                    }
                    sh.status.hold().encoder =
                        if hw.is_some() { "GPU" } else { "CPU" }.into();
                    let mut ring = Vec::new();
                    for _ in 0..RING {
                        ring.push(
                            gpu.texture(
                                q.width,
                                q.height,
                                DXGI_FORMAT_NV12,
                                D3D11_BIND_RENDER_TARGET.0 as u32,
                                false,
                            )
                            .map_err(|e| e.to_string())?,
                        );
                    }
                    return Ok(Self {
                        scaler: Scaler::new(&gpu, q.width, q.height, true),
                        enc,
                        ring,
                        fps,
                        target_bitrate: cfg.bitrate,
                        device: w.device,
                        quality: q,
                        gpu,
                    });
                }
                Err(e) => last = e.to_string(),
            }
        }
        Err(last)
    }
}

/// Mantém o vídeo no ar: se a captura falhar (driver reiniciado, memória cheia), recomeça no
/// mesmo link. Só desiste depois de várias falhas seguidas.
fn keep_video(sh: &Shared) {
    let (mut tries, mut worked) = (0u64, false);
    loop {
        let began = Instant::now();
        let e = match guard::catch(|| video(sh)) {
            Some(Ok(())) => return,
            Some(Err(e)) => e,
            None => crate::lang::tr("falha interna", "internal failure").into(),
        };
        if sh.stop.load(Relaxed) {
            return;
        }
        guard::note(&format!("o vídeo parou: {e}"));
        // Se nunca chegou a funcionar, insiste pouco: o aviso precisa aparecer logo.
        worked |= began.elapsed() > Duration::from_secs(5);
        let limit = if worked { 10 } else { 2 };
        tries = if began.elapsed() > Duration::from_secs(60) { 1 } else { tries + 1 };
        if tries > limit {
            sh.status.hold().error = Some(msg!("A captura de vídeo parou: {e}", "Video capture stopped: {e}"));
            return;
        }
        sh.notice(msg!("A captura falhou e está recomeçando. O link é o mesmo.", "The capture failed and is restarting. The link is the same."));
        std::thread::sleep(Duration::from_millis(500 * tries.min(6)));
    }
}

fn video(sh: &Shared) -> Result<(), String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        // O jogo sempre tem prioridade de GPU; aqui só garantimos o ritmo dos quadros.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
    let _speed = FullSpeed::new();
    let pacer = Pacer::new();
    let mut seen = 0u64;
    let mut wanted = sh.wanted.hold().clone();
    let mut pipe = Pipeline::build(None, &wanted, sh)?;
    let mut cap: Option<Capturer> = None;
    let mut full: Option<Capturer> = None; // monitor, para jogos em tela cheia exclusiva
    let mut last_frame = Instant::now();
    let mut warned_gone = false;
    let (mut slot, mut has_image) = (0usize, false);

    let mut packets: Vec<Packet> = Vec::new();
    let mut sent_header: (Vec<u8>, Vec<u8>) = Default::default();
    let mut seq = 0u32;
    let mut next = sh.clock.elapsed();
    let mut last_pts = 0u64;
    let mut failures = 0u32;

    let (mut stat_t, mut stat_n) = (Instant::now(), 0u32);
    let mut bitrate = pipe.target_bitrate;
    let mut calm = 0u32;
    let mut checked = Instant::now();

    while !sh.stop.load(Relaxed) {
        guard::drill("video");
        // Placa reiniciada: recomeça tudo (mesmo sem ninguém assistindo).
        if checked.elapsed() > Duration::from_secs(1) {
            checked = Instant::now();
            if pipe.gpu.lost() {
                return Err(crate::lang::tr("a placa de vídeo reiniciou", "the GPU restarted").into());
            }
        }
        // 1. O usuário trocou alguma coisa?
        let version = sh.version.load(Relaxed);
        if version != seen {
            seen = version;
            let new = sh.wanted.hold().clone();
            let device = new.device != pipe.device;
            if device || new.quality != pipe.quality {
                let gpu = (!device).then(|| pipe.gpu.clone());
                match Pipeline::build(gpu, &new, sh) {
                    Ok(p) => {
                        pipe = p;
                        bitrate = pipe.target_bitrate;
                        cap = None;
                        full = None;
                        has_image = false;
                        sent_header = Default::default();
                    }
                    Err(e) => sh.notice(msg!("Não deu para trocar a qualidade: {e}", "Could not change the quality: {e}")),
                }
            }
            if new.source.target != wanted.source.target || new.cursor != wanted.cursor {
                cap = None;
                full = None;
            }
            warned_gone = false;
            wanted = new;
        }

        // 2. Captura. Enquanto a janela nova não aparece, o último quadro continua no ar.
        let target = wanted.source.target;
        if cap.is_none() {
            if capture::alive(target) {
                match Capturer::new(&pipe.gpu, target, wanted.cursor, pipe.fps) {
                    Ok(c) => cap = Some(c),
                    Err(e) if !warned_gone => {
                        warned_gone = true;
                        sh.notice(msg!("Não consegui capturar essa janela ({e}).", "Could not capture this window ({e})."));
                    }
                    Err(_) => {}
                }
            }
            last_frame = Instant::now();
        }
        if !warned_gone && !capture::alive(target) {
            warned_gone = true;
            sh.notice(msg!("A janela foi fechada. Escolha outra: o link continua o mesmo.", "The window was closed. Pick another one: the link stays the same."));
        }
        let mut frame = cap.as_mut().and_then(|c| c.latest());
        if frame.is_some() {
            last_frame = Instant::now();
            full = None;
        } else if full.is_some() || last_frame.elapsed() > Duration::from_secs(1) {
            // Jogo em tela cheia exclusiva não entrega quadros pela janela: pega do monitor
            // dele, e só enquanto ele estiver na frente.
            match capture::exclusive_fullscreen_monitor(target) {
                Some(m) => {
                    if full.is_none() {
                        full = Capturer::new(&pipe.gpu, m, wanted.cursor, pipe.fps).ok();
                    }
                    frame = full.as_mut().and_then(|c| c.latest());
                }
                None => {
                    full = None;
                    last_frame = Instant::now();
                }
            }
        }
        if let Some(f) = frame {
            let s = (slot + 1) % RING;
            if pipe.scaler.convert(&f.texture, f.content, &pipe.ring[s]).is_ok() {
                slot = s;
                has_image = true;
            }
        }

        // 3. Sem ninguém assistindo, não gasta nada codificando.
        if sh.hub.viewers() == 0 {
            pacer.sleep(Duration::from_millis(40));
            next = sh.clock.elapsed();
            if stat_t.elapsed() > Duration::from_secs(1) {
                stat_t = Instant::now();
                stat_n = 0;
                sh.hub.bytes.store(0, Relaxed);
                let mut st = sh.status.hold();
                st.fps = 0.0;
                st.mbps = 0.0;
            }
            continue;
        }

        // 4. Codifica.
        let mut result = pipe.enc.drain(&mut packets);
        if result.is_ok() && has_image && pipe.enc.ready() && pipe.enc.in_flight < 5 {
            if sh.hub.need_key.swap(false, Relaxed) {
                pipe.enc.force_key();
            }
            let pts = (next.as_micros() as u64).max(last_pts + 1000);
            last_pts = pts;
            result = pipe.enc.push(&pipe.ring[slot], pts);
        }
        if result.is_ok() {
            result = pipe.enc.drain(&mut packets);
        }

        // 5. Espera a hora do próximo quadro, já despachando o que ficar pronto.
        let period = Duration::from_nanos(1_000_000_000 / pipe.fps as u64);
        next += period;
        let now = sh.clock.elapsed();
        if now > next + period {
            next = now; // atrasou: pula quadros em vez de acumular
        }
        loop {
            for p in packets.drain(..) {
                stat_n += 1;
                let header = (pipe.enc.sps.clone(), pipe.enc.pps.clone());
                if p.key && header != sent_header && header.0.len() > 4 {
                    let q = pipe.quality;
                    sh.hub.set_video(
                        format!(
                            r#"{{"t":"cfg","codec":"{}","w":{},"h":{},"fps":{}}}"#,
                            mp4::codec_string(&header.0),
                            q.width,
                            q.height,
                            pipe.fps
                        ),
                        mp4::video_init(q.width, q.height, &header.0, &header.1),
                    );
                    sent_header = header;
                }
                if sent_header.0.is_empty() {
                    continue;
                }
                // Sai na hora, sem esperar o quadro seguinte para saber a duração exata. A folga
                // evita buracos quando um quadro atrasa; o próximo corta o que sobrar.
                let time = p.pts * 9 / 100;
                seq += 1;
                let frag = mp4::fragment(seq, time, &[(&p.data, 135_000 / pipe.fps, p.key)]);
                sh.hub.send_video(frag, p.key, time);
            }
            let left = next.saturating_sub(sh.clock.elapsed());
            if left.is_zero() {
                break;
            }
            if pipe.enc.in_flight > 0 && left > Duration::from_millis(2) {
                pacer.sleep(Duration::from_millis(1));
                if result.is_ok() {
                    result = pipe.enc.drain(&mut packets);
                }
            } else {
                pacer.sleep(left);
            }
        }

        // 6. Driver reiniciado, placa removida etc.: recria tudo e segue no mesmo link.
        if let Err(e) = result {
            failures += 1;
            if failures > 5 {
                return Err(e.to_string());
            }
            std::thread::sleep(Duration::from_millis(300));
            cap = None;
            full = None;
            has_image = false;
            pipe = Pipeline::build(None, &wanted, sh)?;
            sent_header = Default::default();
            continue;
        }

        // 7. Estatísticas e ajuste à internet de quem assiste.
        let t = stat_t.elapsed().as_secs_f32();
        if t >= 1.0 {
            {
                let mut st = sh.status.hold();
                st.fps = stat_n as f32 / t;
                st.mbps = sh.hub.bytes.swap(0, Relaxed) as f32 * 8.0 / 1e6 / t;
            }
            if stat_n > 0 {
                failures = 0;
            }
            stat_n = 0;
            stat_t = Instant::now();
            let drops = sh.hub.drops.swap(0, Relaxed) as usize;
            // Só baixa a qualidade de todos se pelo menos metade estiver travando.
            let new = if drops > 0 && drops * 2 >= sh.hub.viewers() {
                calm = 0;
                (bitrate as f32 * 0.75).max(pipe.target_bitrate as f32 * 0.25) as u32
            } else {
                calm += 1;
                if calm % 10 == 0 {
                    (bitrate as f32 * 1.12).min(pipe.target_bitrate as f32) as u32
                } else {
                    bitrate
                }
            };
            if new != bitrate {
                bitrate = new;
                pipe.enc.set_bitrate(bitrate);
            }
        }
    }
    Ok(())
}
