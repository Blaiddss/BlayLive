//! MP4 fragmentado, o formato que todo navegador toca ao vivo, e o MP4 comum dos clipes.
pub const VIDEO_SCALE: u32 = 90_000;
pub const AUDIO_SCALE: u32 = 48_000;

fn bx(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let n: usize = 8 + parts.iter().map(|p| p.len()).sum::<usize>();
    let mut v = Vec::with_capacity(n);
    v.extend_from_slice(&(n as u32).to_be_bytes());
    v.extend_from_slice(kind);
    for p in parts {
        v.extend_from_slice(p);
    }
    v
}

fn words(w: &[u32]) -> Vec<u8> {
    w.iter().flat_map(|x| x.to_be_bytes()).collect()
}

const MATRIX: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000];

/// O que diferencia uma pista da outra dentro do arquivo.
struct Trak<'a> {
    id: u32,
    scale: u32,
    size: (u32, u32),
    audio: bool,
    /// Duração em milissegundos e na escala da pista (0 = ao vivo).
    len: (u32, u32),
    edit: &'a [u8],
    entry: &'a [u8],
    tables: &'a [u8],
}

fn mvhd(ms: u32, next: u32) -> Vec<u8> {
    let mut mv = words(&[0, 0, 0, 1000, ms, 0x10000, 0x0100_0000, 0, 0]);
    mv.extend(words(&MATRIX));
    mv.extend(words(&[0, 0, 0, 0, 0, 0, next]));
    bx(b"mvhd", &[&mv])
}

fn trak(t: Trak) -> Vec<u8> {
    let mut tk = words(&[7, 0, 0, t.id, 0, t.len.0, 0, 0, 0, if t.audio { 0x0100_0000 } else { 0 }]);
    tk.extend(words(&MATRIX));
    tk.extend(words(&[t.size.0 << 16, t.size.1 << 16]));
    let tkhd = bx(b"tkhd", &[&tk]);

    let mdhd = bx(b"mdhd", &[&words(&[0, 0, 0, t.scale, t.len.1, 0x55C4_0000])]);
    let kind: &[u8; 4] = if t.audio { b"soun" } else { b"vide" };
    let hdlr = bx(
        b"hdlr",
        &[&words(&[0, 0]), kind, &words(&[0, 0, 0]), b"BlayLive\0"],
    );
    let xmhd = if t.audio {
        bx(b"smhd", &[&words(&[0, 0])])
    } else {
        bx(b"vmhd", &[&words(&[1, 0, 0])])
    };
    let url = bx(b"url ", &[&words(&[1])]);
    let dinf = bx(b"dinf", &[&bx(b"dref", &[&words(&[0, 1]), &url])]);
    let stbl = bx(b"stbl", &[&bx(b"stsd", &[&words(&[0, 1]), t.entry]), t.tables]);
    let minf = bx(b"minf", &[&xmhd, &dinf, &stbl]);
    let mdia = bx(b"mdia", &[&mdhd, &hdlr, &minf]);
    bx(b"trak", &[&tkhd, t.edit, &mdia])
}

fn init(scale: u32, size: (u32, u32), audio: bool, entry: Vec<u8>) -> Vec<u8> {
    let ftyp = bx(b"ftyp", &[b"iso5", &words(&[512]), b"iso5iso6mp41"]);
    let empty = [
        bx(b"stts", &[&words(&[0, 0])]),
        bx(b"stsc", &[&words(&[0, 0])]),
        bx(b"stsz", &[&words(&[0, 0, 0])]),
        bx(b"stco", &[&words(&[0, 0])]),
    ]
    .concat();
    let trak = trak(Trak { id: 1, scale, size, audio, len: (0, 0), edit: &[], entry: &entry, tables: &empty });
    let mvex = bx(b"mvex", &[&bx(b"trex", &[&words(&[0, 1, 1, 0, 0, 0])])]);
    let moov = bx(b"moov", &[&mvhd(0, 2), &trak, &mvex]);
    [ftyp, moov].concat()
}

/// As amostras de uma pista de um clipe, na ordem em que estão no arquivo.
#[derive(Default)]
pub struct Reel {
    pub sizes: Vec<u32>,
    pub durs: Vec<u32>,
    /// Quadros completos, contando a partir de 1 (vazio = todos são).
    pub keys: Vec<u32>,
    /// Cada pedaço seguido no arquivo: quantas amostras e quantos bytes.
    pub chunks: Vec<(u32, u64)>,
    /// Espera antes de começar, na escala da pista.
    pub wait: u32,
}

impl Reel {
    fn len(&self) -> u64 {
        self.durs.iter().map(|d| *d as u64).sum()
    }

    fn tables(&self, at: &[u64]) -> Vec<u8> {
        let mut stts: Vec<[u32; 2]> = Vec::new();
        for d in &self.durs {
            match stts.last_mut() {
                Some(l) if l[1] == *d => l[0] += 1,
                _ => stts.push([1, *d]),
            }
        }
        // Só entram na conta os pedaços que têm alguma coisa.
        let full: Vec<(u32, u64)> = self.chunks.iter().zip(at).filter(|(c, _)| c.0 > 0).map(|(c, at)| (c.0, *at)).collect();
        let mut stsc: Vec<[u32; 3]> = Vec::new();
        for (i, (n, _)) in full.iter().enumerate() {
            if stsc.last().is_none_or(|l| l[1] != *n) {
                stsc.push([i as u32 + 1, *n, 1]);
            }
        }
        let co64: Vec<u8> = full.iter().flat_map(|c| c.1.to_be_bytes()).collect();
        let mut out = [
            bx(b"stts", &[&words(&[0, stts.len() as u32]), &words(stts.as_flattened())]),
            bx(b"stsc", &[&words(&[0, stsc.len() as u32]), &words(stsc.as_flattened())]),
            bx(b"stsz", &[&words(&[0, 0, self.sizes.len() as u32]), &words(&self.sizes)]),
            bx(b"co64", &[&words(&[0, full.len() as u32]), &co64]),
        ]
        .concat();
        if !self.keys.is_empty() {
            out.extend(bx(b"stss", &[&words(&[0, self.keys.len() as u32]), &words(&self.keys)]));
        }
        out
    }
}

/// Começo de um arquivo MP4 comum. Depois dele vêm os dados, alternando um pedaço do vídeo e um
/// do som. O índice fica na frente: dá para assistir antes de baixar tudo.
pub fn movie_head((w, h): (u32, u32), sps: &[u8], pps: &[u8], config: &[u8], video: &Reel, audio: &Reel) -> Vec<u8> {
    let ftyp = bx(b"ftyp", &[b"isom", &words(&[512]), b"isomiso2avc1mp41"]);
    let (ventry, aentry) = (video_entry(w, h, sps, pps), audio_entry(config));
    let ms = |n: u64, scale: u32| (n * 1000 / scale as u64) as u32;
    let (vlen, alen) = (video.len(), audio.len());
    let total = ms(vlen, VIDEO_SCALE).max(ms(alen + audio.wait as u64, AUDIO_SCALE));
    let build = |start: u64| {
        let (mut at, mut va, mut aa) = (start, vec![], vec![]);
        for i in 0..video.chunks.len().max(audio.chunks.len()) {
            for (reel, list) in [(video, &mut va), (audio, &mut aa)] {
                if let Some(c) = reel.chunks.get(i) {
                    list.push(at);
                    at += c.1;
                }
            }
        }
        let one = |id, scale, size, audio, r: &Reel, len: u64, entry: &[u8], at: &[u64]| {
            let all = ms(len + r.wait as u64, scale);
            let edit = if r.wait > 0 {
                let rows = [0, 2, ms(r.wait as u64, scale), u32::MAX, 0x10000, ms(len, scale), 0, 0x10000];
                bx(b"edts", &[&bx(b"elst", &[&words(&rows)])])
            } else {
                vec![]
            };
            trak(Trak { id, scale, size, audio, len: (all, len as u32), edit: &edit, entry, tables: &r.tables(at) })
        };
        let v = one(1, VIDEO_SCALE, (w, h), false, video, vlen, &ventry, &va);
        let a = if audio.sizes.is_empty() { vec![] } else { one(2, AUDIO_SCALE, (0, 0), true, audio, alen, &aentry, &aa) };
        (bx(b"moov", &[&mvhd(total, 3), &v, &a]), at - start)
    };
    // O tamanho do índice não depende de onde os dados começam.
    let (first, bytes) = build(0);
    let start = (ftyp.len() + first.len() + 16) as u64;
    let mut out = ftyp;
    out.extend(build(start).0);
    out.extend(words(&[1]));
    out.extend(b"mdat");
    out.extend((bytes + 16).to_be_bytes());
    debug_assert_eq!(out.len() as u64, start);
    out
}
fn video_entry(w: u32, h: u32, sps: &[u8], pps: &[u8]) -> Vec<u8> {
    let mut avcc = vec![1, sps[1], sps[2], sps[3], 0xFF, 0xE1];
    avcc.extend((sps.len() as u16).to_be_bytes());
    avcc.extend(sps);
    avcc.push(1);
    avcc.extend((pps.len() as u16).to_be_bytes());
    avcc.extend(pps);
    if matches!(sps[1], 100 | 110 | 122 | 144) {
        avcc.extend([0xFD, 0xF8, 0xF8, 0]); // 4:2:0, 8 bits
    }
    let mut e = words(&[0, 1, 0, 0, 0, 0]);
    e.extend(words(&[(w << 16) | h, 0x48_0000, 0x48_0000, 0]));
    e.extend([0, 1]);
    e.extend([0u8; 32]);
    e.extend([0, 0x18, 0xFF, 0xFF]);
    let colr = bx(b"colr", &[b"nclx", &[0, 1, 0, 1, 0, 1, 0]]);
    bx(b"avc1", &[&e, &bx(b"avcC", &[&avcc]), &colr])
}

pub fn video_init(w: u32, h: u32, sps: &[u8], pps: &[u8]) -> Vec<u8> {
    init(VIDEO_SCALE, (w, h), false, video_entry(w, h, sps, pps))
}

pub fn codec_string(sps: &[u8]) -> String {
    format!("avc1.{:02X}{:02X}{:02X}", sps[1], sps[2], sps[3])
}

fn audio_entry(config: &[u8]) -> Vec<u8> {
    let mut dec = vec![0x40, 0x15, 0, 0, 0];
    dec.extend(words(&[192_000, 192_000]));
    dec.extend([5, config.len() as u8]);
    dec.extend(config);
    let mut es = vec![0, 0, 0, 0, 3, (3 + 2 + dec.len() + 3) as u8, 0, 1, 0, 4, dec.len() as u8];
    es.extend(dec);
    es.extend([6, 1, 2]);
    let mut e = words(&[0, 1, 0, 0, (2 << 16) | 16, 0]);
    e.extend(words(&[AUDIO_SCALE << 16]));
    bx(b"mp4a", &[&e, &bx(b"esds", &[&es])])
}

pub fn audio_init(config: &[u8]) -> Vec<u8> {
    init(AUDIO_SCALE, (0, 0), true, audio_entry(config))
}

/// Um fragmento (moof + mdat) com amostras `(dados, duração, é_quadro_chave)`.
pub fn fragment(seq: u32, time: u64, samples: &[(&[u8], u32, bool)]) -> Vec<u8> {
    let mfhd = bx(b"mfhd", &[&words(&[0, seq])]);
    let tfhd = bx(b"tfhd", &[&words(&[0x02_0000, 1])]);
    let tfdt = bx(b"tfdt", &[&words(&[0x0100_0000]), &time.to_be_bytes()]);
    // moof(8) + mfhd + traf(8) + tfhd + tfdt + trun(20 + 12 por amostra) + mdat(8)
    let moof = 8 + mfhd.len() + 8 + tfhd.len() + tfdt.len() + 20 + 12 * samples.len();
    let mut tr = words(&[0x701, samples.len() as u32, moof as u32 + 8]);
    for (d, dur, key) in samples {
        let flags = if *key { 0x0200_0000 } else { 0x0101_0000 };
        tr.extend(words(&[*dur, d.len() as u32, flags]));
    }
    let traf = bx(b"traf", &[&tfhd, &tfdt, &bx(b"trun", &[&tr])]);
    let mut out = bx(b"moof", &[&mfhd, &traf]);
    debug_assert_eq!(out.len(), moof);
    let size: usize = samples.iter().map(|s| s.0.len()).sum();
    out.extend((size as u32 + 8).to_be_bytes());
    out.extend(b"mdat");
    for (d, ..) in samples {
        out.extend_from_slice(d);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(d: &[u8]) -> Vec<String> {
        let (mut i, mut v) = (0, vec![]);
        while i < d.len() {
            let n = u32::from_be_bytes(d[i..i + 4].try_into().unwrap()) as usize;
            v.push(String::from_utf8_lossy(&d[i + 4..i + 8]).into());
            i += n;
        }
        assert_eq!(i, d.len());
        v
    }

    #[test]
    fn caixas_bem_formadas() {
        let sps = [0x67, 100, 0, 42, 1, 2];
        assert_eq!(walk(&video_init(1920, 1080, &sps, &[0x68, 1])), ["ftyp", "moov"]);
        assert_eq!(walk(&audio_init(&[0x11, 0x90])), ["ftyp", "moov"]);
        assert_eq!(codec_string(&sps), "avc1.64002A");
        let f = fragment(1, 5, &[(&[1, 2, 3], 10, true), (&[4], 10, false)]);
        assert_eq!(walk(&f), ["moof", "mdat"]);
    }

    #[test]
    fn deslocamento_aponta_para_os_dados() {
        let f = fragment(1, 0, &[(&[0xAA, 0xBB], 1, true)]);
        let p = f.windows(4).position(|w| w == b"trun").unwrap();
        let off = u32::from_be_bytes(f[p + 12..p + 16].try_into().unwrap()) as usize;
        assert_eq!(&f[off..], &[0xAA, 0xBB]);
    }
}
