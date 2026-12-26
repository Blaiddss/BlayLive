//! Telas em HDR. Nelas o branco comum do Windows vale bem mais que o 1,0 da captura de 8 bits, que
//! corta tudo dali para cima: a imagem sai estourada. Então a captura vem inteira (16 bits por cor)
//! e a placa converte para as cores normais: o branco do Windows vira o branco da transmissão, e o
//! que brilha mais que ele (jogo ou vídeo em HDR) é comprimido em vez de cortado.
use crate::gfx::Gpu;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{s, Interface, Result, PCSTR};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;

/// Formato da captura em HDR: luz linear, com 1,0 = 80 nits.
pub const FULL: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;

/// Se o Windows não disser quanto vale o branco dele: 200 nits.
const USUAL: f32 = 2.5;

// ---------- O monitor

/// Acompanha se o monitor está em HDR e quanto vale o branco comum nele.
pub struct Light {
    monitor: isize,
    /// Por onde o Windows informa o branco deste monitor.
    path: Option<(LUID, u32)>,
    white: Option<f32>,
    looked: Instant,
}

impl Light {
    pub fn new(monitor: HMONITOR) -> Self {
        let mut l = Self { monitor: 0, path: None, white: None, looked: Instant::now() };
        l.read(monitor);
        l
    }

    /// Valor do branco comum na captura; nada se o monitor não está em HDR.
    pub fn white(&self) -> Option<f32> {
        self.white
    }

    /// Confere de tempos em tempos.
    pub fn check(&mut self, monitor: impl FnOnce() -> HMONITOR) {
        if self.looked.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.looked = Instant::now();
        let m = monitor();
        if m.0 as isize != self.monitor || bright(m) != self.white.is_some() {
            self.read(m);
        } else if let (Some(w), Some(p)) = (&mut self.white, self.path) {
            // O controle de brilho das configurações do Windows pode ter mudado.
            *w = level(p).unwrap_or(*w);
        }
    }

    fn read(&mut self, m: HMONITOR) {
        self.monitor = m.0 as isize;
        self.path = None;
        self.white = None;
        if bright(m) {
            if crate::win10::hdr().is_some() {
                self.white = Some(1.0);
                return;
            }
            self.path = path(m);
            self.white = Some(self.path.and_then(level).unwrap_or(USUAL));
        }
    }
}

/// Monitores em HDR, enquanto nada muda nas telas: perguntar tudo de novo demora.
struct Known {
    factory: IDXGIFactory1,
    list: Vec<isize>,
}
// A fábrica da DXGI pode ser usada de qualquer thread.
unsafe impl Send for Known {}

/// O monitor está em HDR agora?
fn bright(m: HMONITOR) -> bool {
    if let Some(on) = crate::win10::hdr() {
        return on;
    }
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if !known.as_ref().is_some_and(|k| unsafe { k.factory.IsCurrent() }.as_bool()) {
        *known = unsafe { CreateDXGIFactory1() }.ok().map(|factory| Known { list: all_bright(&factory), factory });
    }
    known.as_ref().is_some_and(|k| k.list.contains(&(m.0 as isize)))
}

fn all_bright(f: &IDXGIFactory1) -> Vec<isize> {
    let mut list = Vec::new();
    unsafe {
        for i in 0.. {
            let Ok(a) = f.EnumAdapters1(i) else { break };
            for j in 0.. {
                let Ok(o) = a.EnumOutputs(j) else { break };
                let Ok(d) = o.cast::<IDXGIOutput6>().and_then(|o| o.GetDesc1()) else { continue };
                if d.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 {
                    list.push(d.Monitor.0 as isize);
                }
            }
        }
    }
    list
}

fn head<T>(kind: DISPLAYCONFIG_DEVICE_INFO_TYPE, adapter: LUID, id: u32) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: kind, size: std::mem::size_of::<T>() as u32, adapterId: adapter, id }
}

fn path(m: HMONITOR) -> Option<(LUID, u32)> {
    unsafe {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        GetMonitorInfoW(m, &mut info as *mut _ as *mut _).ok().ok()?;
        let (mut np, mut nm) = (0, 0);
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).ok().ok()?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None).ok().ok()?;
        paths.iter().take(np as usize).find_map(|p| {
            let from = p.sourceInfo;
            let mut n = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: head::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, from.adapterId, from.id),
                ..Default::default()
            };
            let ok = DisplayConfigGetDeviceInfo(&mut n as *mut _ as *mut _) == 0;
            (ok && n.viewGdiDeviceName == info.szDevice).then_some((p.targetInfo.adapterId, p.targetInfo.id))
        })
    }
}

fn level((adapter, id): (LUID, u32)) -> Option<f32> {
    let mut l = DISPLAYCONFIG_SDR_WHITE_LEVEL {
        header: head::<DISPLAYCONFIG_SDR_WHITE_LEVEL>(DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, adapter, id),
        ..Default::default()
    };
    let ok = unsafe { DisplayConfigGetDeviceInfo(&mut l as *mut _ as *mut _) } == 0;
    // Em milésimos de 80 nits.
    (ok && l.SDRWhiteLevel >= 500).then(|| l.SDRWhiteLevel as f32 / 1000.0)
}

// ---------- A conversão

/// Pontos da imagem olhados para saber até onde vai o brilho.
const GRID: (u32, u32) = (160, 90);
/// Até este ponto (do branco comum) a compressão não mexe em nada.
const KNEE: f32 = 0.6;

const SHADERS: &str = r"
cbuffer C : register(b0) { float white; float peak; float2 size; float knee; float2 grid; };
Texture2D<float4> src : register(t0);

float4 vs(uint i : SV_VertexID) : SV_Position {
    return float4(i == 1 ? 3 : -1, i == 2 ? -3 : 1, 0, 1);
}

float3 light(int2 at) { return min(max(src.Load(int3(at, 0)).rgb, 0) / white, 1000); }

float4 tone(float4 p : SV_Position) : SV_Target {
    float3 c = light(int2(p.xy));
    float m = max(c.r, max(c.g, c.b));
    if (peak > 1 && m > knee) {
        // Sobe cada vez mais devagar, até chegar em 1 no ponto mais claro. Os três juntos: a cor fica.
        float t = (m - knee) / (1 - knee), top = (peak - knee) / (1 - knee);
        c *= (knee + (1 - knee) * t * (1 + t / (top * top)) / (1 + t)) / m;
    }
    c = saturate(c);
    return float4(c <= 0.0031308 ? c * 12.92 : 1.055 * pow(c, 1 / 2.4) - 0.055, 1);
}

float4 look(float4 p : SV_Position) : SV_Target {
    float3 c = light(int2(p.xy * size / grid));
    return max(c.r, max(c.g, c.b));
}
";

/// Os três programas acima, compilados uma vez só.
fn compiled() -> Option<&'static [Vec<u8>; 3]> {
    static CODE: OnceLock<Option<[Vec<u8>; 3]>> = OnceLock::new();
    CODE.get_or_init(|| {
        let make = |name: PCSTR, kind: PCSTR| unsafe {
            let mut out = None;
            D3DCompile(SHADERS.as_ptr() as _, SHADERS.len(), None, None, None, name, kind, 0, 0, &mut out, None).ok()?;
            let b = out?;
            Some(std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec())
        };
        Some([make(s!("vs"), s!("vs_5_0"))?, make(s!("tone"), s!("ps_5_0"))?, make(s!("look"), s!("ps_5_0"))?])
    })
    .as_ref()
}

struct Parts {
    vs: ID3D11VertexShader,
    tone: ID3D11PixelShader,
    look: ID3D11PixelShader,
    args: ID3D11Buffer,
    grid: ID3D11RenderTargetView,
    seen: ID3D11Texture2D,
    staging: ID3D11Texture2D,
}

/// Converte a captura em HDR para uma imagem comum, nossa.
pub struct Toner {
    gpu: Gpu,
    parts: Option<Parts>,
    out: Option<(ID3D11Texture2D, ID3D11RenderTargetView, (u32, u32))>,
    /// Brilho máximo em uso e o último medido, em relação ao branco comum.
    peak: f32,
    goal: f32,
    /// Medida pedida à placa, ainda sem resposta.
    asked: bool,
    /// Chegou imagem depois da última medida.
    unseen: bool,
    first: bool,
    looked: Instant,
    stepped: Instant,
}

impl Toner {
    pub fn new(gpu: &Gpu) -> Self {
        let now = Instant::now();
        Self { gpu: gpu.clone(), parts: None, out: None, peak: 1.0, goal: 1.0, asked: false, unseen: false, first: true, looked: now, stepped: now }
    }

    /// Imagem nova. `src` pode ser do Windows: aqui ela só é lida.
    pub fn convert(&mut self, src: &ID3D11Texture2D, content: (u32, u32), white: f32) -> Result<ID3D11Texture2D> {
        self.unseen = true;
        self.measure(src, content, white)?;
        self.draw(src, content, white)
    }

    /// A tela parou: termina de se ajustar ao brilho dela. Devolve a imagem se ela mudou.
    pub fn settle(&mut self, src: &ID3D11Texture2D, content: (u32, u32), white: f32) -> Option<ID3D11Texture2D> {
        if !(self.asked || self.unseen || self.peak != self.goal) || self.stepped.elapsed() < Duration::from_millis(15) {
            return None;
        }
        let was = self.peak;
        self.measure(src, content, white).ok()?;
        if self.peak == was {
            return None;
        }
        self.draw(src, content, white).ok()
    }

    fn measure(&mut self, src: &ID3D11Texture2D, content: (u32, u32), white: f32) -> Result<()> {
        self.setup()?;
        let ctx = self.gpu.ctx.clone();
        let (seen, staging, grid) = self.parts.as_ref().map(|p| (p.seen.clone(), p.staging.clone(), p.grid.clone())).unwrap();
        if !self.asked && self.unseen && (self.first || self.looked.elapsed() > Duration::from_millis(100)) {
            self.pass(src, content, white, &grid, GRID, false)?;
            unsafe {
                ctx.CopyResource(&staging, &seen);
                if !self.first {
                    ctx.Flush();
                }
            }
            (self.asked, self.unseen, self.looked) = (true, false, Instant::now());
        }
        if self.asked {
            // Só a primeira espera a placa responder; as outras ficam para o próximo quadro.
            let wait = if self.first { 0 } else { D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32 };
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            if unsafe { ctx.Map(&staging, 0, D3D11_MAP_READ, wait, Some(&mut map)) }.is_ok() {
                let mut all = Vec::with_capacity((GRID.0 * GRID.1) as usize);
                for y in 0..GRID.1 as usize {
                    all.extend_from_slice(unsafe { std::slice::from_raw_parts((map.pData as *const u8).add(y * map.RowPitch as usize) as *const f32, GRID.0 as usize) });
                }
                unsafe { ctx.Unmap(&staging, 0) };
                self.asked = false;
                self.goal = top(&mut all);
            } else if self.gpu.lost() || self.looked.elapsed() > Duration::from_secs(2) {
                self.asked = false;
            }
        }
        // Clarear a cena: logo. Escurecer: devagar, para um clarão não fazer a imagem piscar.
        let dt = self.stepped.elapsed().min(Duration::from_millis(200)).as_secs_f32();
        self.stepped = Instant::now();
        let pace = if self.goal > self.peak { 0.08 } else { 0.5 };
        self.peak += (self.goal - self.peak) * (1.0 - (-dt / pace).exp());
        if self.first || (self.goal - self.peak).abs() < 0.02 {
            self.peak = self.goal;
        }
        self.first = false;
        Ok(())
    }

    fn draw(&mut self, src: &ID3D11Texture2D, content: (u32, u32), white: f32) -> Result<ID3D11Texture2D> {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe { src.GetDesc(&mut d) };
        let size = (d.Width, d.Height);
        if self.out.as_ref().is_none_or(|o| o.2 != size) {
            let bind = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
            let t = self.gpu.texture(size.0, size.1, DXGI_FORMAT_B8G8R8A8_UNORM, bind, false)?;
            let mut v = None;
            unsafe { self.gpu.device.CreateRenderTargetView(&t, None, Some(&mut v))? };
            self.out = Some((t, v.unwrap(), size));
        }
        let (t, v, _) = self.out.clone().unwrap();
        self.pass(src, content, white, &v, size, true)?;
        Ok(t)
    }

    fn setup(&mut self) -> Result<()> {
        if self.parts.is_some() {
            return Ok(());
        }
        let Some([vs, tone, look]) = compiled() else { return Err(E_FAIL.into()) };
        let d = &self.gpu.device;
        let (mut v, mut t, mut l, mut b, mut g) = (None, None, None, None, None);
        let seen = self.gpu.texture(GRID.0, GRID.1, DXGI_FORMAT_R32_FLOAT, D3D11_BIND_RENDER_TARGET.0 as u32, false)?;
        let staging = self.gpu.texture(GRID.0, GRID.1, DXGI_FORMAT_R32_FLOAT, 0, true)?;
        let args = D3D11_BUFFER_DESC { ByteWidth: 32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
        unsafe {
            d.CreateVertexShader(vs, None, Some(&mut v))?;
            d.CreatePixelShader(tone, None, Some(&mut t))?;
            d.CreatePixelShader(look, None, Some(&mut l))?;
            d.CreateBuffer(&args, None, Some(&mut b))?;
            d.CreateRenderTargetView(&seen, None, Some(&mut g))?;
        }
        self.parts = Some(Parts { vs: v.unwrap(), tone: t.unwrap(), look: l.unwrap(), args: b.unwrap(), grid: g.unwrap(), seen, staging });
        Ok(())
    }

    /// Um desenho de `src` em `to`, do tamanho `size`.
    fn pass(&self, src: &ID3D11Texture2D, content: (u32, u32), white: f32, to: &ID3D11RenderTargetView, size: (u32, u32), tone: bool) -> Result<()> {
        let p = self.parts.as_ref().unwrap();
        let c = &self.gpu.ctx;
        let args: [f32; 8] = [white, self.peak, content.0 as f32, content.1 as f32, KNEE, GRID.0 as f32, GRID.1 as f32, 0.0];
        let mut view = None;
        unsafe {
            self.gpu.device.CreateShaderResourceView(src, None, Some(&mut view))?;
            c.UpdateSubresource(&p.args, 0, None, args.as_ptr() as _, 0, 0);
            // Outros desenhos usam a mesma placa: não herda nada deles nem deixa nada para eles.
            c.ClearState();
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&p.vs, None);
            c.PSSetShader(if tone { &p.tone } else { &p.look }, None);
            c.PSSetConstantBuffers(0, Some(&[Some(p.args.clone())]));
            c.PSSetShaderResources(0, Some(&[view]));
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: size.0 as f32, Height: size.1 as f32, MaxDepth: 1.0, ..Default::default() }]));
            c.OMSetRenderTargets(Some(&[Some(to.clone())]), None);
            c.Draw(3, 0);
            c.ClearState();
        }
        Ok(())
    }
}

/// Até onde vai o brilho, sem contar uns pontinhos (meio por cento). 1 = nada passa do branco.
fn top(all: &mut [f32]) -> f32 {
    let i = all.len() - 1 - all.len() / 200;
    let (_, v, _) = all.select_nth_unstable_by(i, f32::total_cmp);
    if *v < 1.03 {
        1.0
    } else {
        v.min(125.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn half(v: f32) -> u16 {
        let b = v.to_bits();
        let e = ((b >> 23) & 255) as i32 - 112;
        let s = ((b >> 16) & 0x8000) as u16;
        if e <= 0 { s } else { s | (((e as u32) << 10) + ((b >> 13) & 0x3FF) + ((b >> 12) & 1)) as u16 }
    }

    fn linear(v: u32) -> f32 {
        let c = v as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    }

    const W: u32 = 1024;
    const H: u32 = 256;

    fn image(gpu: &Gpu, f: impl Fn(u32, u32) -> [f32; 3]) -> ID3D11Texture2D {
        let px: Vec<u16> = (0..W * H).flat_map(|i| { let c = f(i % W, i / W); [half(c[0]), half(c[1]), half(c[2]), half(1.0)] }).collect();
        let t = gpu.texture(W, H, FULL, D3D11_BIND_SHADER_RESOURCE.0 as u32, false).unwrap();
        unsafe { gpu.ctx.UpdateSubresource(&t, 0, None, px.as_ptr() as _, W * 8, 0) };
        t
    }

    /// Lê uma linha, em R, G, B.
    fn line(gpu: &Gpu, t: &ID3D11Texture2D, y: u32) -> Vec<[u8; 3]> {
        let s = gpu.texture(W, H, DXGI_FORMAT_B8G8R8A8_UNORM, 0, true).unwrap();
        unsafe {
            gpu.ctx.CopyResource(&s, t);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            gpu.ctx.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
            let row = std::slice::from_raw_parts((m.pData as *const u8).add((y * m.RowPitch) as usize) as *const [u8; 4], W as usize);
            let out = row.iter().map(|p| [p[2], p[1], p[0]]).collect();
            gpu.ctx.Unmap(&s, 0);
            out
        }
    }

    #[test]
    fn area_de_trabalho_em_hdr_sai_com_as_cores_certas() {
        assert!(compiled().is_some());
        let Ok(gpu) = Gpu::new(None) else { return };
        // O mesmo degradê do preto ao branco, com o branco do Windows em 80, 240 e 480 nits.
        for white in [1.0, 3.0, 6.0] {
            let t = image(&gpu, |x, _| [linear(x / 4) * white, linear(255 - x / 4) * white, 0.0]);
            let got = line(&gpu, &Toner::new(&gpu).convert(&t, (W, H), white).unwrap(), 100);
            for x in 0..W {
                let v = (x / 4) as i32;
                let g = got[x as usize].map(|c| c as i32);
                assert!((g[0] - v).abs() <= 1 && (g[1] - (255 - v)).abs() <= 1 && g[2] == 0, "branco {white}, ponto {x}: {g:?}");
            }
        }
    }

    #[test]
    fn jogo_em_hdr_nao_estoura() {
        let Ok(gpu) = Gpu::new(None) else { return };
        // Do preto a 1200 nits, com o branco do Windows em 240: quatro quintos passam do branco.
        let t = image(&gpu, |x, y| { let v = x as f32 / W as f32 * 15.0; if y < 128 { [v, v, v] } else { [v, v * 0.5, v * 0.25] } });
        let mut toner = Toner::new(&gpu);
        let out = toner.convert(&t, (W, H), 3.0).unwrap();
        assert!((4.8..5.1).contains(&toner.peak), "{}", toner.peak);
        let got = line(&gpu, &out, 10);
        assert!(got.windows(2).all(|w| w[1][0] >= w[0][0]));
        assert!(got.iter().filter(|p| p[0] == 255).count() < 80, "ainda corta os claros");
        // O que não é claro continua igual, e a cor não muda.
        let x = (0.5 * 3.0 / 15.0 * W as f32) as usize;
        assert!((got[x][0] as i32 - 187).abs() <= 2, "{:?}", got[x]);
        let got = line(&gpu, &out, 200);
        for p in got.iter().skip(200) {
            let k = linear(p[1] as u32) / linear(p[0] as u32);
            assert!((k - 0.5).abs() < 0.02, "{p:?}");
        }
    }

    #[test]
    fn brilho_se_ajusta_sem_piscar() {
        let Ok(gpu) = Gpu::new(None) else { return };
        let mut few = vec![0.5; 14_400];
        few[..50].fill(12.0);
        assert_eq!(top(&mut few), 1.0);
        few[..200].fill(12.0);
        assert_eq!(top(&mut few), 12.0);
        // Uma imagem comum e depois uma clara, parada: chega ao brilho dela sozinho, e para.
        let (dark, light) = (image(&gpu, |_, _| [0.4; 3]), image(&gpu, |_, _| [4.0; 3]));
        let mut t = Toner::new(&gpu);
        t.convert(&dark, (W, H), 1.0).unwrap();
        assert_eq!(t.peak, 1.0);
        std::thread::sleep(Duration::from_millis(110));
        t.convert(&light, (W, H), 1.0).unwrap();
        let (begin, mut drawn) = (Instant::now(), 0);
        while begin.elapsed() < Duration::from_millis(1200) {
            drawn += t.settle(&light, (W, H), 1.0).is_some() as u32;
            std::thread::sleep(Duration::from_millis(4));
        }
        assert!((3.9..4.1).contains(&t.peak) && drawn > 0, "{} em {drawn}", t.peak);
        std::thread::sleep(Duration::from_millis(20));
        assert!(t.settle(&light, (W, H), 1.0).is_none());
    }

    #[test]
    fn le_o_branco_dos_monitores() {
        let m = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
        let begin = Instant::now();
        let l = Light::new(m);
        let first = begin.elapsed();
        let begin = Instant::now();
        assert_eq!(Light::new(m).white(), l.white());
        let next = begin.elapsed();
        println!("branco: {:?}, informado: {:?}, em {first:?} e depois {next:?}", l.white(), path(m).and_then(level));
        assert!(l.white().is_none_or(|w| (0.5..=15.0).contains(&w)));
    }
}
