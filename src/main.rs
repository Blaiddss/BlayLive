//! BlayLive: transmite a tela ou um aplicativo por um link curto.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod capture;
mod clip;
mod discord;
mod encoder;
mod engine;
mod gfx;
mod h264;
mod guard;
mod keys;
mod lang;
mod moq;
mod mp4;
mod news;
mod popup;
mod procs;
mod server;
mod tape;
mod tray;
mod net;
mod relay;
mod ui;
mod update;
mod hdr;
mod win10;

use engine::{Device, Quality, Wanted};
use std::time::Duration;

fn main() {
    guard::install();
    lang::from_windows();
    if !supported() {
        alert(lang::tr(
            "O BlayLive funciona no Windows 11 e no Windows 10 versão 2004 ou mais nova.\n\nNo Windows 10, abra Configurações > Atualização e Segurança > Windows Update para atualizar.",
            "BlayLive works on Windows 11 and on Windows 10 version 2004 or newer.\n\nOn Windows 10, open Settings > Update & Security > Windows Update to update.",
        ));
        return;
    }
    unsafe {
        use windows::Win32::Media::MediaFoundation::*;
        use windows::Win32::UI::HiDpi::*;
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
    }
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--teste") {
        headless(&args);
    } else if let Err(e) = ui::run() {
        alert(msg!("Não consegui abrir a janela do BlayLive: {e}", "Could not open the BlayLive window: {e}").text());
    }
}

/// 19041 = Windows 10 versão 2004, o primeiro que separa o som por programa.
fn supported() -> bool {
    use windows::Wdk::System::SystemServices::RtlGetVersion;
    let mut v = windows::Win32::System::SystemInformation::OSVERSIONINFOW {
        dwOSVersionInfoSize: 276,
        ..Default::default()
    };
    unsafe { RtlGetVersion(&mut v).is_ok() && v.dwMajorVersion >= 10 && v.dwBuildNumber >= 19041 }
}

fn alert(text: &str) {
    use windows::core::{HSTRING, w};
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("BlayLive"), MB_ICONWARNING);
    }
}
/// Modo de diagnóstico, sem janela:
/// `BlayLive --teste [janela=<trecho do título>] [q=1920x1080x60] [cpu] [local] [vendo] [seg=60] [log=<arquivo>]`
fn headless(args: &[String]) {
    unsafe {
        use windows::Win32::System::Com::*;
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let get = |k: &str| args.iter().find_map(|a| a.strip_prefix(k));
    let log = get("log=").map(str::to_string);
    let say = |s: String| {
        println!("{s}");
        if let Some(p) = &log {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
                let _ = writeln!(f, "{s}");
            }
        }
    };
    let gpus: Vec<_> = gfx::adapters()
        .into_iter()
        .filter(|a| encoder::has_hardware(a.luid))
        .collect();
    say(format!("placas: {gpus:?}"));
    let screens = capture::screens();
    let windows = capture::windows();
    say(format!("telas: {} janelas: {}", screens.len(), windows.len()));
    let source = match get("janela=") {
        Some(t) => windows
            .into_iter()
            .find(|w| w.title.contains(t))
            .expect("janela não encontrada"),
        None => screens[0].clone(),
    };
    let quality = |s: &str| {
        let n: Vec<u32> = s.split('x').map(|x| x.parse().unwrap()).collect();
        Quality {
            width: n[0],
            height: n[1],
            fps: n[2],
        }
    };
    let device = match gpus.first() {
        Some(g) if !args.iter().any(|a| a == "cpu") => Device::Gpu(g.luid),
        _ => Device::Cpu,
    };
    let mut wanted = Wanted {
        source,
        quality: quality(get("q=").unwrap_or("1920x1080x60")),
        device,
        cursor: true,
    };
    // clipe=<arquivo>: grava só para um clipe, sem servidor nem link, e salva no fim.
    if let Some(file) = get("clipe=") {
        let secs: u32 = get("seg=").map_or(10, |s| s.parse().unwrap());
        let keep = get("guarda=").map_or(secs, |s| s.parse().unwrap());
        let tape = std::sync::Arc::new(tape::Tape::new(keep, get("ram=").map_or(usize::MAX, |s| s.parse().unwrap()), std::env::temp_dir().join("blaylive-teste-fita")));
        let sh = engine::record(wanted, tape.clone());
        for i in 0..secs {
            std::thread::sleep(Duration::from_secs(1));
            tape.spill();
            let s = sh.status();
            say(format!("{i}s guardado={:.1}s {:.0}fps enc={:.0} {} erro={:?} aviso={:?}", tape.held(), s.fps, s.encoded, s.encoder, s.error, s.notice.map(|n| n.1)));
        }
        let c = tape.cut().expect("nada gravado");
        say(format!("clipe de {:.1}s: {:?}", c.secs(), c.write(std::path::Path::new(file))));
        sh.finish();
        std::thread::sleep(Duration::from_millis(500));
        return;
    }
    let public = !args.iter().any(|a| a == "local");
    let sh = engine::start(wanted.clone(), public).expect("iniciar");
    say(format!("local: {}", sh.local_url()));
    // Espectador interno, para medir o desempenho sem abrir navegador.
    if args.iter().any(|a| a == "vendo") {
        let url = sh.local_url().replace("http", "ws") + "/ws";
        std::thread::spawn(move || {
            let addr = url[5..].split('/').next().unwrap().to_string();
            let s = std::net::TcpStream::connect(addr).unwrap();
            let (mut ws, _) = tungstenite::client(&url, s).unwrap();
            while ws.read().is_ok() {}
        });
    }
    let secs: u64 = get("seg=").map_or(60, |s| s.parse().unwrap());
    // troca=<seg>:<tela|título>  e  muda=<seg>:<LxAxFPS> simulam o usuário mexendo ao vivo.
    let at = |k: &str| get(k).and_then(|s| s.split_once(':')).map(|(t, v)| (t.parse::<u64>().unwrap(), v.to_string()));
    let (swap, change) = (at("troca="), at("muda="));
    for i in 0..secs {
        if let Some((_, name)) = swap.as_ref().filter(|s| s.0 == i) {
            wanted.source = if name == "tela" {
                capture::screens()[0].clone()
            } else {
                capture::windows()
                    .into_iter()
                    .find(|w| w.title.contains(name.as_str()))
                    .expect("janela da troca")
            };
            sh.change(wanted.clone());
            say(format!("trocou para {}", wanted.source.title));
        }
        if let Some((_, q)) = change.as_ref().filter(|s| s.0 == i) {
            wanted.quality = quality(q);
            sh.change(wanted.clone());
            say(format!("mudou para {q}"));
        }
        std::thread::sleep(Duration::from_secs(1));
        let s = sh.status();
        say(format!(
            "{i}s {} link={:?} fora={} v={} {:.0}fps {:.1}Mbps enc={:.0} {} erro={:?} aviso={:?}",
            s.step,
            s.link,
            s.down,
            sh.hub.viewers(),
            s.fps,
            s.mbps,
            s.encoded,
            s.encoder,
            s.error,
            s.notice.map(|n| n.1)
        ));
        if s.error.is_some() {
            break;
        }
    }
    sh.finish();
    std::thread::sleep(Duration::from_millis(1500));
}
