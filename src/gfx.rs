//! Direct3D 11: escolha da placa de vídeo e o conversor/redimensionador feito pela própria GPU.
use windows::core::{Interface, Result};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Win32::Foundation::{HMODULE, LUID, RECT};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;

#[derive(Clone, Debug, PartialEq)]
pub struct Adapter {
    pub name: String,
    pub luid: (u32, i32),
    /// Placa dedicada (memória própria) ou integrada ao processador.
    pub dedicated: bool,
}

/// Placas de vídeo reais (ignora adaptadores virtuais e o renderizador por software).
pub fn adapters() -> Vec<Adapter> {
    let mut out: Vec<Adapter> = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return out;
        };
        let mut i = 0;
        while let Ok(a) = factory.EnumAdapters1(i) {
            i += 1;
            let Ok(d) = a.GetDesc1() else { continue };
            if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let name = String::from_utf16_lossy(&d.Description);
            let name = name.trim_end_matches('\0').trim().to_string();
            let luid = (d.AdapterLuid.LowPart, d.AdapterLuid.HighPart);
            // Drivers de tela virtual (Parsec etc.) repetem a mesma placa na lista.
            if !out.iter().any(|o| o.name == name) {
                out.push(Adapter {
                    name,
                    luid,
                    dedicated: d.DedicatedVideoMemory > 1 << 30,
                });
            }
        }
    }
    out
}

#[derive(Clone)]
pub struct Gpu {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub vdevice: ID3D11VideoDevice,
    pub vctx: ID3D11VideoContext1,
    pub winrt: IDirect3DDevice,
}

impl Gpu {
    pub fn new(luid: Option<(u32, i32)>) -> Result<Self> {
        unsafe {
            let mut adapter: Option<IDXGIAdapter> = None;
            if let Some((lo, hi)) = luid {
                let f: IDXGIFactory4 = CreateDXGIFactory1()?;
                adapter = f
                    .EnumAdapterByLuid(LUID {
                        LowPart: lo,
                        HighPart: hi,
                    })
                    .ok();
            }
            let kind = if adapter.is_some() {
                D3D_DRIVER_TYPE_UNKNOWN
            } else {
                D3D_DRIVER_TYPE_HARDWARE
            };
            let (mut device, mut ctx) = (None, None);
            D3D11CreateDevice(
                adapter.as_ref(),
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )?;
            let (device, ctx) = (device.unwrap(), ctx.unwrap());
            // O codificador usa o mesmo dispositivo em outra thread.
            let _ = device
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            let dxgi: IDXGIDevice = device.cast()?;
            let winrt = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
            Ok(Self {
                vdevice: device.cast()?,
                vctx: ctx.cast()?,
                device,
                ctx,
                winrt,
            })
        }
    }

    /// O driver reiniciou ou a placa saiu: tudo feito com ela precisa ser refeito.
    pub fn lost(&self) -> bool {
        unsafe { self.device.GetDeviceRemovedReason() }.is_err()
    }

    pub fn texture(
        &self,
        w: u32,
        h: u32,
        format: DXGI_FORMAT,
        bind: u32,
        staging: bool,
    ) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: if staging {
                D3D11_USAGE_STAGING
            } else {
                D3D11_USAGE_DEFAULT
            },
            BindFlags: bind,
            CPUAccessFlags: if staging {
                D3D11_CPU_ACCESS_READ.0 as u32
            } else {
                0
            },
            MiscFlags: 0,
        };
        let mut t = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut t))? };
        Ok(t.unwrap())
    }
}

/// Redimensiona (mantendo a proporção, com barras pretas) e converte de cor usando o
/// bloco de vídeo da GPU. Não gasta CPU nem shaders 3D do jogo.
pub struct Scaler {
    gpu: Gpu,
    out: (u32, u32),
    yuv: bool,
    input: Option<(u32, u32)>,
    parts: Option<(ID3D11VideoProcessorEnumerator, ID3D11VideoProcessor)>,
}

impl Scaler {
    pub fn new(gpu: &Gpu, w: u32, h: u32, yuv: bool) -> Self {
        Self {
            gpu: gpu.clone(),
            out: (w, h),
            yuv,
            input: None,
            parts: None,
        }
    }

    pub fn convert(
        &mut self,
        src: &ID3D11Texture2D,
        content: (u32, u32),
        dst: &ID3D11Texture2D,
    ) -> Result<()> {
        unsafe {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            src.GetDesc(&mut d);
            let size = (d.Width, d.Height);
            if self.input != Some(size) || self.parts.is_none() {
                self.setup(size)?;
            }
            let (penum, vp) = self.parts.as_ref().unwrap();
            let (cw, ch) = (
                content.0.clamp(1, d.Width) as f64,
                content.1.clamp(1, d.Height) as f64,
            );
            let (ow, oh) = (self.out.0 as f64, self.out.1 as f64);
            let k = (ow / cw).min(oh / ch);
            let even = |v: f64| ((v / 2.0).round() * 2.0) as i32;
            let (w, h) = (even(cw * k).max(2), even(ch * k).max(2));
            let (x, y) = (even((ow - w as f64) / 2.0), even((oh - h as f64) / 2.0));
            let from = RECT {
                left: 0,
                top: 0,
                right: cw as i32,
                bottom: ch as i32,
            };
            let to = RECT {
                left: x,
                top: y,
                right: (x + w).min(self.out.0 as i32),
                bottom: (y + h).min(self.out.1 as i32),
            };
            let vctx = &self.gpu.vctx;
            vctx.VideoProcessorSetStreamSourceRect(vp, 0, true, Some(&from));
            vctx.VideoProcessorSetStreamDestRect(vp, 0, true, Some(&to));

            let mut iv = None;
            let ivd = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: 0,
                    },
                },
            };
            self.gpu
                .vdevice
                .CreateVideoProcessorInputView(src, penum, &ivd, Some(&mut iv))?;
            let mut ov = None;
            let ovd = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
            };
            self.gpu
                .vdevice
                .CreateVideoProcessorOutputView(dst, penum, &ovd, Some(&mut ov))?;
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: std::mem::ManuallyDrop::new(iv),
                ..Default::default()
            };
            // Sem `clone`: a cópia prenderia a imagem na memória da placa para sempre.
            let r = vctx.VideoProcessorBlt(vp, ov.as_ref().unwrap(), 0, std::slice::from_ref(&stream));
            std::mem::ManuallyDrop::drop(&mut stream.pInputSurface);
            r
        }
    }

    unsafe fn setup(&mut self, input: (u32, u32)) -> Result<()> {
        let rate = DXGI_RATIONAL {
            Numerator: 60,
            Denominator: 1,
        };
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: input.0,
            InputHeight: input.1,
            OutputFrameRate: rate,
            OutputWidth: self.out.0,
            OutputHeight: self.out.1,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        let penum = self.gpu.vdevice.CreateVideoProcessorEnumerator(&desc)?;
        let vp = self.gpu.vdevice.CreateVideoProcessor(&penum, 0)?;
        let v = &self.gpu.vctx;
        v.VideoProcessorSetStreamFrameFormat(&vp, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
        v.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
        v.VideoProcessorSetStreamColorSpace1(&vp, 0, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
        v.VideoProcessorSetOutputColorSpace1(
            &vp,
            if self.yuv {
                DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709
            } else {
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709
            },
        );
        let black = D3D11_VIDEO_COLOR {
            Anonymous: D3D11_VIDEO_COLOR_0 {
                RGBA: D3D11_VIDEO_COLOR_RGBA {
                    R: 0.0,
                    G: 0.0,
                    B: 0.0,
                    A: 1.0,
                },
            },
        };
        v.VideoProcessorSetOutputBackgroundColor(&vp, false, &black);
        self.input = Some(input);
        self.parts = Some((penum, vp));
        Ok(())
    }
}
