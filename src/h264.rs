//! Pedaços do H.264 que valem em qualquer sistema (Windows e Android).
pub const AAC_CONFIG: [u8; 2] = [0x11, 0x90]; // AAC-LC, 48 kHz, 2 canais

/// Separa um fluxo Annex B (00 00 01 / 00 00 00 01) nos NALs que o compõem.
pub fn annexb(d: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= d.len() {
        if d[i + 2] > 1 {
            i += 3;
        } else if d[i] == 0 && d[i + 1] == 0 && d[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::new();
    for (k, &s) in starts.iter().enumerate() {
        let mut e = starts.get(k + 1).map_or(d.len(), |n| n - 3);
        while e > s && d[e - 1] == 0 {
            e -= 1;
        }
        if e > s {
            out.push(&d[s..e]);
        }
    }
    out
}

/// Leitura bit a bit do cabeçalho H.264 (já sem os bytes de escape).
struct Bits<'a>(&'a [u8], usize);

impl Bits<'_> {
    fn u(&mut self, n: usize) -> Option<u32> {
        (0..n).try_fold(0u32, |v, _| {
            let b = *self.0.get(self.1 / 8)? >> (7 - self.1 % 8) & 1;
            self.1 += 1;
            Some(v << 1 | b as u32)
        })
    }

    /// Exp-Golomb.
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.u(1)? == 0 {
            zeros += 1;
        }
        (zeros < 32).then_some(())?;
        Some((1u32 << zeros) - 1 + self.u(zeros)?)
    }
}

/// Garante no SPS o aviso "nenhum quadro sai fora de ordem" (nunca usamos quadros B). Sem ele,
/// o navegador segura vários quadros antes de mostrar o primeiro. Formato inesperado: não mexe.
pub fn no_reorder(nal: &[u8]) -> Vec<u8> {
    add_restriction(nal).unwrap_or_else(|| nal.to_vec())
}

pub fn add_restriction(nal: &[u8]) -> Option<Vec<u8>> {
    let mut raw: Vec<u8> = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &b in nal {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        raw.push(b);
    }
    let mut r = Bits(&raw, 32);
    r.ue()?;
    if matches!(raw[1], 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128) {
        let chroma = r.ue()?;
        (r.ue()? == 0 && r.ue()? == 0 && chroma == 1).then_some(())?;
        r.u(1)?;
        (r.u(1)? == 0).then_some(())?; // matrizes de escala próprias
    }
    r.ue()?;
    match r.ue()? {
        0 => drop(r.ue()?),
        2 => {}
        _ => return None,
    }
    let refs = r.ue()?;
    r.u(1)?;
    r.ue()?;
    r.ue()?;
    if r.u(1)? == 0 {
        r.u(1)?;
    }
    r.u(1)?;
    if r.u(1)? == 1 {
        for _ in 0..4 {
            r.ue()?;
        }
    }
    let vui_at = r.1;
    let vui = r.u(1)? == 1;
    if vui {
        if r.u(1)? == 1 && r.u(8)? == 255 {
            r.u(32)?;
        }
        if r.u(1)? == 1 {
            r.u(1)?;
        }
        if r.u(1)? == 1 {
            r.u(4)?;
            if r.u(1)? == 1 {
                r.u(24)?;
            }
        }
        if r.u(1)? == 1 {
            r.ue()?;
            r.ue()?;
        }
        if r.u(1)? == 1 {
            r.u(32)?;
            r.u(32)?;
            r.u(1)?;
        }
        (r.u(2)? == 0).then_some(())?; // parâmetros HRD
        r.u(1)?;
        if r.u(1)? == 1 {
            return None; // o aviso já está lá
        }
    }
    // Copia tudo até o ponto da mudança e escreve o aviso no fim.
    let keep = if vui { r.1 - 1 } else { vui_at };
    let mut out: Vec<bool> = (0..keep).map(|i| raw[i / 8] >> (7 - i % 8) & 1 == 1).collect();
    if !vui {
        out.extend([true, false, false, false, false, false, false, false, false]);
    }
    let ue = |out: &mut Vec<bool>, v: u32| {
        let n = 32 - (v + 1).leading_zeros();
        out.extend((1..n).map(|_| false));
        out.extend((0..n).rev().map(|i| (v + 1) >> i & 1 == 1));
    };
    out.extend([true, true]); // tem o aviso; vetores podem passar da borda
    for v in [0, 0, 16, 16, 0, refs] {
        ue(&mut out, v); // ..., quadros fora de ordem = 0, quadros guardados = referências
    }
    out.push(true);
    let mut end = Vec::with_capacity(nal.len() + 12);
    let mut zeros = 0;
    for c in out.chunks(8) {
        let b = c.iter().enumerate().fold(0u8, |b, (i, on)| b | (*on as u8) << (7 - i));
        if zeros >= 2 && b <= 3 {
            end.push(3);
            zeros = 0;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        end.push(b);
    }
    Some(end)
}
