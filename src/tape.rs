//! A fita dos clipes: guarda só os últimos segundos, já codificados. O que passa do tempo
//! escolhido é jogado fora na hora; nada fica no PC até a pessoa apertar o atalho.
use crate::h264::AAC_CONFIG;
use crate::guard::Hold;
use crate::mp4::{self, Reel, AUDIO_SCALE, VIDEO_SCALE};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// Formato da imagem: muda junto com a qualidade.
#[derive(Clone, PartialEq, Debug)]
pub struct Format {
    pub size: (u32, u32),
    pub fps: u32,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
}

/// Um quadro completo e os que dependem dele (uns 2 segundos).
struct Block {
    /// Instante (1/90000 s) e tamanho de cada quadro.
    frames: Vec<(u64, u32)>,
    data: Store,
}

enum Store {
    Ram(Vec<u8>),
    /// Clipes longos não cabem na memória: a parte mais antiga vai para um arquivo que o próprio
    /// Windows apaga quando ele deixa de ser usado (até se o programa cair).
    Disk(File),
}

impl Block {
    fn start(&self) -> u64 {
        self.frames[0].0
    }

    fn len(&self) -> u64 {
        self.frames.iter().map(|f| f.1 as u64).sum()
    }

    fn ram(&self) -> usize {
        if let Store::Ram(d) = &self.data { d.len() } else { 0 }
    }

    fn copy_to(&self, out: &mut impl Write) -> io::Result<()> {
        match &self.data {
            Store::Ram(d) => out.write_all(d),
            Store::Disk(f) => {
                let (mut at, end, mut buf) = (0, self.len(), vec![0; 1 << 20]);
                while at < end {
                    let n = read_at(f, &mut buf[..(end - at).min(1 << 20) as usize], at)?;
                    if n == 0 {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                    out.write_all(&buf[..n])?;
                    at += n as u64;
                }
                Ok(())
            }
        }
    }
}

#[derive(Default)]
struct Inner {
    format: Option<Format>,
    blocks: VecDeque<Arc<Block>>,
    /// O bloco que ainda está recebendo quadros.
    open: Option<Block>,
    /// Quadros de som: instante (1/48000 s) e dados.
    sound: VecDeque<(u64, Arc<[u8]>)>,
}

impl Inner {
    fn end(&self) -> Option<u64> {
        self.open.as_ref().or(self.blocks.back().map(|b| &**b))?.frames.last().map(|f| f.0)
    }

    fn start(&self) -> Option<u64> {
        self.blocks.front().map(|b| &**b).or(self.open.as_ref()).map(|b| b.start())
    }

    fn clear(&mut self) {
        self.blocks.clear();
        self.open = None;
        self.sound.clear();
    }
}

pub struct Tape {
    inner: Mutex<Inner>,
    /// Segundos a guardar.
    pub secs: AtomicU32,
    /// Memória que a fita pode usar; o resto vai para o disco.
    limit: usize,
    dir: PathBuf,
}

/// Um buraco maior que isto (o PC dormiu, a placa reiniciou) não entra em um clipe.
const GAP: u64 = VIDEO_SCALE as u64 * 5;

fn to_sound(time: u64) -> u64 {
    time * AUDIO_SCALE as u64 / VIDEO_SCALE as u64
}

impl Tape {
    pub fn new(secs: u32, limit: usize, dir: PathBuf) -> Self {
        Self { inner: Default::default(), secs: AtomicU32::new(secs), limit, dir }
    }

    /// Novo formato: o que foi gravado no anterior não combina mais com o resto do clipe.
    pub fn format(&self, f: Format) {
        let mut t = self.inner.hold();
        if t.format.as_ref() != Some(&f) {
            t.clear();
            t.format = Some(f);
        }
    }

    /// `at` = instante do quadro, em 1/90000 s.
    pub fn image(&self, data: &[u8], key: bool, at: u64) {
        let mut t = self.inner.hold();
        if t.end().is_some_and(|e| at.saturating_sub(e) > GAP) {
            t.clear();
        }
        if key {
            if let Some(mut b) = t.open.take() {
                if let Store::Ram(d) = &mut b.data {
                    d.shrink_to_fit();
                }
                t.blocks.push_back(Arc::new(b));
            }
            let room = t.blocks.back().map_or(1 << 20, |b| b.len() as usize * 9 / 8);
            t.open = Some(Block { frames: Vec::with_capacity(160), data: Store::Ram(Vec::with_capacity(room)) });
            // Sai o que ficou velho: o primeiro bloco só é preciso se o segundo não bastar.
            let old = at.saturating_sub(self.secs.load(Relaxed) as u64 * VIDEO_SCALE as u64);
            while t.blocks.get(1).is_some_and(|b| b.start() <= old) {
                t.blocks.pop_front();
            }
            let first = to_sound(t.blocks.front().map_or(at, |b| b.start()));
            while t.sound.front().is_some_and(|s| s.0 < first) {
                t.sound.pop_front();
            }
        }
        if let Some(Block { frames, data: Store::Ram(d) }) = &mut t.open {
            frames.push((at, data.len() as u32));
            d.extend_from_slice(data);
        }
    }

    /// `at` = instante do quadro de som, em 1/48000 s.
    pub fn sound(&self, data: Vec<u8>, at: u64) {
        let mut t = self.inner.hold();
        if t.sound.back().is_none_or(|s| at >= s.0 + 1024) {
            t.sound.push_back((at, data.into()));
        }
    }

    /// Segundos guardados agora.
    pub fn held(&self) -> f32 {
        let t = self.inner.hold();
        let len = t.start().zip(t.end()).map_or(0.0, |(a, b)| (b - a) as f32 / VIDEO_SCALE as f32);
        len.min(self.secs.load(Relaxed) as f32)
    }

    /// Passa para o disco o que não cabe na memória. Chamado de tempos em tempos, longe da
    /// captura: um disco lento não pode atrasar a imagem.
    pub fn spill(&self) {
        loop {
            let block = {
                let t = self.inner.hold();
                if t.blocks.iter().map(|b| b.ram()).sum::<usize>() <= self.limit {
                    return;
                }
                let Some(b) = t.blocks.iter().find(|b| b.ram() > 0) else { return };
                b.clone()
            };
            let moved = self.to_disk(&block);
            let mut t = self.inner.hold();
            let Some(i) = t.blocks.iter().position(|b| Arc::ptr_eq(b, &block)) else { continue };
            match moved {
                Ok(f) => t.blocks[i] = Arc::new(Block { frames: block.frames.clone(), data: Store::Disk(f) }),
                // Sem espaço: fica só com o que cabe na memória, e o clipe sai mais curto.
                Err(_) => drop(t.blocks.drain(..=i)),
            }
        }
    }

    fn to_disk(&self, b: &Block) -> io::Result<File> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        std::fs::create_dir_all(&self.dir)?;
        if free_space(&self.dir) < (1 << 30) {
            return Err(io::ErrorKind::StorageFull.into());
        }
        let name = format!("{}-{}.tmp", std::process::id(), COUNT.fetch_add(1, Relaxed));
        let mut f = temporary(&self.dir.join(name))?;
        b.copy_to(&mut f)?;
        Ok(f)
    }

    /// Recorta os últimos segundos. `None` = ainda não há nada gravado.
    pub fn cut(&self) -> Option<Cut> {
        let t = self.inner.hold();
        let format = t.format.clone()?;
        let from = t.end()?.saturating_sub(self.secs.load(Relaxed) as u64 * VIDEO_SCALE as u64);
        let mut blocks: Vec<Arc<Block>> = t.blocks.iter().cloned().collect();
        if let Some(Block { frames, data: Store::Ram(d) }) = &t.open {
            blocks.push(Arc::new(Block { frames: frames.clone(), data: Store::Ram(d.clone()) }));
        }
        // Um clipe só pode começar em um quadro completo: o último antes do tempo pedido.
        let first = blocks.iter().rposition(|b| b.start() <= from).unwrap_or(0);
        blocks.drain(..first);
        let (start, end) = (to_sound(blocks.first()?.start()), to_sound(t.end()?));
        let sound = t.sound.iter().filter(|s| (start..=end).contains(&s.0)).cloned().collect();
        Some(Cut { format, blocks, sound })
    }
}

/// Um clipe pronto para virar arquivo.
pub struct Cut {
    format: Format,
    blocks: Vec<Arc<Block>>,
    sound: Vec<(u64, Arc<[u8]>)>,
}

impl Cut {
    pub fn secs(&self) -> f32 {
        let end = self.blocks.last().and_then(|b| b.frames.last()).map_or(0, |f| f.0);
        (end - self.blocks[0].start()) as f32 / VIDEO_SCALE as f32
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        let (mut video, mut audio) = (Reel::default(), Reel::default());
        let start = self.blocks[0].start();
        let times: Vec<u64> = self.blocks.iter().flat_map(|b| b.frames.iter().map(|f| f.0)).collect();
        video.durs = times.windows(2).map(|w| (w[1] - w[0]) as u32).collect();
        video.durs.push(VIDEO_SCALE / self.format.fps);
        audio.durs = self.sound.windows(2).map(|w| (w[1].0 - w[0].0) as u32).collect();
        if let Some(s) = self.sound.first() {
            audio.durs.push(1024);
            audio.wait = (s.0 - to_sound(start)) as u32;
        }
        // Cada bloco de imagem vai seguido do som do mesmo trecho.
        let mut parts = Vec::new();
        let mut left = &self.sound[..];
        for (i, b) in self.blocks.iter().enumerate() {
            video.keys.push(video.sizes.len() as u32 + 1);
            video.sizes.extend(b.frames.iter().map(|f| f.1));
            video.chunks.push((b.frames.len() as u32, b.len()));
            let end = self.blocks.get(i + 1).map_or(u64::MAX, |n| to_sound(n.start()));
            let (now, rest) = left.split_at(left.partition_point(|s| s.0 < end));
            left = rest;
            audio.sizes.extend(now.iter().map(|s| s.1.len() as u32));
            audio.chunks.push((now.len() as u32, now.iter().map(|s| s.1.len() as u64).sum()));
            parts.push(now);
        }
        let f = &self.format;
        let mut out = BufWriter::with_capacity(1 << 20, File::create(path)?);
        out.write_all(&mp4::movie_head(f.size, &f.sps, &f.pps, &AAC_CONFIG, &video, &audio))?;
        for (b, sound) in self.blocks.iter().zip(parts) {
            b.copy_to(&mut out)?;
            for s in sound {
                out.write_all(&s.1)?;
            }
        }
        out.flush()
    }
}

/// Arquivo que o próprio sistema apaga quando deixa de ser usado, até se o programa cair.
#[cfg(windows)]
fn temporary(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const TEMPORARY: u32 = 0x100;
    const DELETE_ON_CLOSE: u32 = 0x0400_0000;
    let mut o = File::options();
    o.read(true).write(true).create_new(true).share_mode(0).attributes(TEMPORARY).custom_flags(DELETE_ON_CLOSE).open(path)
}

#[cfg(unix)]
fn temporary(path: &Path) -> io::Result<File> {
    let f = File::options().read(true).write(true).create_new(true).open(path)?;
    std::fs::remove_file(path)?;
    Ok(f)
}

#[cfg(windows)]
fn read_at(f: &File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(f, buf, at)
}

#[cfg(unix)]
fn read_at(f: &File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(f, buf, at)
}

#[cfg(unix)]
fn free_space(dir: &Path) -> u64 {
    use std::os::unix::ffi::OsStrExt;
    let Ok(dir) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else { return 0 };
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(dir.as_ptr(), &mut s) } != 0 {
        return 0;
    }
    s.f_bavail as u64 * s.f_frsize as u64
}

#[cfg(windows)]
fn free_space(dir: &Path) -> u64 {
    let mut free = 0;
    let dir = windows::core::HSTRING::from(dir.as_os_str());
    let _ = unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(&dir, Some(&mut free), None, None) };
    free
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: u64 = VIDEO_SCALE as u64;

    /// Grava `secs` segundos: 10 quadros por segundo, um completo a cada 2 s, e som.
    fn fill(t: &Tape, from: u64, secs: u64) {
        for s in from..from + secs {
            for i in s * 10..(s + 1) * 10 {
                t.image(&[i as u8; 1000], i % 20 == 0, i * S / 10);
            }
            for i in s * 48_000 / 1024..(s + 1) * 48_000 / 1024 {
                t.sound(vec![0xEE; 10], i * 1024);
            }
        }
    }

    fn tape(secs: u32, limit: usize) -> Tape {
        let t = Tape::new(secs, limit, std::env::temp_dir().join("blaylive-teste-fita"));
        t.format(Format { size: (1280, 720), fps: 10, sps: vec![0x67, 100, 0, 31, 1], pps: vec![0x68, 1] });
        t
    }

    fn file(t: &Tape, name: &str) -> Vec<u8> {
        let p = std::env::temp_dir().join(format!("blaylive-{name}-{}.mp4", std::process::id()));
        t.cut().unwrap().write(&p).unwrap();
        let d = std::fs::read(&p).unwrap();
        std::fs::remove_file(p).unwrap();
        d
    }

    fn word(d: &[u8], at: usize) -> usize {
        u32::from_be_bytes(d[at..at + 4].try_into().unwrap()) as usize
    }

    fn find(d: &[u8], kind: &[u8]) -> usize {
        d.windows(4).position(|w| w == kind).unwrap() + 4
    }

    #[test]
    fn guarda_so_os_ultimos_segundos() {
        let t = tape(30, usize::MAX);
        assert!(t.cut().is_none());
        fill(&t, 0, 12);
        assert!((t.held() - 11.9).abs() < 0.1);
        fill(&t, 12, 200);
        let c = t.cut().unwrap();
        assert!((30.0..32.1).contains(&c.secs()), "{}", c.secs());
        assert!(t.inner.hold().blocks.len() <= 17);
        assert!(t.inner.hold().sound.len() < 34 * 47);
        // Diminuiu o tempo: o próximo clipe já sai mais curto.
        t.secs.store(5, Relaxed);
        assert!((5.0..7.1).contains(&t.cut().unwrap().secs()));
    }

    #[test]
    fn um_buraco_no_meio_recomeca_a_fita() {
        let t = tape(60, usize::MAX);
        fill(&t, 0, 10);
        fill(&t, 5000, 4);
        assert!(t.cut().unwrap().secs() < 4.0);
        // Quadro parcial logo depois do buraco não serve de começo.
        let t = tape(60, usize::MAX);
        fill(&t, 0, 10);
        t.image(&[1], false, 5000 * S);
        assert!(t.cut().is_none());
    }

    #[test]
    fn arquivo_igual_com_a_fita_na_memoria_ou_no_disco() {
        let (ram, disk) = (tape(20, usize::MAX), tape(20, 0));
        for t in [&ram, &disk] {
            fill(t, 0, 40);
            t.spill();
        }
        assert!(disk.inner.hold().blocks.iter().all(|b| b.ram() == 0));
        let (a, b) = (file(&ram, "ram"), file(&disk, "disco"));
        assert!(a == b);
        // O índice aponta para os dados certos.
        let co = find(&a, b"co64");
        let at = word(&a, co + 12);
        assert_eq!(&a[at - 12..at - 8], b"mdat");
        let first = a[at];
        assert_eq!(first % 20, 0);
        assert!(a[at..at + 1000].iter().all(|x| *x == first));
        let second = word(&a, co + 20);
        assert!(a[second..second + 1000].iter().all(|x| *x == first + 20));
        assert_eq!(a[second - 1], 0xEE);
        // Uma entrada por quadro completo, e o som na segunda pista.
        assert_eq!(word(&a, find(&a, b"stss") + 4), word(&a, co + 4));
        assert!(a.windows(4).any(|w| w == b"mp4a"));
        drop(disk);
        let left = std::fs::read_dir(std::env::temp_dir().join("blaylive-teste-fita")).unwrap().count();
        assert_eq!(left, 0, "sobrou arquivo temporário");
    }

    #[test]
    fn clipe_sem_som_nenhum() {
        let t = tape(10, usize::MAX);
        for i in 0..40 {
            t.image(&[7; 50], i % 20 == 0, i * S / 10);
        }
        let d = file(&t, "mudo");
        assert!(!d.windows(4).any(|w| w == b"mp4a"));
    }
}
