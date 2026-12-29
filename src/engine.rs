//! O motor da transmissão: junta captura, codificação, som, servidor e link.
use crate::capture::{self, Capturer, Source, Target};
use crate::encoder::{Encoder, Packet, VideoConfig, AAC_CONFIG};
use crate::gfx::{Gpu, Scaler};
use crate::guard::{self, Hold};
use crate::server::{self, Hub};
use crate::tunnel::{self, Tunnel};
use crate::lang::Msg;
use crate::tape::{Format, Tape};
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

    /// Um clipe não depende da internet: pode ser mais nítido.
    pub fn clip_bitrate(&self) -> u32 {
        self.bitrate() / 2 * 3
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
    /// O endereço completo, sem o encurtador: é por ele que o Discord busca a prévia.
    pub direct: Option<String>,
    /// O link já pode ser enviado, mas quem abrir ainda espera o endereço existir na internet.
    pub opening: bool,
    pub error: Option<Msg>,
    pub notice: Option<(Instant, Msg)>,
    pub fps: f32,
    /// Quadros codificados de verdade (os repetidos não são).
    pub encoded: f32,
    pub mbps: f32,
    pub encoder: String,
    /// Por que o microfone escolhido para os clipes não está gravando.
    pub mic: Option<Msg>,
}

pub struct Shared {
    pub hub: Hub2,
    pub clock: Instant,
    pub stop: AtomicBool,
    pub wanted: Mutex<Wanted>,
    /// Aumenta a cada troca feita pelo usuário.
    pub version: AtomicU64,
    pub status: Mutex<Status>,
    /// Gravando para os clipes: em vez de ir para um link, tudo fica na fita, só neste PC.
    pub tape: Option<Arc<Tape>>,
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

    /// Tem alguém assistindo, ou é a gravação dos clipes?
    pub fn watched(&self) -> bool {
        self.tape.is_some() || self.hub.viewers() > 0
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
    let sh = run(hub, wanted, None, port);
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

/// Grava para os clipes: a mesma captura da transmissão, sem servidor, sem link e sem internet.
pub fn record(wanted: Wanted, tape: Arc<Tape>) -> Arc<Shared> {
    run(Arc::new(Hub::new(String::new(), vec![])), wanted, Some(tape), 0)
}

fn run(hub: Hub2, wanted: Wanted, tape: Option<Arc<Tape>>, port: u16) -> Arc<Shared> {
    let (video, sound) = if tape.is_some() { ("vídeo do clipe", "som do clipe") } else { ("vídeo", "som") };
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
        tape,
        port,
    });
    let s = sh.clone();
    guard::spawn(video, move || keep_video(&s));
    let s = sh.clone();
    guard::spawn(sound, move || audio::run(s));
    sh
}

/// O túnel abre junto com o programa e fica até fechar: assim a espera pelo endereço corre
/// enquanto o usuário escolhe o que transmitir. Parado, ele não usa processador.
static TUNNEL: Mutex<Option<Tunnel>> = Mutex::new(None);

/// De quanto em quanto tempo pergunta se o endereço novo já existe, e até quando.
const ASK: Duration = Duration::from_secs(2);
const PATIENCE: Duration = Duration::from_secs(40 * 60);

/// Garante um túnel aberto. O endereço dele pode ainda não existir na internet.
fn open_tunnel(slot: &mut Option<Tunnel>, port: u16, step: &dyn Fn(Msg)) -> Result<(), Msg> {
    if let Some(t) = slot.as_mut().filter(|t| t.ready) {
        // Já funcionou antes: confere se continua de pé (o PC pode ter dormido).
        step(msg!("Testando o link", "Testing the link"));
        let since = Instant::now();
        while t.alive() {
            if t.check().is_ok() {
                return Ok(());
            }
            if since.elapsed() > Duration::from_secs(30) {
                break;
            }
            std::thread::sleep(Duration::from_millis(800));
        }
        *slot = None;
    }
    if slot.as_mut().is_none_or(|t| !t.alive()) {
        step(msg!("Criando o link", "Creating the link"));
        *slot = None;
        *slot = Some(Tunnel::open(port)?);
    }
    Ok(())
}

/// Chamado quando o programa abre, mesmo escondido na setinha: prepara o link e o mantém pronto.
/// Com o PC dormindo ou sem internet por uns 10 minutos, a Cloudflare apaga o endereço; aqui ele é
/// trocado antes de alguém precisar.
pub fn prepare() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        guard::spawn("túnel", || {
            let Ok(port) = server::port() else { return };
            let (mut since, mut bad, mut failed) = (Instant::now(), 0, 0);
            loop {
                // Solta o túnel entre uma conferida e outra: transmitir não espera por isto. Com uma
                // transmissão no ar, quem cuida dele é ela, e aqui só espera.
                let rest = {
                    let mut slot = TUNNEL.hold();
                    if slot.as_mut().is_some_and(|t| !t.alive()) {
                        *slot = None;
                    }
                    match slot.as_mut() {
                        Some(t) => {
                            if t.check().is_ok() {
                                bad = 0;
                                Duration::from_secs(120)
                            } else if t.ready {
                                bad += 1;
                                if bad >= 4 {
                                    (*slot, bad) = (None, 0);
                                }
                                Duration::from_secs(15)
                            } else {
                                if since.elapsed() > PATIENCE {
                                    t.forget();
                                    *slot = None;
                                }
                                ASK
                            }
                        }
                        None => {
                            since = Instant::now();
                            if open_tunnel(&mut slot, port, &|_| {}).is_ok() {
                                failed = 0;
                                ASK
                            } else {
                                failed = (failed + 1).min(5);
                                Duration::from_secs(20 << failed)
                            }
                        }
                    }
                };
                std::thread::sleep(rest);
            }
        });
    });
}
/// Mostra o link curto assim que ele existe. Se o endereço do túnel ainda não estiver na internet,
/// quem abrir o link espera em uma página que entra sozinha (`servidor/worker.js`).
fn link(sh: &Shared) {
    let step = |t: Msg| sh.status.hold().step = t;
    let stopped = || sh.stop.load(Relaxed);
    step(msg!("Criando o link", "Creating the link"));
    let mut slot = TUNNEL.hold();
    let mut tries = 0;
    while let Err(last) = open_tunnel(&mut slot, sh.port, &step) {
        tries += 1;
        if stopped() {
            return;
        }
        if tries == 3 {
            sh.status.hold().error = Some(msg!("Não consegui criar o link: {last}", "Could not create the link: {last}"));
            return;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    if stopped() {
        return;
    }
    let tunnel = slot.as_mut().unwrap();
    let long = format!("{}/{}", tunnel.url, sh.hub.code);
    let short = tunnel::shorten(&long, &sh.hub.code).unwrap_or_else(|_| {
        sh.notice(msg!(
            "O encurtador não respondeu, então desta vez o link é o completo.",
            "The link shortener did not answer, so this time you get the full link."
        ));
        None
    });
    let since = Instant::now();
    let mut asked: Option<Instant> = None;
    let mut open = tunnel.ready;
    {
        let mut st = sh.status.hold();
        st.step = msg!("Liberando o link, pode levar minutos", "Activating the link, it can take minutes");
        // O completo só serve depois que o endereço existe: antes disso, daria erro para quem abre.
        st.link = short.clone().or_else(|| open.then(|| long.clone()));
        st.direct = open.then(|| long.clone());
        st.opening = !open;
    }
    while !stopped() {
        if !tunnel.alive() {
            let mut st = sh.status.hold();
            st.opening = false;
            st.error = Some(msg!("O link caiu. Pare e comece de novo para gerar outro.", "The link went down. Stop and start again to get a new one."));
            return;
        }
        if !open && asked.is_none_or(|t| t.elapsed() > ASK) {
            open = tunnel.check().is_ok();
            asked = Some(Instant::now());
            let mut st = sh.status.hold();
            if open {
                st.link = Some(short.clone().unwrap_or_else(|| long.clone()));
                st.direct = Some(long.clone());
                st.opening = false;
            } else if since.elapsed() > PATIENCE {
                (st.link, st.opening) = (None, false);
                st.error = Some(msg!("O endereço do link não ficou pronto. Pare e comece de novo.", "The link address never got ready. Stop and start again."));
                drop(st);
                tunnel.forget();
                *slot = None;
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}/// Relógio de alta precisão; o `sleep` comum erra demais para 120 quadros por segundo.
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

/// Quem está usando: a transmissão e os clipes podem rodar juntos.
static FAST: Mutex<u32> = Mutex::new(0);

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
        let mut n = FAST.hold();
        *n += 1;
        Self::throttle(true);
        unsafe { windows::Win32::Media::timeBeginPeriod(1) };
        Self
    }
}

impl Drop for FullSpeed {
    fn drop(&mut self) {
        unsafe { windows::Win32::Media::timeEndPeriod(1) };
        let mut n = FAST.hold();
        *n -= 1;
        if *n == 0 {
            Self::throttle(false);
        }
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
/// Com a imagem parada, repete o último quadro só de vez em quando: mantém o vídeo vivo no player
/// e deixa a imagem mais nítida.
const KEEP: Duration = Duration::from_millis(100);
/// Duração anotada em cada quadro (1/90000 s): cobre a espera pelo próximo, que corta o que sobrar.
const STILL: u32 = 90_000 * 16 / 100;
/// De quanto em quanto tempo sai um quadro completo. O codificador conta em quadros, e sem os
/// repetidos a conta dele esticaria; o player reserva joga fora o que veio antes do último.
const WHOLE: Duration = Duration::from_millis(1950);
/// Tempo sem ninguém assistindo até soltar a captura da tela.
const ALONE: Duration = Duration::from_secs(3);

/// O codificador divide a internet como se todo segundo tivesse a quantidade combinada de quadros.
/// Como os repetidos não são mais codificados (um vídeo de 30 em uma transmissão de 60 usa só
/// metade), a parte deles vai para os quadros de verdade, que ficam mais nítidos.
struct Share {
    gaps: [f32; 8],
    n: usize,
    /// Multiplicador em uso.
    now: f32,
    /// Teto: baixa se o codificador passar do combinado.
    top: f32,
    since: Instant,
}

impl Share {
    const MAX: f32 = 3.0;

    fn new() -> Self {
        Self { gaps: [1.0; 8], n: 0, now: 1.0, top: Self::MAX, since: Instant::now() }
    }

    /// Mais um quadro, `gap` períodos depois do anterior. Devolve se o multiplicador mudou.
    fn frame(&mut self, gap: f32) -> bool {
        self.gaps[self.n % 8] = gap.clamp(1.0, Self::MAX);
        self.n += 1;
        let last = self.gaps[self.n % 8..].iter().chain(&self.gaps[..self.n % 8]);
        let mean = |it: &mut dyn Iterator<Item = &f32>, n: f32| it.sum::<f32>() / n;
        let (all, new) = (mean(&mut last.clone(), 8.0), mean(&mut last.skip(5), 3.0));
        // Ritmo irregular conta pela média; se acelerou de verdade, valem só os últimos.
        let want = if new < all * 0.7 { new } else { all }.min(self.top).max(1.0);
        // Desce na hora (o movimento voltou e a internet não pode estourar) e sobe com calma.
        if want < self.now * 0.88 {
            self.now = want;
        } else if want > self.now * 1.15 {
            if self.since.elapsed() < Duration::from_millis(400) {
                return false;
            }
            self.now = want;
        } else {
            self.since = Instant::now();
            return false;
        }
        self.since = Instant::now();
        true
    }

    /// Uma vez por segundo: quanto saiu, comparado ao combinado.
    fn check(&mut self, produced: f32) {
        self.top = if self.now > 1.0 && produced > 1.15 { (self.now / produced).max(1.0) } else { (self.top * 1.05).min(Self::MAX) };
    }
}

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
            let bitrate = if sh.tape.is_some() { quality.clip_bitrate() } else { quality.bitrate() };
            let cfg = VideoConfig {
                width: q.width,
                height: q.height,
                fps,
                bitrate,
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
        if sh.tape.is_none() {
            sh.notice(msg!("A captura falhou e está recomeçando. O link é o mesmo.", "The capture failed and is restarting. The link is the same."));
        }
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
    let mut fresh = false; // há imagem nova ainda não codificada
    let mut watched = Instant::now(); // última vez que havia alguém assistindo
    let mut back = Instant::now(); // quando alguém voltou a assistir

    let mut packets: Vec<Packet> = Vec::new();
    let mut sent_header: (Vec<u8>, Vec<u8>) = Default::default();
    let mut seq = 0u32;
    let mut next = sh.clock.elapsed();
    let mut last_pts = 0u64;
    let mut pushed = sh.clock.elapsed(); // último quadro mandado ao codificador
    let mut whole = Duration::ZERO; // último quadro completo pedido
    let mut share = Share::new();
    let mut failures = 0u32;

    let (mut stat_t, mut stat_n) = (Instant::now(), 0u32);
    let (mut stat_bytes, mut stat_still) = (0usize, Duration::ZERO);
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
                        fresh = false;
                        sent_header = Default::default();
                        share = Share::new();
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

        // Sem ninguém assistindo, solta a captura: o Windows para de copiar a tela.
        let alone = !sh.watched();
        if !alone {
            if watched.elapsed() > ALONE {
                back = Instant::now();
            }
            watched = Instant::now();
        }
        let resting = alone && watched.elapsed() > ALONE;
        if resting {
            cap = None;
            full = None;
        }

        // 2. Captura. Enquanto a janela nova não aparece, o último quadro continua no ar.
        let target = wanted.source.target;
        if cap.is_none() && !resting {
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
        // Sem ninguém assistindo não há o que converter; quem chega recebe a imagem do momento.
        let mut frame = if alone { None } else { cap.as_mut().and_then(|c| c.latest()) };
        if frame.is_some() {
            last_frame = Instant::now();
            full = None;
        } else if !alone && full.is_some() || !alone && last_frame.elapsed() > Duration::from_secs(1) {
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
            if pipe.scaler.convert(&f.texture, f.content, f.mark.as_ref(), &pipe.ring[s]).is_ok() {
                slot = s;
                has_image = true;
                fresh = true;
            }
        }

        // 3. Sem ninguém assistindo, não gasta nada codificando.
        if alone {
            pacer.sleep(Duration::from_millis(40));
            next = sh.clock.elapsed();
            if stat_t.elapsed() > Duration::from_secs(1) {
                stat_t = Instant::now();
                stat_n = 0;
                sh.hub.bytes.store(0, Relaxed);
                (stat_bytes, stat_still) = (0, Duration::ZERO);
                let mut st = sh.status.hold();
                st.fps = 0.0;
                st.encoded = 0.0;
                st.mbps = 0.0;
            }
            continue;
        }

        // 4. Codifica só imagem nova. A repetida entra quando alguém pede um quadro completo, para
        // manter o vídeo vivo ou para empurrar um quadro que ficou preso no codificador.
        let period = Duration::from_nanos(1_000_000_000 / pipe.fps as u64);
        let mut sent = false;
        let mut result = pipe.enc.drain(&mut packets);
        let idle = sh.clock.elapsed().saturating_sub(pushed);
        // Quem acabou de chegar espera um instante pela imagem de agora, não vê a antiga.
        let old = !fresh && back.elapsed() < Duration::from_millis(300);
        let repeat = !old && (sh.hub.need_key.load(Relaxed) || idle >= KEEP || pipe.enc.in_flight > 0 && idle >= Duration::from_millis(40).max(period * 2));
        if result.is_ok() && has_image && (fresh || repeat) && pipe.enc.ready() && pipe.enc.in_flight < 5 {
            let now = sh.clock.elapsed();
            if sh.hub.need_key.swap(false, Relaxed) || now.saturating_sub(whole) >= WHOLE {
                pipe.enc.force_key();
                whole = now;
            }
            if share.frame(now.saturating_sub(pushed).as_secs_f32() / period.as_secs_f32()) {
                pipe.enc.set_bitrate((bitrate as f32 * share.now) as u32);
            }
            stat_still += now.saturating_sub(pushed).saturating_sub(period);
            pushed = now;
            (sent, fresh) = (true, false);
            let pts = (now.as_micros() as u64).max(last_pts + 1000);
            last_pts = pts;
            result = pipe.enc.push(&pipe.ring[slot], pts);
        }
        if result.is_ok() {
            result = pipe.enc.drain(&mut packets);
        }

        // 5. Espera a hora do próximo quadro e a chegada dele, já despachando o que ficar pronto.
        // Um tiquinho mais cedo a cada vez, até andar junto com a tela: o quadro sai assim que chega.
        if sent {
            next += period - period / 64;
        }
        let now = sh.clock.elapsed();
        if now > next + period {
            next = now; // atrasou: pula quadros em vez de acumular
        }
        loop {
            for p in packets.drain(..) {
                stat_n += 1;
                stat_bytes += p.data.len();
                let header = (pipe.enc.sps.clone(), pipe.enc.pps.clone());
                if p.key && header != sent_header && header.0.len() > 4 {
                    let q = pipe.quality;
                    if let Some(t) = &sh.tape {
                        t.format(Format { size: (q.width, q.height), fps: pipe.fps, sps: header.0.clone(), pps: header.1.clone() });
                    }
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
                if let Some(t) = &sh.tape {
                    t.image(&p.data, p.key, time);
                    continue;
                }
                seq += 1;
                let frag = mp4::fragment(seq, time, &[(&p.data, STILL.max(135_000 / pipe.fps), p.key)]);
                sh.hub.send_video(frag, p.key, time);
            }
            let now = sh.clock.elapsed();
            let left = next.saturating_sub(now);
            let busy = pipe.enc.in_flight > 0;
            if left.is_zero() {
                // Já pode sair outro: falta chegar a imagem.
                let still = (pushed + KEEP).saturating_sub(now);
                if fresh || result.is_err() || still.is_zero() || sh.hub.need_key.load(Relaxed) || sh.version.load(Relaxed) != seen {
                    if !sent {
                        pacer.sleep(Duration::from_millis(1)); // o codificador ainda não pôde receber
                    }
                    break;
                }
                let nap = still.min(Duration::from_millis(if busy { 1 } else { 15 }));
                match full.as_mut().or(cap.as_mut()) {
                    Some(c) => {
                        if c.wait(nap) {
                            break;
                        }
                    }
                    None => pacer.sleep(nap),
                }
                if !busy {
                    if sh.stop.load(Relaxed) || !sh.watched() {
                        break;
                    }
                    continue;
                }
            } else if busy && left > Duration::from_millis(2) {
                pacer.sleep(Duration::from_millis(1));
            } else {
                pacer.sleep(left);
                continue;
            }
            if result.is_ok() {
                result = pipe.enc.drain(&mut packets);
            }
            if busy && pipe.enc.in_flight > 0 && sh.clock.elapsed().saturating_sub(pushed) >= Duration::from_millis(40).max(period * 2) {
                break;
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
            fresh = false;
            share = Share::new();
            pipe = Pipeline::build(None, &wanted, sh)?;
            sent_header = Default::default();
            continue;
        }

        // 7. Estatísticas e ajuste à internet de quem assiste.
        let t = stat_t.elapsed().as_secs_f32();
        if t >= 1.0 {
            {
                let mut st = sh.status.hold();
                // Quadro igual ao anterior não é codificado, mas quem assiste vê o mesmo ritmo.
                st.fps = (stat_n as f32 / t + stat_still.as_secs_f32() / t * pipe.fps as f32).min(pipe.fps as f32);
                st.encoded = stat_n as f32 / t;
                st.mbps = sh.hub.bytes.swap(0, Relaxed) as f32 * 8.0 / 1e6 / t;
            }
            if stat_n > 0 {
                failures = 0;
            }
            share.check(stat_bytes as f32 * 8.0 / t / bitrate as f32);
            (stat_n, stat_bytes, stat_still) = (0, 0, Duration::ZERO);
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
                pipe.enc.set_bitrate((bitrate as f32 * share.now) as u32);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repetidos_cedem_a_parte_deles_para_os_quadros_de_verdade() {
        let feed = |s: &mut Share, gap: f32, n: usize| (0..n).for_each(|_| {
            s.since -= Duration::from_millis((gap * 17.0) as u64);
            s.frame(gap);
        });
        let mut s = Share::new();
        feed(&mut s, 1.0, 60);
        assert_eq!(s.now, 1.0);
        // Um quadro perdido de vez em quando não mexe em nada.
        (0..10).for_each(|_| {
            feed(&mut s, 1.0, 9);
            feed(&mut s, 2.0, 1);
        });
        assert_eq!(s.now, 1.0);
        // Vídeo de 30 em transmissão de 60: cada quadro leva o dobro.
        feed(&mut s, 2.0, 60);
        assert!((s.now - 2.0).abs() < 0.2, "{}", s.now);
        // Parado: tem teto. O movimento voltou: cai em três quadros.
        feed(&mut s, 6.0, 60);
        assert!((2.6..=Share::MAX).contains(&s.now), "{}", s.now);
        feed(&mut s, 1.0, 3);
        assert_eq!(s.now, 1.0);
        // Ritmo irregular (1, 3, 2...): vale a média.
        (0..30).for_each(|_| [1.0, 3.0, 2.0].iter().for_each(|g| feed(&mut s, *g, 1)));
        assert!((s.now - 2.0).abs() < 0.3, "{}", s.now);
        // O codificador que já se ajusta sozinho não estoura a internet.
        feed(&mut s, 2.0, 60);
        s.check(2.0);
        feed(&mut s, 2.0, 60);
        assert!(s.now < 1.2, "{}", s.now);
    }
}
