//! Captura de som por processo (Windows 10 versão 2004 em diante), sem nunca tocar no Discord.
use crate::clip::{self, Gear, Mic};
use crate::encoder::Aac;
use crate::engine::Shared;
use crate::guard::{self, Hold};
use crate::mp4;
use crate::procs::{self, Tap, Tree};
use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{implement, Interface, Ref, Result, IUnknown, GUID, HRESULT, HSTRING};
use windows::Win32::Foundation::{E_ACCESSDENIED, PROPERTYKEY};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
use windows::Win32::System::Variant::{VT_BLOB, VT_LPWSTR};

const RATE: u64 = 48_000;
/// Atraso total da captura + codificador, descontado para casar com a imagem.
const LATENCY: u64 = 3_360; // 70 ms
/// Som que se junta antes de tocar uma fonte: um quadro AAC (1024) e mais duas entregas do Windows.
const CUSHION: usize = 1_920;
/// Este Windows não sabe gravar "tudo menos um programa": grava cada um e junta.
static NO_EXCLUDE: AtomicBool = AtomicBool::new(false);

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Done(mpsc::Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl {
    fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

/// De onde vem uma parte do som. `Speaker` e `Mic` só existem nos clipes.
#[derive(Clone, PartialEq, Debug)]
enum Feed {
    App(Tap),
    /// Tudo o que toca em um alto-falante.
    Speaker(Arc<str>),
    Mic(Arc<str>),
}

/// O que gravar agora e o volume de cada lado: o PC e o microfone.
#[derive(Clone, PartialEq, Debug)]
struct Plan {
    feeds: Vec<Feed>,
    gain: [f32; 2],
}

struct Stream {
    feed: Feed,
    client: IAudioClient,
    capture: IAudioCaptureClient,
    fifo: VecDeque<[f32; 2]>,
    /// Espera juntar um pouco de som antes de tocar, para não picotar.
    filling: bool,
}

impl Stream {
    fn open(feed: Feed) -> Result<Self> {
        let convert = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM;
        let better = convert | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        let (client, flags) = match &feed {
            Feed::App(tap) => (Self::app(*tap)?, AUDCLNT_STREAMFLAGS_LOOPBACK | convert),
            Feed::Speaker(id) => (unsafe { device(id)?.Activate(CLSCTX_ALL, None)? }, AUDCLNT_STREAMFLAGS_LOOPBACK | better),
            Feed::Mic(id) => (unsafe { device(id)?.Activate(CLSCTX_ALL, None)? }, better),
        };
        let fmt = WAVEFORMATEX {
            wFormatTag: 3, // float
            nChannels: 2,
            nSamplesPerSec: RATE as u32,
            nAvgBytesPerSec: RATE as u32 * 8,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        unsafe {
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &fmt, None)?;
            let capture = client.GetService()?;
            client.Start()?;
            Ok(Self { feed, client, capture, fifo: VecDeque::new(), filling: true })
        }
    }

    /// O som de um programa, ou de tudo menos um.
    fn app(tap: Tap) -> Result<IAudioClient> {
        unsafe {
            let (pid, mode) = match tap {
                Tap::Only(p) => (p, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE),
                Tap::AllExcept(p) => (p, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE),
            };
            let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
                ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
                Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                    ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                        TargetProcessId: pid,
                        ProcessLoopbackMode: mode,
                    },
                },
            };
            // ManuallyDrop: o PROPVARIANT aponta para a pilha e não pode ser liberado.
            let prop = ManuallyDrop::new(PROPVARIANT {
                Anonymous: PROPVARIANT_0 {
                    Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                        vt: VT_BLOB,
                        wReserved1: 0,
                        wReserved2: 0,
                        wReserved3: 0,
                        Anonymous: PROPVARIANT_0_0_0 {
                            blob: BLOB {
                                cbSize: std::mem::size_of_val(&params) as u32,
                                pBlobData: &mut params as *mut _ as *mut u8,
                            },
                        },
                    }),
                },
            });
            let (tx, rx) = mpsc::channel();
            let handler: IActivateAudioInterfaceCompletionHandler = Done(tx).into();
            let op = ActivateAudioInterfaceAsync(
                VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                &IAudioClient::IID,
                Some(&*prop),
                &handler,
            )?;
            if rx.recv_timeout(Duration::from_secs(3)).is_err() {
                // O Windows ainda pode ler `params`; melhor vazar do que corromper memória.
                return Err(windows::core::Error::from_hresult(HRESULT(0x800705B4u32 as i32)));
            }
            let mut hr = HRESULT(0);
            let mut unk: Option<IUnknown> = None;
            op.GetActivateResult(&mut hr, &mut unk)?;
            hr.ok()?;
            unk.ok_or_else(|| windows::core::Error::from_hresult(HRESULT(0x80004005u32 as i32)))?.cast()
        }
    }

    fn poll(&mut self) -> Result<()> {
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut p, mut n, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                self.capture.GetBuffer(&mut p, &mut n, &mut flags, None, None)?;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || p.is_null() {
                    self.fifo.extend((0..n).map(|_| [0.0; 2]));
                } else {
                    self.fifo
                        .extend(std::slice::from_raw_parts(p as *const [f32; 2], n as usize));
                }
                self.capture.ReleaseBuffer(n)?;
            }
        }
        // Se acumular mais de 150 ms, descarta o excesso para o som não ficar atrasado.
        if self.fifo.len() > 7_200 {
            self.fifo.drain(..self.fifo.len() - CUSHION);
        }
        Ok(())
    }

    /// Soma este som em `out`, com o volume indo de `from` a `to` para a troca não estalar.
    fn mix(&mut self, out: &mut [[f32; 2]], from: f32, to: f32) {
        if self.filling && self.fifo.len() < CUSHION {
            return;
        }
        self.filling = false;
        // Microfone de um lado só (placa de som, fone antigo) tem que sair nos dois ouvidos.
        let voice = matches!(self.feed, Feed::Mic(_));
        let n = out.len() as f32;
        for (i, o) in out.iter_mut().enumerate() {
            match self.fifo.pop_front() {
                Some(mut s) => {
                    if voice {
                        s = [(s[0] + s[1]) / 2.0; 2];
                    }
                    let k = from + (to - from) * i as f32 / n;
                    o[0] += s[0] * k;
                    o[1] += s[1] * k;
                }
                None => {
                    self.filling = true;
                    break;
                }
            }
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn device(id: &str) -> Result<IMMDevice> {
    unsafe { enumerator()?.GetDevice(&HSTRING::from(id)) }
}

fn code(d: &IMMDevice) -> Result<String> {
    unsafe {
        let p = d.GetId()?;
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        Ok(s)
    }
}

/// Está ligado no PC agora?
fn plugged(id: &str) -> bool {
    device(id).and_then(|d| unsafe { d.GetState() }).is_ok_and(|s| s == DEVICE_STATE_ACTIVE)
}

fn standard_mic() -> Option<String> {
    unsafe { enumerator().ok()?.GetDefaultAudioEndpoint(eCapture, eConsole).ok().and_then(|d| code(&d).ok()) }
}

/// Alto-falantes e microfones ligados agora, para a pessoa escolher.
pub fn gear() -> [Vec<Gear>; 2] {
    const NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
    let list = |flow| -> Result<Vec<Gear>> {
        unsafe {
            let all = enumerator()?.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
            let one = |i| -> Result<Gear> {
                let d = all.Item(i)?;
                let v = d.OpenPropertyStore(STGM_READ)?.GetValue(&NAME)?;
                let text = v.Anonymous.Anonymous.Anonymous.pwszVal;
                let name = if v.Anonymous.Anonymous.vt == VT_LPWSTR && !text.is_null() { text.to_string().unwrap_or_default() } else { String::new() };
                Ok(Gear { id: code(&d)?, name })
            };
            Ok((0..all.GetCount()?).filter_map(|i| one(i).ok()).filter(|g| !g.name.is_empty()).collect())
        }
    };
    [eRender, eCapture].map(|f| list(f).unwrap_or_default())
}

/// Troca o som do PC pelo que a pessoa escolheu para os clipes e junta o microfone. O segundo valor
/// avisa que o microfone escolhido não está ligado no PC.
fn choose(s: &clip::Sound, pc: impl FnOnce() -> Vec<Tap>, plugged: impl Fn(&str) -> bool, standard: impl Fn() -> Option<String>) -> (Plan, bool) {
    let mut feeds = match &s.speaker {
        _ if s.speaker_vol == 0 => vec![],
        // Fone desligado: o som passa a sair por outro lugar, e o clipe não pode ficar mudo.
        Some(g) if plugged(&g.id) => vec![Feed::Speaker(g.id.as_str().into())],
        _ => pc().into_iter().map(Feed::App).collect(),
    };
    let mic = match &s.mic {
        Mic::Off => None,
        Mic::Standard => Some(standard()),
        // Nunca troca por outro microfone sozinho.
        Mic::Pick(g) => Some(plugged(&g.id).then(|| g.id.clone())),
    };
    if s.mic_vol > 0 {
        feeds.extend(mic.iter().flatten().map(|id| Feed::Mic(id.as_str().into())));
    }
    (Plan { feeds, gain: [s.speaker_vol, s.mic_vol].map(|v| v as f32 / 100.0) }, mic == Some(None))
}

/// Segura os picos quando dois sons se somam, em vez de cortar (cortar chia).
fn tame(v: f32) -> f32 {
    const KNEE: f32 = 0.8;
    let a = v.abs();
    if a <= KNEE { v } else { v.signum() * (KNEE + (1.0 - KNEE) * ((a - KNEE) / (1.0 - KNEE)).tanh()) }
}

/// Processos com som aberto em qualquer saída de áudio ativa.
fn sessions() -> Vec<u32> {
    let run = || -> Result<Vec<u32>> {
        unsafe {
            let en = enumerator()?;
            let devs = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            let mut v = Vec::new();
            for i in 0..devs.GetCount()? {
                let Ok(m) = devs
                    .Item(i)
                    .and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None))
                else {
                    continue;
                };
                let list = m.GetSessionEnumerator()?;
                for j in 0..list.GetCount()? {
                    if let Ok(c) = list
                        .GetSession(j)
                        .and_then(|s| s.cast::<IAudioSessionControl2>())
                    {
                        // Com S_FALSE/AUDCLNT_S_NO_SINGLE_PROCESS o PID ainda vem válido.
                        if let Ok(p) = c.GetProcessId() {
                            v.push(p);
                        }
                    }
                }
            }
            v.sort_unstable();
            v.dedup();
            Ok(v)
        }
    };
    run().unwrap_or_default()
}

/// Decide o que gravar, fora da thread de áudio: olhar os programas abertos demora e faria o som
/// picotar. Repete uma vez por segundo (o Discord pode abrir, fechar ou reiniciar no meio) e na
/// hora em que o usuário troca de tela/aplicativo.
fn watch(sh: &Shared, wanted: &Mutex<Option<Plan>>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let me = std::process::id();
    let mut checked: Option<(Instant, u64)> = None;
    let mut chosen = None;
    while !sh.stop.load(Relaxed) {
        if !sh.watched() {
            checked = None;
            *wanted.hold() = None;
        } else {
            let version = sh.version.load(Relaxed);
            // Só a gravação dos clipes conhece o microfone; a transmissão nunca passa por aqui.
            let sound = sh.tape.as_ref().map(|_| clip::sound());
            if sound != chosen {
                chosen = sound;
                checked = None;
            }
            if checked.is_none_or(|(t, v)| v != version || t.elapsed() > Duration::from_secs(1)) {
                checked = Some((Instant::now(), version));
                let app = sh.wanted.hold().source.app_pid();
                let pc = || procs::plan(&Tree::snapshot(), app, &sessions(), me, !NO_EXCLUDE.load(Relaxed), sh.tape.is_some());
                let plan = match &chosen {
                    None => Plan { feeds: pc().into_iter().map(Feed::App).collect(), gain: [1.0; 2] },
                    Some(s) => {
                        let (plan, lost) = choose(s, pc, plugged, standard_mic);
                        if lost {
                            sh.status.hold().mic = Some(crate::msg!("Desconectado: a sua voz não está sendo gravada", "Disconnected: your voice is not being recorded"));
                        } else if s.mic == Mic::Off {
                            sh.status.hold().mic = None;
                        }
                        plan
                    }
                };
                *wanted.hold() = Some(plan);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Thread de áudio: mistura as fontes, codifica em AAC e manda para quem assiste.
pub fn run(sh: Arc<Shared>) {
    let wanted = Mutex::new(None);
    std::thread::scope(|s| {
        s.spawn(|| guard::again(&sh.stop, || watch(&sh, &wanted)));
        guard::again(&sh.stop, || record(&sh, &wanted));
    });
}

fn record(sh: &Shared, wanted: &Mutex<Option<Plan>>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        // Passa na frente quando o PC está ocupado (quase não usa processador).
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
    }
    let mut aac = match Aac::new() {
        Ok(a) => a,
        Err(e) => {
            sh.notice(crate::msg!("Sem áudio: o codificador AAC falhou ({e})", "No sound: the AAC encoder failed ({e})"));
            return;
        }
    };
    let mut streams: Vec<Stream> = Vec::new();
    let mut opened: Option<(Instant, Vec<Feed>)> = None;
    let mut gain = [1.0f32; 2];
    let mut warned = false;
    let mut sent = 0u64; // amostras já misturadas desde o início da transmissão
    let mut base = 0u64; // instante (em amostras) do primeiro quadro AAC desta sequência
    let mut frames = 0u64;
    let mut idle = true;
    let mut seq = 0u32;
    let mut pending: Vec<Vec<u8>> = Vec::new();

    while !sh.stop.load(Relaxed) {
        guard::drill("som");
        let now = sh.clock.elapsed().as_micros() as u64 * RATE / 1_000_000;
        if !sh.watched() {
            streams.clear();
            opened = None;
            idle = true;
            std::thread::sleep(Duration::from_millis(60));
            continue;
        }
        if idle {
            idle = false;
            sent = now;
            base = now;
            frames = 0;
            pending.clear();
        }

        let mut goal = gain;
        if let Some(Plan { feeds: plan, gain }) = wanted.hold().clone() {
            goal = gain;
            streams.retain(|s| plan.contains(&s.feed));
            // Fonte que não abriu: tenta de novo só depois de um segundo.
            if streams.len() < plan.len() && opened.as_ref().is_none_or(|(t, p)| *p != plan || t.elapsed() > Duration::from_secs(1)) {
                for feed in &plan {
                    if !streams.iter().any(|s| s.feed == *feed) {
                        let r = Stream::open(feed.clone());
                        if matches!(feed, Feed::Mic(_)) {
                            sh.status.hold().mic = r.as_ref().err().map(|e| match e.code() {
                                E_ACCESSDENIED => crate::msg!("O Windows bloqueou o microfone. Libere em Privacidade", "Windows blocked the microphone. Allow it in Privacy"),
                                _ => crate::msg!("O microfone não abriu ({e})", "The microphone did not open ({e})"),
                            });
                        }
                        match r {
                            Ok(s) => streams.push(s),
                            Err(_) if matches!(feed, Feed::Mic(_)) => {}
                            Err(_) if matches!(feed, Feed::App(Tap::AllExcept(_))) && !NO_EXCLUDE.swap(true, Relaxed) => {
                                guard::note("este Windows não grava tudo menos um programa; juntando um por um");
                            }
                            Err(e) if !warned => {
                                warned = true;
                                sh.notice(crate::msg!("Não consegui capturar o som ({e})", "Could not capture the sound ({e})"));
                            }
                            Err(_) => {}
                        }
                    }
                }
                opened = Some((Instant::now(), plan));
            }
        }
        streams.retain_mut(|s| s.poll().is_ok());
        while sent + 1024 <= now {
            let mut mixbuf = [[0f32; 2]; 1024];
            for s in &mut streams {
                let i = matches!(s.feed, Feed::Mic(_)) as usize;
                s.mix(&mut mixbuf, gain[i], goal[i]);
            }
            gain = goal;
            // Um som só, no volume original, passa intacto.
            if goal[0] > 1.0 || streams.iter().any(|s| matches!(s.feed, Feed::Mic(_))) {
                mixbuf.iter_mut().flatten().for_each(|v| *v = tame(*v));
            }
            sent += 1024;
            let pcm: Vec<i16> = mixbuf
                .iter()
                .flatten()
                .map(|v| (v.clamp(-1.0, 1.0) * 32767.0) as i16)
                .collect();
            let _ = aac.encode(&pcm, &mut pending);
            if let Some(t) = &sh.tape {
                for d in pending.drain(..) {
                    t.sound(d, (base + frames * 1024).saturating_sub(LATENCY));
                    frames += 1;
                }
            }
            if !pending.is_empty() {
                let samples: Vec<_> = pending.iter().map(|d| (&d[..], 1024, true)).collect();
                seq += 1;
                let time = (base + frames * 1024).saturating_sub(LATENCY);
                sh.hub.send_audio(mp4::fragment(seq, time, &samples));
                frames += pending.len() as u64;
                pending.clear();
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// Força do tom `hz` no som gravado.
    fn level(pcm: &[[f32; 2]], hz: f32) -> f32 {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, s) in pcm.iter().enumerate() {
            let a = i as f64 * hz as f64 * std::f64::consts::TAU / RATE as f64;
            re += s[0] as f64 * a.cos();
            im += s[0] as f64 * a.sin();
        }
        ((re * re + im * im).sqrt() / pcm.len().max(1) as f64 * 2.0) as f32
    }

    fn listen(me: u32, app: Option<u32>, exclude: bool, discord: bool) -> Vec<[f32; 2]> {
        let plan = procs::plan(&Tree::snapshot(), app, &sessions(), me, exclude, discord);
        let mut s: Vec<Stream> = plan.into_iter().map(|t| Stream::open(Feed::App(t)).unwrap()).collect();
        let mut out = vec![[0.0; 2]; 24_000];
        let mut at = 0;
        let start = Instant::now();
        while at < out.len() && start.elapsed() < Duration::from_secs(4) {
            std::thread::sleep(Duration::from_millis(10));
            let n = (out.len() - at).min(480);
            for x in &mut s {
                x.poll().unwrap();
                x.mix(&mut out[at..at + n], 1.0, 1.0);
            }
            at += n;
        }
        out
    }

    #[test]
    fn som_do_clipe_segue_as_escolhas() {
        let g = |id: &str| Gear { id: id.into(), name: id.into() };
        let pc = || vec![Tap::AllExcept(7)];
        let all = Feed::App(Tap::AllExcept(7));
        let mic = |id: &str| Feed::Mic(id.into());
        let on = |id: &str| id != "fora";
        let std = || Some("padrão".to_string());
        let base = clip::Sound::default();
        // Sem escolher nada, é o som de sempre, e nenhum microfone.
        assert_eq!(choose(&base, pc, on, std), (Plan { feeds: vec![all.clone()], gain: [1.0; 2] }, false));
        let s = clip::Sound { speaker: Some(g("fone")), mic: Mic::Standard, speaker_vol: 50, mic_vol: 200 };
        assert_eq!(choose(&s, pc, on, std), (Plan { feeds: vec![Feed::Speaker("fone".into()), mic("padrão")], gain: [0.5, 2.0] }, false));
        // Desligados do PC: o som volta a ser o de tudo; o microfone espera, sem abrir outro.
        let s = clip::Sound { speaker: Some(g("fora")), mic: Mic::Pick(g("fora")), ..base.clone() };
        assert_eq!(choose(&s, pc, on, std), (Plan { feeds: vec![all], gain: [1.0; 2] }, true));
        // No zero, nem abre.
        let s = clip::Sound { mic: Mic::Pick(g("mesa")), speaker_vol: 0, mic_vol: 0, ..base.clone() };
        assert_eq!(choose(&s, pc, on, std), (Plan { feeds: vec![], gain: [0.0; 2] }, false));
        assert!(choose(&clip::Sound { mic: Mic::Standard, ..base }, pc, on, || None).1);
    }

    #[test]
    fn soma_alta_nao_passa_do_limite() {
        assert_eq!([tame(0.0), tame(0.5), tame(-0.8)], [0.0, 0.5, -0.8]);
        assert!(tame(4.0) <= 1.0 && tame(-4.0) >= -1.0 && tame(1.0) > tame(0.9));
    }

    /// Som de verdade, com três programas tocando ao mesmo tempo:
    /// `.\build.ps1 test '--' --ignored` (toca tons baixinhos por alguns segundos).
    #[test]
    #[ignore]
    fn separa_o_som_de_cada_programa() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let tom = std::path::Path::new("tools/tom/target/release/tom.exe");
        let dir = std::env::temp_dir().join("blaylive-teste");
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["jogo.exe", "musica.exe", "Discord.exe", "brave.exe"] {
            std::fs::copy(tom, dir.join(name)).unwrap();
        }
        // O Discord de mentira também abre um "navegador", como ao clicar em um link nele.
        let mut kids: Vec<_> = [&["jogo.exe", "440", "12"][..], &["musica.exe", "1000", "12"], &["Discord.exe", "2500", "12", "brave.exe", "1700"]]
            .iter()
            .map(|a| Command::new(dir.join(a[0])).current_dir(&dir).args(&a[1..]).spawn().unwrap())
            .collect();
        // Quem toca não pode ser filho do "BlayLive": o som dos filhos dele fica de fora.
        let mut blay = Command::new("cmd").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        let me = blay.id();
        std::thread::sleep(Duration::from_millis(1200));
        let app = listen(me, Some(kids[0].id()), true, false);
        let pc = listen(me, None, true, false);
        let each = listen(me, None, false, false);
        let discord = listen(me, Some(kids[2].id()), true, false);
        let clip = [listen(me, Some(kids[0].id()), true, true), listen(me, None, true, true), listen(me, None, false, true)];
        for k in &mut kids {
            let _ = k.kill();
            let _ = k.wait();
        }
        let show = |p: &[[f32; 2]]| [level(p, 440.0), level(p, 1000.0), level(p, 2500.0), level(p, 1700.0)];
        let (app, pc, each, discord) = (show(&app), show(&pc), show(&each), show(&discord));
        println!("[jogo, música, discord, navegador aberto pelo discord]\napp:     {app:?}\npc:      {pc:?}\num a um: {each:?}\ndiscord: {discord:?}");
        let (on, off) = (0.004, 0.0004);
        assert!(app[0] > on && app[1..].iter().all(|v| *v < off), "aplicativo: {app:?}");
        for pc in [pc, each] {
            assert!(pc[0] > on && pc[1] > on && pc[2] < off && pc[3] > on, "PC inteiro: {pc:?}");
        }
        assert!(discord.iter().all(|v| *v < off), "Discord: {discord:?}");
        let clip = clip.map(|c| show(&c));
        println!("clipe:   {clip:?}");
        assert!(clip.iter().all(|c| c[0] > on && c[2] > on), "clipe com Discord: {clip:?}");
        assert!(clip[0][1] < off && clip[1][1] > on && clip[2][1] > on, "clipe com Discord: {clip:?}");

        // Discord que toca o som por um programa interno, dois níveis abaixo.
        std::fs::copy(std::env::var("ComSpec").unwrap(), dir.join("Dorion.exe")).unwrap();
        let web = dir.join("msedgewebview2.exe");
        std::fs::copy(tom, &web).unwrap();
        let mut deep = Command::new(dir.join("Dorion.exe")).arg("/c").arg(&web).args(["3100", "9"]).arg(&web).arg("3700").spawn().unwrap();
        std::thread::sleep(Duration::from_millis(1200));
        let deep_pid = deep.id();
        let show = |p: Vec<[f32; 2]>| [level(&p, 3100.0), level(&p, 3700.0)];
        let live = [listen(me, None, true, false), listen(me, None, false, false), listen(me, Some(deep_pid), true, false)].map(show);
        let clip = [listen(me, None, true, true), listen(me, None, false, true), listen(me, Some(deep_pid), true, true)].map(show);
        let _ = deep.wait();
        let _ = blay.kill();
        let _ = blay.wait();
        println!("por dentro, live: {live:?}\npor dentro, clipe: {clip:?}");
        assert!(live.iter().flatten().all(|v| *v < off), "Discord por dentro na live: {live:?}");
        assert!(clip.iter().flatten().all(|v| *v > on), "Discord por dentro no clipe: {clip:?}");
    }
}