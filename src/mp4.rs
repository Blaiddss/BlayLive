//! MP4 fragmentado: o formato que todo navegador toca ao vivo.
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

fn init(scale: u32, size: (u32, u32), audio: bool, entry: Vec<u8>) -> Vec<u8> {
    let ftyp = bx(b"ftyp", &[b"iso5", &words(&[512]), b"iso5iso6mp41"]);
    let mut mv = words(&[0, 0, 0, 1000, 0, 0x10000, 0x0100_0000, 0, 0]);
    mv.extend(words(&MATRIX));
    mv.extend(words(&[0, 0, 0, 0, 0, 0, 2]));
    let mvhd = bx(b"mvhd", &[&mv]);

    let mut tk = words(&[7, 0, 0, 1, 0, 0, 0, 0, 0, if audio { 0x0100_0000 } else { 0 }]);
    tk.extend(words(&MATRIX));
    tk.extend(words(&[size.0 << 16, size.1 << 16]));
    let tkhd = bx(b"tkhd", &[&tk]);

    let mdhd = bx(b"mdhd", &[&words(&[0, 0, 0, scale, 0, 0x55C4_0000])]);
    let kind: &[u8; 4] = if audio { b"soun" } else { b"vide" };
    let hdlr = bx(
        b"hdlr",
        &[&words(&[0, 0]), kind, &words(&[0, 0, 0]), b"BlayLive\0"],
    );
    let xmhd = if audio {
        bx(b"smhd", &[&words(&[0, 0])])
    } else {
        bx(b"vmhd", &[&words(&[1, 0, 0])])
    };
    let url = bx(b"url ", &[&words(&[1])]);
    let dinf = bx(b"dinf", &[&bx(b"dref", &[&words(&[0, 1]), &url])]);
    let stbl = bx(
        b"stbl",
        &[
            &bx(b"stsd", &[&words(&[0, 1]), &entry]),
            &bx(b"stts", &[&words(&[0, 0])]),
            &bx(b"stsc", &[&words(&[0, 0])]),
            &bx(b"stsz", &[&words(&[0, 0, 0])]),
            &bx(b"stco", &[&words(&[0, 0])]),
        ],
    );
    let minf = bx(b"minf", &[&xmhd, &dinf, &stbl]);
    let mdia = bx(b"mdia", &[&mdhd, &hdlr, &minf]);
    let trak = bx(b"trak", &[&tkhd, &mdia]);
    let mvex = bx(b"mvex", &[&bx(b"trex", &[&words(&[0, 1, 1, 0, 0, 0])])]);
    let moov = bx(b"moov", &[&mvhd, &trak, &mvex]);
    [ftyp, moov].concat()
}

pub fn video_init(w: u32, h: u32, sps: &[u8], pps: &[u8]) -> Vec<u8> {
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
    let entry = bx(b"avc1", &[&e, &bx(b"avcC", &[&avcc]), &colr]);
    init(VIDEO_SCALE, (w, h), false, entry)
}

pub fn codec_string(sps: &[u8]) -> String {
    format!("avc1.{:02X}{:02X}{:02X}", sps[1], sps[2], sps[3])
}

pub fn audio_init(config: &[u8]) -> Vec<u8> {
    let mut dec = vec![0x40, 0x15, 0, 0, 0];
    dec.extend(words(&[192_000, 192_000]));
    dec.extend([5, config.len() as u8]);
    dec.extend(config);
    let mut es = vec![0, 0, 0, 0, 3, (3 + 2 + dec.len() + 3) as u8, 0, 1, 0, 4, dec.len() as u8];
    es.extend(dec);
    es.extend([6, 1, 2]);
    let mut e = words(&[0, 1, 0, 0, (2 << 16) | 16, 0]);
    e.extend(words(&[AUDIO_SCALE << 16]));
    let entry = bx(b"mp4a", &[&e, &bx(b"esds", &[&es])]);
    init(AUDIO_SCALE, (0, 0), true, entry)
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
