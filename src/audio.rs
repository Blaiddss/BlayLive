//! Captura de som por processo (Windows 11), sem nunca tocar no Discord.
use crate::capture;
use crate::encoder::Aac;
use crate::engine::Shared;
use crate::mp4;
use crate::procs::{self, Tap, Tree};
use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use windows::core::{implement, Interface, Ref, Result, IUnknown, HRESULT};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VT_BLOB;

const RATE: u64 = 48_000;
/// Atraso total da captura + codificador, descontado para casar com a imagem.
const LATENCY: u64 = 2_880; // 60 ms

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Done(mpsc::Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl {
    fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

struct Stream {
    tap: Tap,
    client: IAudioClient,
    capture: IAudioCaptureClient,
    fifo: VecDeque<[f32; 2]>,
    /// Espera juntar um pouco de som antes de tocar, para não picotar.
    filling: bool,
}

impl Stream {
    fn open(tap: Tap) -> Result<Self> {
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
            let client: IAudioClient = unk
                .ok_or_else(|| windows::core::Error::from_hresult(HRESULT(0x80004005u32 as i32)))?
                .cast()?;
            let fmt = WAVEFORMATEX {
                wFormatTag: 3, // float
                nChannels: 2,
                nSamplesPerSec: RATE as u32,
                nAvgBytesPerSec: RATE as u32 * 8,
                nBlockAlign: 8,
                wBitsPerSample: 32,
                cbSize: 0,
            };
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
                2_000_000,
                0,
                &fmt,
                None,
            )?;
            let capture = client.GetService()?;
            client.Start()?;
            Ok(Self {
                tap,
                client,
                capture,
                fifo: VecDeque::new(),
                filling: true,
            })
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
            self.fifo.drain(..self.fifo.len() - 1_920);
        }
        Ok(())
    }

    fn mix(&mut self, out: &mut [[f32; 2]]) {
        if self.filling && self.fifo.len() < 1_440 {
            return;
        }
        self.filling = false;
        for o in out {
            match self.fifo.pop_front() {
                Some(s) => {
                    o[0] += s[0];
                    o[1] += s[1];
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

/// Processos com som aberto em qualquer saída de áudio ativa.
fn sessions() -> Vec<u32> {
    let run = || -> Result<Vec<u32>> {
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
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

/// Thread de áudio: mistura as fontes, codifica em AAC e manda para quem assiste.
pub fn run(sh: Arc<Shared>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut aac = match Aac::new() {
        Ok(a) => a,
        Err(e) => {
            sh.notice(format!("Sem áudio: o codificador AAC falhou ({e})"));
            return;
        }
    };
    let me = std::process::id();
    let mut streams: Vec<Stream> = Vec::new();
    let mut checked: Option<(Instant, u64)> = None;
    let mut warned = false;
    let mut told = false;
    let mut sent = 0u64; // amostras já misturadas desde o início da transmissão
    let mut base = 0u64; // instante (em amostras) do primeiro quadro AAC desta sequência
    let mut frames = 0u64;
    let mut idle = true;
    let mut seq = 0u32;
    let mut pending: Vec<Vec<u8>> = Vec::new();

    while !sh.stop.load(Relaxed) {
        let now = sh.clock.elapsed().as_micros() as u64 * RATE / 1_000_000;
        if sh.hub.viewers() == 0 {
            streams.clear();
            checked = None;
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

        // Reavalia uma vez por segundo (o Discord pode abrir, fechar ou reiniciar no meio)
        // e na hora em que o usuário troca de tela/aplicativo.
        let version = sh.version.load(Relaxed);
        if checked.is_none_or(|(t, v)| v != version || t.elapsed() > Duration::from_secs(1)) {
            checked = Some((Instant::now(), version));
            let app = sh.wanted.lock().unwrap().source.app_pid();
            capture::windows(); // atualiza em quais navegadores o Discord está aberto
            let tree = Tree::snapshot();
            let plan = procs::plan(&tree, app, &sessions(), me);
            let muted = match app {
                Some(pid) => procs::has_discord_tab(pid),
                None => !tree.1.is_empty(),
            };
            if muted && !told {
                sh.notice("O Discord está aberto no navegador, então o navegador fica sem som na transmissão.");
            }
            told = muted;
            streams.retain(|s| plan.contains(&s.tap));
            for tap in plan {
                if !streams.iter().any(|s| s.tap == tap) {
                    match Stream::open(tap) {
                        Ok(s) => streams.push(s),
                        Err(e) if !warned => {
                            warned = true;
                            sh.notice(format!("Não consegui capturar o som ({e})"));
                        }
                        Err(_) => {}
                    }
                }
            }
        }

        streams.retain_mut(|s| s.poll().is_ok());
        while sent + 1024 <= now {
            let mut mixbuf = [[0f32; 2]; 1024];
            for s in &mut streams {
                s.mix(&mut mixbuf);
            }
            sent += 1024;
            let pcm: Vec<i16> = mixbuf
                .iter()
                .flatten()
                .map(|v| (v.clamp(-1.0, 1.0) * 32767.0) as i16)
                .collect();
            let _ = aac.encode(&pcm, &mut pending);
            if pending.len() >= 2 {
                let samples: Vec<_> = pending.iter().map(|d| (&d[..], 1024, true)).collect();
                seq += 1;
                let time = (base + frames * 1024).saturating_sub(LATENCY);
                sh.hub.send_audio(mp4::fragment(seq, time, &samples));
                frames += pending.len() as u64;
                pending.clear();
            }
        }
        std::thread::sleep(Duration::from_millis(10));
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

    fn record(app: Option<u32>) -> Vec<[f32; 2]> {
        let plan = procs::plan(&Tree::snapshot(), app, &sessions(), std::process::id());
        let mut s: Vec<Stream> = plan.into_iter().map(|t| Stream::open(t).unwrap()).collect();
        let mut out = vec![[0.0; 2]; 24_000];
        let mut at = 0;
        let start = Instant::now();
        while at < out.len() && start.elapsed() < Duration::from_secs(4) {
            std::thread::sleep(Duration::from_millis(10));
            let n = (out.len() - at).min(480);
            for x in &mut s {
                x.poll().unwrap();
                x.mix(&mut out[at..at + n]);
            }
            at += n;
        }
        out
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
        let mut kids: Vec<_> = [("jogo.exe", "440"), ("musica.exe", "1000"), ("Discord.exe", "2500")]
            .iter()
            .map(|(name, hz)| {
                let exe = dir.join(name);
                std::fs::copy(tom, &exe).unwrap();
                Command::new(exe).args([hz, "9"]).spawn().unwrap()
            })
            .collect();
        std::thread::sleep(Duration::from_millis(1200));
        let app = record(Some(kids[0].id()));
        let pc = record(None);
        let discord = record(Some(kids[2].id()));
        for k in &mut kids {
            let _ = k.kill();
            let _ = k.wait();
        }
        let show = |p: &[[f32; 2]]| [level(p, 440.0), level(p, 1000.0), level(p, 2500.0)];
        let (app, pc, discord) = (show(&app), show(&pc), show(&discord));
        println!("[jogo, música, discord]\napp:     {app:?}\npc:      {pc:?}\ndiscord: {discord:?}");
        let (on, off) = (0.004, 0.0004);
        assert!(app[0] > on && app[1] < off && app[2] < off, "aplicativo: {app:?}");
        assert!(pc[0] > on && pc[1] > on && pc[2] < off, "PC inteiro: {pc:?}");
        assert!(discord.iter().all(|v| *v < off), "Discord: {discord:?}");
    }
}