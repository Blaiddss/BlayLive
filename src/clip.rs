//! Clipes: com a opção ligada, os últimos segundos ficam sempre guardados, e o atalho salva um
//! vídeo no PC. Não depende da transmissão, da internet nem da janela aberta.
use crate::capture::{self, Source, Target};
use crate::engine::{self, Device, Quality, Shared, Wanted};
use crate::guard::{self, Hold};
use crate::keys::{self, Combo, Watch};
use crate::lang::{tr, Msg};
use crate::tape::Tape;
use crate::ui::{PRESETS, RESOLUTIONS};
use crate::{encoder, gfx, msg, popup};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// O que gravar, de um jeito que ainda vale depois de fechar e abrir tudo.
#[derive(Clone, PartialEq, Debug)]
pub enum Place {
    /// Número da tela (0 = principal).
    Screen(usize),
    /// Programa e título da janela.
    App { exe: String, title: String },
}

/// Um alto-falante ou microfone deste PC: o código dele no Windows e o nome.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Gear {
    pub id: String,
    pub name: String,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Mic {
    Off,
    /// O que estiver como padrão no Windows.
    Standard,
    Pick(Gear),
}

/// O som dos clipes. A transmissão nunca olha para isto.
#[derive(Clone, PartialEq, Debug)]
pub struct Sound {
    /// `None` = todo o som do PC ou, com uma janela escolhida, só o dela.
    pub speaker: Option<Gear>,
    pub mic: Mic,
    /// Volumes, em %.
    pub speaker_vol: u32,
    pub mic_vol: u32,
}

/// Volume máximo: o dobro do original.
pub const LOUD: u32 = 200;

impl Default for Sound {
    fn default() -> Self {
        Self { speaker: None, mic: Mic::Off, speaker_vol: 100, mic_vol: 100 }
    }
}

impl Gear {
    fn read(v: &str) -> Option<Self> {
        let (id, name) = v.split_once('|')?;
        (!id.is_empty()).then(|| Self { id: id.into(), name: name.into() })
    }

    fn line(&self) -> String {
        format!("{}|{}", self.id, self.name.replace(['\r', '\n'], " "))
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Config {
    pub on: bool,
    pub place: Place,
    /// Janela escolhida agora (o número dela só vale enquanto está aberta).
    pub target: Option<Target>,
    /// Opção de tempo: as prontas ou, na última, `secs`.
    pub time: usize,
    pub secs: u32,
    pub keys: Combo,
    pub preset: usize,
    pub res: usize,
    pub fps: u32,
    pub dir: PathBuf,
    pub sound: Sound,
    /// Aviso na tela e som ao salvar.
    pub notify: bool,
    pub device: Option<Device>,
    /// Nome da placa salva, para quando a janela ainda não abriu.
    pub saved_device: String,
    pub cursor: bool,
}

/// Tempos prontos, em segundos.
pub const TIMES: [u32; 3] = [30, 60, 300];
/// Limites do tempo personalizado.
pub const MIN: u32 = 5;
pub const MAX: u32 = 20 * 60;

impl Default for Config {
    fn default() -> Self {
        Self {
            on: false,
            place: Place::Screen(0),
            target: None,
            time: 0,
            secs: 120,
            keys: [0x77, 0], // F8
            preset: 1,
            res: 1,
            fps: 60,
            dir: folder(),
            sound: Sound::default(),
            notify: true,
            device: None,
            saved_device: String::new(),
            cursor: true,
        }
    }
}

impl Config {
    pub fn quality(&self) -> Quality {
        if let Some((_, q)) = PRESETS.get(self.preset) {
            return *q;
        }
        let (_, width, height) = RESOLUTIONS[self.res];
        Quality { width, height, fps: self.fps }
    }

    pub fn length(&self) -> u32 {
        TIMES.get(self.time).copied().unwrap_or(self.secs)
    }

    /// Lê do arquivo de configurações; o que faltar fica no padrão.
    pub fn load(text: &str) -> Self {
        let mut c = Self::default();
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            let n = v.parse::<u32>().unwrap_or(0);
            match k {
                "clipe" => c.on = n != 0,
                "clipe_onde" => {
                    c.place = match v.split_once('|') {
                        Some((exe, title)) => Place::App { exe: exe.into(), title: title.into() },
                        None => Place::Screen(n as usize),
                    }
                }
                "clipe_tempo" => c.time = (n as usize).min(TIMES.len()),
                "clipe_segundos" => c.secs = n.clamp(MIN, MAX),
                "clipe_teclas" => {
                    let k: Vec<u16> = v.split(',').filter_map(|k| k.parse().ok()).collect();
                    c.keys = keys::combo(&k).unwrap_or(c.keys);
                }
                "clipe_preset" => c.preset = (n as usize).min(PRESETS.len()),
                "clipe_res" => c.res = (n as usize).min(RESOLUTIONS.len() - 1),
                "clipe_fps" => c.fps = n.clamp(1, 120),
                "clipe_pasta" if !v.is_empty() => c.dir = v.into(),
                "clipe_saida" => c.sound.speaker = Gear::read(v),
                "clipe_mic" => c.sound.mic = if v == "padrao" { Mic::Standard } else { Gear::read(v).map_or(Mic::Off, Mic::Pick) },
                "clipe_saida_volume" => c.sound.speaker_vol = v.parse().unwrap_or(100).min(LOUD),
                "clipe_mic_volume" => c.sound.mic_vol = v.parse().unwrap_or(100).min(LOUD),
                "clipe_aviso" => c.notify = n != 0,
                "device" => c.saved_device = v.into(),
                "cursor" => c.cursor = n != 0,
                _ => {}
            }
        }
        c
    }

    pub fn lines(&self) -> String {
        let place = match &self.place {
            Place::Screen(i) => i.to_string(),
            Place::App { exe, title } => format!("{exe}|{}", title.replace(['\r', '\n'], " ")),
        };
        let mic = match &self.sound.mic {
            Mic::Off => String::new(),
            Mic::Standard => "padrao".into(),
            Mic::Pick(g) => g.line(),
        };
        let sound = format!(
            "clipe_saida={}\nclipe_mic={mic}\nclipe_saida_volume={}\nclipe_mic_volume={}\n",
            self.sound.speaker.as_ref().map(Gear::line).unwrap_or_default(), self.sound.speaker_vol, self.sound.mic_vol
        );
        format!(
            "clipe={}\nclipe_onde={place}\nclipe_tempo={}\nclipe_segundos={}\nclipe_teclas={},{}\nclipe_preset={}\nclipe_res={}\nclipe_fps={}\nclipe_pasta={}\nclipe_aviso={}\n{sound}",
            self.on as u8, self.time, self.secs, self.keys[0], self.keys[1], self.preset, self.res, self.fps, self.dir.display(), self.notify as u8
        )
    }
}

/// Vídeos\BlayLive, na pasta de vídeos da pessoa (mesmo que ela a tenha mudado de lugar).
fn folder() -> PathBuf {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Videos, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    let videos = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Videos, KF_FLAG_DEFAULT, None).ok().and_then(|p| {
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            s
        })
    };
    let home = || PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Videos");
    videos.map_or_else(home, PathBuf::from).join("BlayLive")
}

static CONFIG: LazyLock<Mutex<Config>> = LazyLock::new(Default::default);
static CHANGED: Condvar = Condvar::new();

/// A gravação em andamento, fora da janela: fechar o BlayLive para a setinha não a interrompe.
#[derive(Default)]
struct Now {
    session: Option<(Arc<Shared>, Wanted)>,
    tape: Option<Arc<Tape>>,
    source: Option<Source>,
    error: Option<Msg>,
}

static NOW: Mutex<Option<Now>> = Mutex::new(None);
/// Salvando um clipe agora.
static SAVING: AtomicBool = AtomicBool::new(false);
/// O programa está fechando.
static LEAVING: AtomicBool = AtomicBool::new(false);
/// A pessoa está escolhendo o atalho: apertar as teclas não pode salvar um clipe.
pub static PICKING: AtomicBool = AtomicBool::new(false);

/// O último resultado, para a janela mostrar.
#[derive(Clone)]
pub struct Saved {
    pub at: Instant,
    pub result: Result<PathBuf, Msg>,
}

static LAST: Mutex<Option<Saved>> = Mutex::new(None);

/// As escolhas em uso.
pub fn config() -> Config {
    CONFIG.hold().clone()
}

/// O som escolhido para os clipes.
pub fn sound() -> Sound {
    CONFIG.hold().sound.clone()
}

pub fn last() -> Option<Saved> {
    LAST.hold().clone()
}

/// Aplica as escolhas. Também começa e para a gravação.
pub fn apply(c: &Config) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if c.on {
        ONCE.call_once(|| {
            guard::spawn("clipes", || guard::again(&LEAVING, keep));
            guard::spawn("atalho", || guard::again(&LEAVING, listen));
        });
    }
    *CONFIG.hold() = c.clone();
    CHANGED.notify_all();
}

/// Espera algo mudar, no máximo por `d`.
fn nap(d: Duration) {
    let c = CONFIG.hold();
    let _ = CHANGED.wait_timeout(c, d);
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    Off,
    /// A janela escolhida está fechada.
    Waiting,
    Starting,
    Recording,
}

pub struct View {
    pub stage: Stage,
    pub source: Option<Source>,
    /// Segundos já guardados.
    pub held: f32,
    pub error: Option<Msg>,
    /// Por que o microfone não está gravando.
    pub mic: Option<Msg>,
    pub saving: bool,
}

pub fn view() -> View {
    let on = CONFIG.hold().on;
    let g = NOW.hold();
    let now = g.as_ref();
    let held = now.and_then(|n| n.tape.as_ref()).map_or(0.0, |t| t.held());
    let stage = match now.map(|n| n.session.is_some()) {
        _ if !on => Stage::Off,
        Some(true) if held > 0.0 => Stage::Recording,
        Some(false) => Stage::Waiting,
        _ => Stage::Starting,
    };
    let mic = now.and_then(|n| n.session.as_ref()).and_then(|(s, _)| s.status().mic);
    View { stage, mic, source: now.and_then(|n| n.source.clone()), held, error: now.and_then(|n| n.error.clone()), saving: SAVING.load(Relaxed) }
}

/// Acha a tela ou janela escolhida. Um jogo que fechou e abriu de novo volta sozinho.
fn find(c: &Config, current: Option<&Source>) -> Option<Source> {
    match &c.place {
        Place::Screen(i) => {
            let mut all = capture::screens();
            (!all.is_empty()).then(|| all.swap_remove(if *i < all.len() { *i } else { 0 }))
        }
        Place::App { exe, title } => {
            let wanted = c.target.or(current.map(|s| s.target));
            if let Some(s) = current.filter(|s| Some(s.target) == wanted && capture::alive(s.target)) {
                return Some(s.clone());
            }
            pick(capture::windows(), wanted, exe, title)
        }
    }
}

/// A mesma janela; se fechou, a que tem o mesmo título; senão, a única aberta do programa. Com
/// várias, melhor esperar do que gravar uma que a pessoa não escolheu.
fn pick(all: Vec<Source>, wanted: Option<Target>, exe: &str, title: &str) -> Option<Source> {
    let mut same: Vec<Source> = all.into_iter().filter(|w| w.detail.eq_ignore_ascii_case(exe)).collect();
    let i = same
        .iter()
        .position(|w| Some(w.target) == wanted)
        .or_else(|| same.iter().position(|w| w.title == title))
        .or((same.len() == 1).then_some(0))?;
    Some(same.swap_remove(i))
}

fn device(c: &Config) -> Device {
    c.device.unwrap_or_else(|| {
        if c.saved_device == "cpu" {
            return Device::Cpu;
        }
        let all: Vec<_> = gfx::adapters().into_iter().filter(|a| encoder::has_hardware(a.luid)).collect();
        all.iter().find(|a| a.name == c.saved_device).or(all.first()).map_or(Device::Cpu, |a| Device::Gpu(a.luid))
    })
}

/// Memória para a fita: uma fatia pequena do PC. O que não couber vai para o disco.
fn memory() -> usize {
    use windows::Win32::System::SystemInformation::*;
    let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let _ = unsafe { GlobalMemoryStatusEx(&mut m) };
    (m.ullTotalPhys / 24).min(m.ullAvailPhys / 4).clamp(96 << 20, 768 << 20) as usize
}

fn data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from).join("BlayLive").join("fita")
}

/// Mantém a gravação de acordo com as escolhas enquanto os clipes estiverem ligados.
fn keep() {
    unsafe {
        use windows::Win32::System::Com::*;
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut place: Option<(Place, Option<Target>)> = None;
    let mut looked: Option<Instant> = None;
    let mut source: Option<Source> = None;
    let mut card: Option<Device> = None;
    let mut retry = Instant::now();
    while !LEAVING.load(Relaxed) {
        let c = CONFIG.hold().clone();
        if !c.on {
            stop();
            (place, looked, source, card) = (None, None, None, None);
            nap(Duration::from_secs(30));
            continue;
        }
        let chosen = Some((c.place.clone(), c.target));
        if place != chosen {
            if place.is_some() {
                stop(); // o clipe não mistura a tela de antes com a de agora
            }
            (place, looked, source) = (chosen, None, None);
            retry = Instant::now();
        }
        if looked.is_none_or(|t| t.elapsed() > Duration::from_millis(1500)) {
            looked = Some(Instant::now());
            source = find(&c, source.as_ref());
        }
        if c.device.is_some() || card.is_none() {
            card = Some(device(&c));
        }

        let mut g = NOW.hold();
        let now = g.get_or_insert_default();
        now.source.clone_from(&source);
        if let Some(e) = now.session.as_ref().and_then(|(s, _)| s.status().error) {
            // Desistiu (driver, memória): mostra o motivo e tenta de novo daqui a pouco.
            now.session.take().unwrap().0.finish();
            now.error = Some(e);
            retry = Instant::now() + Duration::from_secs(8);
        }
        match &source {
            // A janela fechou: a fita fica, para ainda dar tempo de salvar o que aconteceu.
            None => {
                if let Some((s, _)) = now.session.take() {
                    s.finish();
                }
            }
            Some(s) => {
                let w = Wanted { source: s.clone(), quality: c.quality(), device: card.unwrap_or(Device::Cpu), cursor: c.cursor };
                let same = now.session.as_ref().is_some_and(|(_, o)| {
                    o.source.target == w.source.target && (o.quality, o.device, o.cursor) == (w.quality, w.device, w.cursor)
                });
                if !same && Instant::now() >= retry {
                    if let Some((s, _)) = now.session.take() {
                        s.finish();
                    }
                    let tape = Arc::new(Tape::new(c.length(), memory(), data_dir()));
                    now.session = Some((engine::record(w.clone(), tape.clone()), w));
                    now.tape = Some(tape);
                }
            }
        }
        if now.session.as_ref().is_some_and(|(s, _)| s.clock.elapsed() > Duration::from_secs(5)) {
            now.error = None;
        }
        let tape = now.tape.clone();
        drop(g);
        if let Some(t) = tape {
            t.secs.store(c.length(), Relaxed);
            t.spill();
        }
        nap(Duration::from_millis(300));
    }
}

fn stop() {
    if let Some(n) = NOW.hold().take() {
        if let Some((s, _)) = n.session {
            s.finish();
        }
    }
}

/// Fechando o programa: para tudo e espera um clipe que esteja sendo salvo.
pub fn quit() {
    LEAVING.store(true, Relaxed);
    CHANGED.notify_all();
    let began = Instant::now();
    while SAVING.load(Relaxed) && began.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(50));
    }
    stop();
}

/// Espera o atalho, por cima de qualquer jogo.
fn listen() {
    let mut watch = Watch::new();
    while !LEAVING.load(Relaxed) {
        let (on, keys) = {
            let c = CONFIG.hold();
            (c.on, c.keys)
        };
        if !on || PICKING.load(Relaxed) {
            watch = Watch::new();
            if on { std::thread::sleep(Duration::from_millis(60)) } else { nap(Duration::from_secs(30)) }
            continue;
        }
        if watch.pressed(keys) {
            save();
        }
        std::thread::sleep(Duration::from_millis(12));
    }
}

/// Salva os últimos segundos.
pub fn save() {
    if SAVING.swap(true, Relaxed) {
        return;
    }
    let ok = guard::spawn("salvar clipe", || {
        let r = guard::catch(write).unwrap_or_else(|| Err(msg!("Falha interna ao salvar.", "Internal failure while saving.")));
        SAVING.store(false, Relaxed);
        *LAST.hold() = Some(Saved { at: Instant::now(), result: r.as_ref().map(|r| r.0.clone()).map_err(Msg::clone) });
        if CONFIG.hold().notify {
            match r {
                Ok((_, secs)) => popup::show(tr("Clipe salvo", "Clip saved").into(), msg!("Últimos {secs}", "Last {secs}").to_string(), true),
                Err(e) => popup::show(tr("O clipe não foi salvo", "The clip was not saved").into(), e.to_string(), false),
            }
        }
    });
    if !ok {
        SAVING.store(false, Relaxed);
    }
}

fn write() -> Result<(PathBuf, Msg), Msg> {
    let c = CONFIG.hold().clone();
    let (tape, source) = {
        let g = NOW.hold();
        let n = g.as_ref();
        (n.and_then(|n| n.tape.clone()), n.and_then(|n| n.source.clone()))
    };
    let none = || msg!("Ainda não há nada gravado.", "Nothing recorded yet.");
    let cut = tape.and_then(|t| t.cut()).ok_or_else(none)?;
    let what = match (&c.place, source) {
        (Place::App { exe, .. }, _) => exe.trim_end_matches(".exe").to_string(),
        (_, _) => tr("Tela", "Screen").to_string(),
    };
    let fail = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::StorageFull => msg!("Acabou o espaço no disco.", "The disk is full."),
        std::io::ErrorKind::PermissionDenied => msg!("Sem permissão para salvar nessa pasta.", "No permission to save in this folder."),
        std::io::ErrorKind::NotFound => msg!("A pasta dos clipes não foi encontrada.", "The clips folder was not found."),
        _ => msg!("Não consegui salvar: {e}", "Could not save: {e}"),
    };
    std::fs::create_dir_all(&c.dir).map_err(fail)?;
    let path = free_name(&c.dir, &what);
    // Só ganha o nome final depois de pronto: nunca sobra um vídeo pela metade.
    let part = path.with_extension("salvando");
    let done = cut.write(&part).and_then(|_| std::fs::rename(&part, &path));
    if let Err(e) = done {
        let _ = std::fs::remove_file(&part);
        return Err(fail(e));
    }
    let secs = cut.secs().round().min(c.length() as f32) as u32;
    Ok((path, length(secs)))
}

/// "30 segundos", "5 minutos", "1 min 30 s".
pub fn length(secs: u32) -> Msg {
    match (secs / 60, secs % 60) {
        (0, 1) => msg!("1 segundo", "1 second"),
        (0, s) => msg!("{s} segundos", "{s} seconds"),
        (1, 0) => msg!("1 minuto", "1 minute"),
        (m, 0) => msg!("{m} minutos", "{m} minutes"),
        (m, s) => msg!("{m} min {s} s", "{m} min {s} s"),
    }
}

/// "Jogo 2026-12-28 14.03.22.mp4"
fn free_name(dir: &Path, what: &str) -> PathBuf {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let what: String = what.chars().filter(|c| !c.is_control() && !r#"\/:*?"<>|"#.contains(*c)).take(60).collect();
    let base = format!("{what} {:04}-{:02}-{:02} {:02}.{:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    (1..).map(|i| dir.join(if i == 1 { format!("{base}.mp4") } else { format!("{base} ({i}).mp4") })).find(|p| !p.exists()).unwrap()
}

/// Janela do Windows para escolher a pasta. Demora o quanto a pessoa quiser: chamar fora da tela.
pub fn ask_folder(owner: isize, now: &Path) -> Option<PathBuf> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        d.SetOptions(d.GetOptions().ok()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST).ok()?;
        let _ = d.SetTitle(&HSTRING::from(tr("Onde salvar os clipes", "Where to save the clips")));
        let near = now.ancestors().find(|p| p.is_dir());
        if let Some(Ok(i)) = near.map(|p| SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(p.as_os_str()), None)) {
            let _ = d.SetFolder(&i);
        }
        d.Show(Some(HWND(owner as _))).ok()?;
        let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

/// Abre a pasta no Explorador, já com o clipe marcado se houver um.
pub fn show_folder(dir: PathBuf, clip: Option<PathBuf>) {
    guard::spawn("abrir pasta", move || {
        let _ = std::fs::create_dir_all(&dir);
        let mut c = std::process::Command::new("explorer.exe");
        use std::os::windows::process::CommandExt;
        match clip.filter(|p| p.exists()) {
            Some(p) => c.raw_arg(format!("/select,\"{}\"", p.display())),
            None => c.arg(&dir),
        };
        let _ = c.spawn();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escolhas_voltam_iguais_do_arquivo() {
        let c = Config {
            on: true,
            place: Place::App { exe: "jogo.exe".into(), title: "Um = jogo | com tudo".into() },
            time: 3,
            secs: 95,
            keys: [0x12, 0x79],
            preset: 3,
            res: 2,
            fps: 90,
            dir: r"D:\Meus vídeos\ação".into(),
            sound: Sound { speaker: Some(Gear { id: "{0.0.0}.{a}".into(), name: "Fones | da sala".into() }), mic: Mic::Standard, speaker_vol: 0, mic_vol: 200 },
            notify: false,
            ..Default::default()
        };
        assert_eq!(Config::load(&c.lines()), c);
        assert_eq!((c.length(), c.quality().height), (95, 1440));
        // Quem vem de uma versão sem clipes, ou com o arquivo estragado, começa no padrão, desligado.
        assert_eq!(Config::load("tema=2\nclipe_teclas=1,2\nclipe_tempo=99\nclipe_pasta=\n"), Config { time: 3, ..Default::default() });
        assert!(!Config::default().on && Config::default().length() == 30);
        // O microfone só grava se a pessoa escolher um.
        assert_eq!(Config::load("clipe_mic=\nclipe_saida=|\nclipe_mic_volume=999").sound, Sound { mic_vol: LOUD, ..Default::default() });
        assert_eq!(Sound::default().mic, Mic::Off);
        let mic = Config { sound: Sound { mic: Mic::Pick(Gear { id: "x".into(), name: "Meu = microfone".into() }), ..Default::default() }, ..Default::default() };
        assert_eq!(Config::load(&mic.lines()), mic);
    }

    #[test]
    fn so_volta_a_gravar_a_janela_certa() {
        let win = |id, title: &str, exe: &str| Source { target: Target::Window(id), title: title.into(), detail: exe.into(), pid: 1, minimized: false };
        let id = |s: Option<Source>| s.map(|s| s.target);
        let two = || vec![win(1, "Banco", "navegador.exe"), win(2, "Vídeo", "navegador.exe"), win(3, "Jogo", "jogo.exe")];
        let gone = Some(Target::Window(9));
        assert_eq!(id(pick(two(), Some(Target::Window(1)), "navegador.exe", "Vídeo")), Some(Target::Window(1)));
        assert_eq!(id(pick(two(), gone, "Navegador.exe", "Vídeo")), Some(Target::Window(2)));
        assert_eq!(id(pick(two(), gone, "jogo.exe", "Fase 2")), Some(Target::Window(3)));
        // Duas janelas do mesmo programa e nenhuma é a escolhida: não grava nenhuma.
        assert_eq!(id(pick(two(), gone, "navegador.exe", "Outra")), None);
        assert_eq!(id(pick(two(), Some(Target::Window(3)), "outro.exe", "Jogo")), None);
    }

    #[test]
    fn nomes_e_tempos() {
        assert_eq!(length(30), msg!("30 segundos", "30 seconds"));
        assert_eq!(length(60), msg!("1 minuto", "1 minute"));
        assert_eq!(length(300), msg!("5 minutos", "5 minutes"));
        assert_eq!(length(90), msg!("1 min 30 s", "1 min 30 s"));
        let p = free_name(Path::new("C:\\x"), "a/b:c");
        let n = p.file_name().unwrap().to_str().unwrap();
        assert!(n.starts_with("abc 20") && n.ends_with(".mp4"), "{n}");
    }
}
