//! Toca um tom baixinho: `tom <hz> <segundos>`. Usado no teste de separação de som.
#[link(name = "winmm", kind = "raw-dylib")]
extern "system" {
    fn PlaySoundW(sound: *const u8, module: *const u8, flags: u32) -> i32;
}

fn main() {
    let a: Vec<f32> = std::env::args().skip(1).map(|x| x.parse().unwrap()).collect();
    let n = (48_000.0 * a[1]) as u32;
    let mut w = Vec::new();
    w.extend(b"RIFF");
    w.extend((36 + n * 2).to_le_bytes());
    w.extend(b"WAVEfmt ");
    for v in [16u32, 0x0001_0001, 48_000, 96_000, 0x0010_0002] {
        w.extend(v.to_le_bytes());
    }
    w.extend(b"data");
    w.extend((n * 2).to_le_bytes());
    for i in 0..n {
        let s = (i as f32 * a[0] * std::f32::consts::TAU / 48_000.0).sin();
        w.extend(((s * 500.0) as i16).to_le_bytes());
    }
    unsafe { PlaySoundW(w.as_ptr(), std::ptr::null(), 4) }; // SND_MEMORY
}
