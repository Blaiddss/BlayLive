//! Mostra a transmissão no perfil do Discord (Rich Presence): prévia e botão para assistir.
//! Vem ligado. Conversa só com o Discord aberto neste PC, sem senha nem login: ele mesmo busca
//! a prévia pelo link da transmissão. Ao parar, desligar ou fechar o BlayLive, tudo some do perfil.
use crate::capture::{Target, Thumbnailer, THUMB};
use crate::guard::{self, Hold};
use crate::lang::tr;
use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// O BlayLive no portal do Discord (público: é só o nome e o ícone que aparecem no perfil).
const APP: &str = include_str!("../assets/discord.txt");
const ICON: &str = "https://blaiddss.github.io/BlayLive/icone.png";
/// De quanto em quanto tempo a prévia muda.
const FRESH: Duration = Duration::from_secs(60);
/// Espaço mínimo entre dois avisos (o Discord aceita 5 a cada 20 segundos).
const GAP: Duration = Duration::from_secs(5);
/// Espera até tentar de novo com o Discord fechado.
const AWAY: Duration = Duration::from_secs(10);

static ON: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);

pub fn on() -> bool {
    ON.load(SeqCst)
}

pub fn set(on: bool) {
    ON.store(on, SeqCst);
    if on && !RUNNING.swap(true, SeqCst) && !guard::spawn("discord", work) {
        RUNNING.store(false, SeqCst);
    }
}

fn work() {
    unsafe {
        use windows::Win32::System::Com::*;
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    loop {
        guard::again(&AtomicBool::new(false), watch);
        RUNNING.store(false, SeqCst);
        // Ligaram de novo bem na hora de sair.
        if !on() || RUNNING.swap(true, SeqCst) {
            return;
        }
    }
}

/// O que está no perfil agora.
struct Shown {
    code: String,
    text: String,
    at: Instant,
    photo_at: Instant,
    since: u64,
    photos: u32,
}

/// Acompanha a transmissão enquanto a opção estiver ligada.
fn watch() {
    let mut pipe: Option<Pipe> = None;
    let mut shown: Option<Shown> = None;
    let mut thumbs: Option<Thumbnailer> = None;
    let mut wait_until = Instant::now();
    while on() {
        std::thread::sleep(Duration::from_millis(500));
        let live = crate::ui::on_air().and_then(|s| {
            let st = s.status();
            Some((st.link?, s)).filter(|_| st.error.is_none())
        });
        let Some((link, s)) = live else {
            // Fechar a conexão tira tudo do perfil.
            (pipe, shown, thumbs) = (None, None, None);
            continue;
        };
        if Instant::now() < wait_until {
            continue;
        }
        let target = s.wanted.hold().source.target;
        let text = words(target, s.hub.viewers());
        if shown.take_if(|b| b.code != s.hub.code).is_some() {
            pipe = None;
        }
        let photo = shown.as_ref().is_none_or(|b| b.photo_at.elapsed() > FRESH);
        if !photo && shown.as_ref().is_some_and(|b| b.text == text || b.at.elapsed() < GAP) {
            continue;
        }
        let Some(p) = pipe.take().or_else(|| Pipe::open().ok()) else {
            wait_until = Instant::now() + AWAY; // Discord fechado
            continue;
        };
        let p = pipe.insert(p);
        let mut now = shown.take().unwrap_or_else(|| Shown {
            code: s.hub.code.clone(),
            text: String::new(),
            at: Instant::now(),
            photo_at: Instant::now(),
            since: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            photos: 0,
        });
        if photo {
            if thumbs.as_ref().is_none_or(|t| t.lost()) {
                thumbs = Thumbnailer::new().ok();
            }
            if let Some(jpg) = thumbs.as_mut().and_then(|t| t.shot(target)).and_then(|px| jpeg(&px, THUMB).ok()) {
                *s.hub.photo.hold() = Some(jpg);
                s.hub.photo_new.store(true, SeqCst);
                // Dá tempo de a prévia chegar ao servidor antes de o Discord buscar.
                std::thread::sleep(Duration::from_millis(800));
                now.photos += 1;
            }
            now.photo_at = Instant::now();
        }
        // O número no fim faz o Discord buscar a imagem nova em vez de repetir a guardada.
        let image = if now.photos > 0 { format!("{link}/previa.jpg?n={}", now.photos) } else { ICON.into() };
        let sent = p.show(&text, &image, &link, now.since);
        now.text = text;
        now.at = Instant::now();
        if sent.is_err() {
            // O Discord fechou ou reiniciou: tenta de novo daqui a pouco.
            pipe = None;
            wait_until = Instant::now() + AWAY;
            now.text.clear();
        }
        shown = Some(now);
    }
    if let Some(s) = crate::ui::on_air() {
        *s.hub.photo.hold() = None;
        s.hub.photo_new.store(true, SeqCst);
    }
}

fn watch_live() -> &'static str {
    tr("Assistir Live", "Watch Live")
}

/// As duas linhas do perfil, já em JSON. O título da janela não vai: pode ter algo pessoal.
fn words(target: Target, viewers: usize) -> String {
    let what = if matches!(target, Target::Window(_)) {
        tr("Transmitindo um aplicativo", "Streaming an app")
    } else {
        tr("Transmitindo a tela", "Streaming the screen")
    };
    let state = match viewers {
        0 => format!("▶ {}", watch_live()),
        n => format!("▶ {} · {n} {}", watch_live(), tr("assistindo", "watching")),
    };
    format!(r#""details":"{what}","state":"{state}""#)
}

/// O Discord não mostra o botão para o próprio dono do perfil, só para os outros. Por isso a
/// prévia e o texto também levam à transmissão.
fn activity(words: &str, image: &str, link: &str, since: u64, nonce: u32) -> String {
    let (hint, button) = (tr("Clique para assistir", "Click to watch"), watch_live());
    let pid = std::process::id();
    format!(
        r#"{{"cmd":"SET_ACTIVITY","nonce":"{nonce}","args":{{"pid":{pid},"activity":{{"type":0,{words},"details_url":"{link}","state_url":"{link}","timestamps":{{"start":{since}}},"assets":{{"large_image":"{image}","large_text":"{hint}","large_url":"{link}","small_image":"{ICON}","small_text":"BlayLive"}},"buttons":[{{"label":"{button}","url":"{link}"}}]}}}}}}"#
    )
}

/// A porta que o Discord deixa aberta só para os programas deste PC.
struct Pipe {
    file: File,
    nonce: u32,
}

const HELLO: u32 = 0;
const FRAME: u32 = 1;
const PING: u32 = 3;
const PONG: u32 = 4;

impl Pipe {
    fn open() -> Result<Self> {
        for i in 0..10 {
            let Ok(file) = File::options().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{i}")) else { continue };
            let mut p = Self { file, nonce: 0 };
            let hello = format!(r#"{{"v":1,"client_id":"{}"}}"#, APP.trim());
            if p.send(HELLO, hello.as_bytes()).and_then(|_| p.answer()).is_ok() {
                return Ok(p);
            }
        }
        Err(ErrorKind::NotFound.into())
    }

    fn show(&mut self, words: &str, image: &str, link: &str, since: u64) -> Result<()> {
        self.nonce += 1;
        self.send(FRAME, activity(words, image, link, since, self.nonce).as_bytes())?;
        self.answer().map(|_| ())
    }

    fn send(&mut self, kind: u32, data: &[u8]) -> Result<()> {
        // Em uma escrita só: o Discord espera o cabeçalho e o texto juntos.
        self.file.write_all(&packet(kind, data))
    }

    fn answer(&mut self) -> Result<String> {
        loop {
            let mut head = [0u8; 8];
            self.file.read_exact(&mut head)?;
            let [kind, len] = [&head[..4], &head[4..]].map(|b| u32::from_le_bytes(b.try_into().unwrap()));
            if len > 1 << 20 {
                return Err(ErrorKind::InvalidData.into());
            }
            let mut data = vec![0; len as usize];
            self.file.read_exact(&mut data)?;
            let text = String::from_utf8_lossy(&data).into_owned();
            match kind {
                PING => self.send(PONG, &data)?,
                FRAME if !text.contains(r#""evt":"ERROR""#) => return Ok(text),
                _ => return Err(Error::other(text)),
            }
        }
    }
}

fn packet(kind: u32, data: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(data.len() + 8);
    v.extend(kind.to_le_bytes());
    v.extend((data.len() as u32).to_le_bytes());
    v.extend(data);
    v
}

/// Comprime a prévia (RGBA) em JPEG com o próprio Windows.
fn jpeg(rgba: &[u8], (w, h): (u32, u32)) -> windows::core::Result<Vec<u8>> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::SHCreateMemStream;
    let bgr: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let out = SHCreateMemStream(None).ok_or_else(windows::core::Error::from_thread)?;
        let enc = wic.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        enc.Initialize(&out, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        enc.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(windows::core::Error::from_thread)?;
        frame.Initialize(None)?;
        frame.SetSize(w, h)?;
        let mut kind = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut kind)?;
        frame.WritePixels(h, w * 3, &bgr)?;
        frame.Commit()?;
        enc.Commit()?;
        let mut len = 0u64;
        out.Seek(0, STREAM_SEEK_END, Some(&mut len))?;
        out.Seek(0, STREAM_SEEK_SET, None)?;
        let (mut jpg, mut got) = (vec![0u8; len as usize], 0);
        out.Read(jpg.as_mut_ptr() as _, len as u32, Some(&mut got)).ok()?;
        jpg.truncate(got as usize);
        Ok(jpg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aviso_no_formato_do_discord() {
        let link = "https://live.blay.workers.dev/29KG9F";
        let a = activity(&words(Target::Screen(1), 3), "https://x/29KG9F/previa.jpg?n=1", link, 5, 7);
        assert_eq!(a.matches('{').count(), a.matches('}').count());
        assert!(a.contains(&format!(r#""url":"{link}""#)) && a.contains(r#""start":5"#) && a.contains(" 3 "));
        assert!(!a.contains('\n'));
        assert_eq!(packet(1, b"oi"), [1, 0, 0, 0, 2, 0, 0, 0, b'o', b'i']);
    }

    #[test]
    fn previa_vira_jpeg() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        let j = jpeg(&vec![200; 64 * 32 * 4], (64, 32)).unwrap();
        assert!(j.starts_with(&[0xff, 0xd8]) && j.ends_with(&[0xff, 0xd9]));
    }

    /// Precisa do Discord aberto: `.\build.ps1 test '--' --ignored discord_responde`.
    #[test]
    #[ignore]
    fn discord_responde() {
        println!("{:?}", Pipe::open().map(|_| ()));
        let mut p = Pipe { file: File::options().read(true).write(true).open(r"\\.\pipe\discord-ipc-0").unwrap(), nonce: 0 };
        p.send(HELLO, format!(r#"{{"v":1,"client_id":"{}"}}"#, APP.trim()).as_bytes()).unwrap();
        println!("{:?}", p.answer());
    }

    #[test]
    fn vem_desligado() {
        assert!(!on());
    }
}
