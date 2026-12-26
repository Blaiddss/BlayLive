//! Codificação H.264 pela Media Foundation: chip de vídeo da GPU (AMF/QuickSync/NVENC,
//! através do driver) ou processador.
use crate::gfx::Gpu;
use std::mem::ManuallyDrop;
use windows::core::{Interface, Result, GUID};
use windows::Win32::Foundation::{E_FAIL, LUID};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct VideoConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
}

/// Um quadro H.264 pronto (NALs com prefixo de tamanho, formato do MP4).
pub struct Packet {
    pub data: Vec<u8>,
    pub key: bool,
    /// Microssegundos.
    pub pts: u64,
}

pub struct Encoder {
    mft: IMFTransform,
    events: Option<IMFMediaEventGenerator>,
    codec: Option<ICodecAPI>,
    staging: Option<ID3D11Texture2D>,
    _manager: Option<IMFDXGIDeviceManager>,
    gpu: Gpu,
    cfg: VideoConfig,
    ids: (u32, u32),
    provides: bool,
    out_size: u32,
    credits: u32,
    pub in_flight: u32,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
}

fn pack(a: u32, b: u32) -> u64 {
    ((a as u64) << 32) | b as u64
}

fn var_u32(v: u32) -> VARIANT {
    VARIANT::from(v)
}

fn var_bool(v: bool) -> VARIANT {
    VARIANT::from(v)
}

unsafe fn find(hardware: Option<(u32, i32)>) -> Result<Vec<IMFActivate>> {
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let mut attrs = None;
    MFCreateAttributes(&mut attrs, 1)?;
    let attrs = attrs.unwrap();
    let flags = if let Some((lo, hi)) = hardware {
        let luid = LUID {
            LowPart: lo,
            HighPart: hi,
        };
        let bytes = std::slice::from_raw_parts(&luid as *const _ as *const u8, 8);
        attrs.SetBlob(&MFT_ENUM_ADAPTER_LUID, bytes)?;
        MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER
    } else {
        MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER
    };
    let (mut list, mut n) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0u32);
    MFTEnum2(
        MFT_CATEGORY_VIDEO_ENCODER,
        flags,
        None,
        Some(&output),
        &attrs,
        &mut list,
        &mut n,
    )?;
    let mut out = Vec::new();
    for i in 0..n as usize {
        if let Some(a) = std::ptr::read(list.add(i)) {
            out.push(a);
        }
    }
    CoTaskMemFree(Some(list as *const _));
    Ok(out)
}

/// A placa tem codificador H.264 por hardware?
pub fn has_hardware(luid: (u32, i32)) -> bool {
    unsafe { find(Some(luid)).is_ok_and(|v| !v.is_empty()) }
}

impl Encoder {
    pub fn new(gpu: &Gpu, hardware: Option<(u32, i32)>, cfg: VideoConfig) -> Result<Self> {
        let mut last = windows::core::Error::from_hresult(E_FAIL);
        for act in unsafe { find(hardware)? } {
            match unsafe { Self::open(gpu, &act, hardware.is_some(), cfg) } {
                Ok(e) => return Ok(e),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    unsafe fn open(gpu: &Gpu, act: &IMFActivate, hw: bool, cfg: VideoConfig) -> Result<Self> {
        let mft: IMFTransform = act.ActivateObject()?;
        let mut manager = None;
        let mut events = None;
        if hw {
            let attrs = mft.GetAttributes()?;
            if attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0 {
                attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                events = Some(mft.cast::<IMFMediaEventGenerator>()?);
            }
            let (mut token, mut m) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut m)?;
            let m = m.unwrap();
            m.ResetDevice(&gpu.device, token)?;
            mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, m.as_raw() as usize)?;
            manager = Some(m);
        }
        let mut ids = ([0u32; 1], [0u32; 1]);
        let _ = mft.GetStreamIDs(&mut ids.0, &mut ids.1);
        let ids = (ids.0[0], ids.1[0]);

        // Ajustes de baixa latência. Cada driver aceita um conjunto diferente, então as
        // recusas são ignoradas.
        let codec: Option<ICodecAPI> = mft.cast().ok();
        let set = |k: &GUID, v: VARIANT| {
            if let Some(c) = &codec {
                let _ = c.SetValue(k, &v);
            }
        };
        set(
            &CODECAPI_AVEncCommonRateControlMode,
            var_u32(eAVEncCommonRateControlMode_CBR.0 as u32),
        );
        set(&CODECAPI_AVEncCommonMeanBitRate, var_u32(cfg.bitrate));
        set(&CODECAPI_AVEncCommonMaxBitRate, var_u32(cfg.bitrate));
        set(&CODECAPI_AVEncMPVGOPSize, var_u32(cfg.fps * 2));
        set(&CODECAPI_AVEncMPVDefaultBPictureCount, var_u32(0));
        // Acima de 1080p60 a placa precisa trabalhar em vários quadros ao mesmo tempo para dar
        // conta (1440p sobe de 80 para 120 fps em uma Radeon integrada), ao custo de uns 30 ms.
        let heavy = cfg.width as u64 * cfg.height as u64 * cfg.fps as u64 > 130_000_000;
        set(&CODECAPI_AVLowLatencyMode, var_bool(!(hw && heavy)));
        if !hw {
            // Prioriza velocidade para o processador dar conta.
            set(&CODECAPI_AVEncCommonQualityVsSpeed, var_u32(20));
        }

        let common = |t: &IMFMediaType| -> Result<()> {
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, pack(cfg.width, cfg.height))?;
            t.SetUINT64(&MF_MT_FRAME_RATE, pack(cfg.fps, 1))?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
            t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
            t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)
        };
        let out = MFCreateMediaType()?;
        common(&out)?;
        out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, cfg.bitrate)?;
        out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        if mft.SetOutputType(ids.1, &out, 0).is_err() {
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
            mft.SetOutputType(ids.1, &out, 0)?;
        }
        let input = MFCreateMediaType()?;
        common(&input)?;
        input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        mft.SetInputType(ids.0, &input, 0)?;

        let info = mft.GetOutputStreamInfo(ids.1)?;
        let provides = info.dwFlags
            & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0)
                as u32
            != 0;
        let staging = if hw {
            None
        } else {
            Some(gpu.texture(cfg.width, cfg.height, DXGI_FORMAT_NV12, 0, true)?)
        };
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        Ok(Self {
            mft,
            events,
            codec,
            staging,
            _manager: manager,
            gpu: gpu.clone(),
            cfg,
            ids,
            provides,
            out_size: info.cbSize.max(cfg.width * cfg.height * 3 / 2),
            credits: 0,
            in_flight: 0,
            sps: vec![],
            pps: vec![],
        })
    }

    pub fn force_key(&self) {
        if let Some(c) = &self.codec {
            unsafe {
                let _ = c.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &var_u32(1));
            }
        }
    }

    pub fn set_bitrate(&self, bps: u32) {
        if let Some(c) = &self.codec {
            unsafe {
                let _ = c.SetValue(&CODECAPI_AVEncCommonMaxBitRate, &var_u32(bps));
                let _ = c.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &var_u32(bps));
            }
        }
    }

    /// O codificador consegue receber mais um quadro agora?
    pub fn ready(&self) -> bool {
        self.events.is_none() || self.credits > 0
    }

    pub fn push(&mut self, nv12: &ID3D11Texture2D, pts_us: u64) -> Result<()> {
        unsafe {
            let buffer = if let Some(staging) = &self.staging {
                self.read_back(nv12, staging)?
            } else {
                let b = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, nv12, 0, false)?;
                b.SetCurrentLength(b.cast::<IMF2DBuffer>()?.GetContiguousLength()?)?;
                b
            };
            let s = MFCreateSample()?;
            s.AddBuffer(&buffer)?;
            s.SetSampleTime(pts_us as i64 * 10)?;
            s.SetSampleDuration(10_000_000 / self.cfg.fps as i64)?;
            self.mft.ProcessInput(self.ids.0, &s, 0)?;
        }
        self.credits = self.credits.saturating_sub(1);
        self.in_flight += 1;
        Ok(())
    }

    /// Copia o quadro da GPU para a memória do processador.
    unsafe fn read_back(
        &self,
        tex: &ID3D11Texture2D,
        staging: &ID3D11Texture2D,
    ) -> Result<IMFMediaBuffer> {
        let (w, h) = (self.cfg.width as usize, self.cfg.height as usize);
        let size = w * h * 3 / 2;
        let buffer = MFCreateMemoryBuffer(size as u32)?;
        self.gpu.ctx.CopyResource(staging, tex);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        self.gpu
            .ctx
            .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let mut dst = std::ptr::null_mut();
        let locked = buffer.Lock(&mut dst, None, None);
        if locked.is_ok() {
            for y in 0..h * 3 / 2 {
                std::ptr::copy_nonoverlapping(
                    (map.pData as *const u8).add(y * map.RowPitch as usize),
                    dst.add(y * w),
                    w,
                );
            }
            buffer.Unlock()?;
        }
        self.gpu.ctx.Unmap(staging, 0);
        locked?;
        buffer.SetCurrentLength(size as u32)?;
        Ok(buffer)
    }

    /// Recolhe os quadros que já ficaram prontos, sem esperar.
    pub fn drain(&mut self, out: &mut Vec<Packet>) -> Result<()> {
        if let Some(ev) = self.events.clone() {
            while let Ok(e) = unsafe { ev.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                let kind = MF_EVENT_TYPE(unsafe { e.GetType()? } as i32);
                if kind == METransformNeedInput {
                    self.credits += 1;
                } else if kind == METransformHaveOutput {
                    self.pull(out)?;
                }
            }
        } else {
            while self.pull(out)? {}
        }
        Ok(())
    }

    fn pull(&mut self, out: &mut Vec<Packet>) -> Result<bool> {
        unsafe {
            let own = if self.provides {
                None
            } else {
                let s = MFCreateSample()?;
                s.AddBuffer(&MFCreateMemoryBuffer(self.out_size)?)?;
                Some(s)
            };
            let mut buf = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: self.ids.1,
                pSample: ManuallyDrop::new(own),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            }];
            let mut status = 0;
            let r = self.mft.ProcessOutput(0, &mut buf, &mut status);
            let sample = ManuallyDrop::take(&mut buf[0].pSample);
            drop(ManuallyDrop::take(&mut buf[0].pEvents));
            match r {
                Ok(()) => {}
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(false),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    let t = self.mft.GetOutputAvailableType(self.ids.1, 0)?;
                    self.mft.SetOutputType(self.ids.1, &t, 0)?;
                    return Ok(true);
                }
                Err(e) => return Err(e),
            }
            self.in_flight = self.in_flight.saturating_sub(1);
            let Some(sample) = sample else { return Ok(true) };
            let pts = (sample.GetSampleTime()?.max(0) / 10) as u64;
            let b = sample.ConvertToContiguousBuffer()?;
            let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
            b.Lock(&mut p, None, Some(&mut n))?;
            let raw = std::slice::from_raw_parts(p, n as usize).to_vec();
            b.Unlock()?;
            if self.sps.is_empty() {
                self.header_from_type();
            }
            let mut data = Vec::with_capacity(raw.len() + 16);
            let mut key = false;
            for nal in annexb(&raw) {
                match nal[0] & 31 {
                    7 => self.sps = no_reorder(nal),
                    8 => self.pps = nal.to_vec(),
                    t @ (1 | 5) => {
                        key |= t == 5;
                        data.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                        data.extend_from_slice(nal);
                    }
                    _ => {}
                }
            }
            if !data.is_empty() {
                out.push(Packet { data, key, pts });
            }
            Ok(true)
        }
    }

    /// Alguns drivers entregam SPS/PPS só no tipo de saída, e não junto do vídeo.
    unsafe fn header_from_type(&mut self) {
        let Ok(t) = self.mft.GetOutputCurrentType(self.ids.1) else {
            return;
        };
        let n = t.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER).unwrap_or(0);
        let mut blob = vec![0u8; n as usize];
        if n > 0 && t.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut blob, None).is_ok() {
            for nal in annexb(&blob) {
                match nal[0] & 31 {
                    7 => self.sps = no_reorder(nal),
                    8 => self.pps = nal.to_vec(),
                    _ => {}
                }
            }
        }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            if self._manager.is_some() {
                let _ = self.mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, 0);
            }
            if let Ok(s) = self.mft.cast::<IMFShutdown>() {
                let _ = s.Shutdown();
            }
        }
    }
}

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
fn no_reorder(nal: &[u8]) -> Vec<u8> {
    add_restriction(nal).unwrap_or_else(|| nal.to_vec())
}

fn add_restriction(nal: &[u8]) -> Option<Vec<u8>> {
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
/// Codificador AAC do Windows: recebe PCM 48 kHz estéreo e devolve quadros de 1024 amostras.
pub struct Aac {
    mft: IMFTransform,
}

pub const AAC_CONFIG: [u8; 2] = [0x11, 0x90]; // AAC-LC, 48 kHz, 2 canais

impl Aac {
    pub fn new() -> Result<Self> {
        unsafe {
            let info = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Audio,
                guidSubtype: MFAudioFormat_AAC,
            };
            let (mut list, mut n) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0u32);
            MFTEnumEx(
                MFT_CATEGORY_AUDIO_ENCODER,
                MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                None,
                Some(&info),
                &mut list,
                &mut n,
            )?;
            let mut first = None;
            for i in 0..n as usize {
                let a = std::ptr::read(list.add(i));
                first = first.or(a);
            }
            CoTaskMemFree(Some(list as *const _));
            let act = first.ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))?;
            let mft: IMFTransform = act.ActivateObject()?;
            let common = |t: &IMFMediaType| -> Result<()> {
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48000)?;
                t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
            };
            let i = MFCreateMediaType()?;
            common(&i)?;
            i.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            i.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            i.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 192_000)?;
            let o = MFCreateMediaType()?;
            common(&o)?;
            o.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
            o.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000)?; // 192 kbps
            mft.SetInputType(0, &i, 0)?;
            mft.SetOutputType(0, &o, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            Ok(Self { mft })
        }
    }

    pub fn encode(&mut self, pcm: &[i16], out: &mut Vec<Vec<u8>>) -> Result<()> {
        unsafe {
            let bytes = std::mem::size_of_val(pcm);
            let b = MFCreateMemoryBuffer(bytes as u32)?;
            let mut p = std::ptr::null_mut();
            b.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(pcm.as_ptr() as *const u8, p, bytes);
            b.Unlock()?;
            b.SetCurrentLength(bytes as u32)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&b)?;
            s.SetSampleTime(0)?;
            s.SetSampleDuration(pcm.len() as i64 / 2 * 10_000_000 / 48000)?;
            self.mft.ProcessInput(0, &s, 0)?;
            loop {
                let s = MFCreateSample()?;
                s.AddBuffer(&MFCreateMemoryBuffer(8192)?)?;
                let mut buf = [MFT_OUTPUT_DATA_BUFFER {
                    pSample: ManuallyDrop::new(Some(s)),
                    ..Default::default()
                }];
                let mut st = 0;
                let r = self.mft.ProcessOutput(0, &mut buf, &mut st);
                let sample = ManuallyDrop::take(&mut buf[0].pSample);
                drop(ManuallyDrop::take(&mut buf[0].pEvents));
                match r {
                    Ok(()) => {}
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                    Err(e) => return Err(e),
                }
                let Some(sample) = sample else { return Ok(()) };
                let b = sample.ConvertToContiguousBuffer()?;
                let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
                b.Lock(&mut p, None, Some(&mut n))?;
                out.push(std::slice::from_raw_parts(p, n as usize).to_vec());
                b.Unlock()?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ajustes de cada caso do `mede_codificador`, em variáveis BLAY_*.
    fn tune(k: &str) -> Option<u32> {
        std::env::var(format!("BLAY_{k}")).ok()?.parse().ok()
    }

    #[test]
    fn separa_nals() {
        let d = [
            0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 9, 0, 7,
        ];
        assert_eq!(
            annexb(&d),
            vec![&[0x67, 1, 2][..], &[0x68, 3][..], &[0x65, 9, 0, 7][..]]
        );
    }

    #[test]
    fn avisa_que_nao_reordena() {
        // Main 1280x720, 1 referência: sem VUI.
        let sem = [0x67, 77, 0, 31, 0b1101_1010, 1, 0b0100_0000, 0b0001_0110, 0b1110_0100];
        let novo = no_reorder(&sem);
        assert_ne!(novo, sem);
        assert_eq!(novo[..4], sem[..4]);
        // Já com o aviso, não muda mais.
        assert_eq!(add_restriction(&novo), None);
        assert_eq!(no_reorder(&novo), novo);
        // Cabeçalho cortado ou estranho: devolve igual.
        assert_eq!(no_reorder(&sem[..5]), sem[..5]);
        assert!(!novo.windows(3).any(|w| w[0] == 0 && w[1] == 0 && w[2] < 3));
    }

    /// Cena de jogo de mentira: fundo cheio de detalhe andando, objetos e um painel parado.
    fn scene(w: usize, h: usize, frames: usize) -> Vec<Vec<u8>> {
        let rnd = |x: usize, y: usize| {
            let v = (x as u32).wrapping_mul(374_761_393).wrapping_add((y as u32).wrapping_mul(668_265_263));
            let v = (v ^ (v >> 13)).wrapping_mul(1_274_126_177);
            ((v ^ (v >> 16)) & 255) as f32
        };
        let noise = |x: f32, y: f32| {
            let (i, j) = (x.floor(), y.floor());
            let (f, g) = (x - i, y - j);
            let (i, j) = (i as usize, j as usize);
            let a = rnd(i, j) * (1.0 - f) + rnd(i + 1, j) * f;
            let b = rnd(i, j + 1) * (1.0 - f) + rnd(i + 1, j + 1) * f;
            a * (1.0 - g) + b * g
        };
        let (tw, th) = (w + frames * 7 + 2, h + frames * 2 + 2);
        let big: Vec<u8> = (0..tw * th)
            .map(|i| {
                let (x, y) = ((i % tw) as f32, (i / tw) as f32);
                (0.45 * noise(x / 90.0, y / 90.0) + 0.27 * noise(x / 23.0, y / 23.0) + 0.17 * noise(x / 6.0, y / 6.0) + 0.11 * noise(x / 2.0, y / 2.0)) as u8
            })
            .collect();
        (0..frames)
            .map(|t| {
                let mut f = vec![0u8; w * h * 3 / 2];
                for y in 0..h {
                    let o = (y + t * 2) * tw + t * 7;
                    for x in 0..w {
                        f[y * w + x] = 16 + (big[o + x] as u32 * 219 / 255) as u8;
                    }
                }
                for y in 0..h / 2 {
                    for x in 0..w / 2 {
                        let v = big[(y * 2 + t * 2) * tw + x * 2 + t * 7] as i32;
                        f[w * h + y * w + x * 2] = (128 + (v - 128) / 3) as u8;
                        f[w * h + y * w + x * 2 + 1] = (128 - (v - 128) / 4) as u8;
                    }
                }
                for k in 0..14usize {
                    let (cx, cy) = ((k * 211 + t * (5 + k)) % w, (k * 137 + t * (2 + k % 5)) % h);
                    for y in cy..(cy + 70).min(h) {
                        for x in cx..(cx + 70).min(w) {
                            f[y * w + x] = if (x - cx) / 7 % 2 == (y - cy) / 7 % 2 { 210 } else { 60 };
                        }
                    }
                }
                for y in 40..170 {
                    for x in 40..560 {
                        f[y * w + x] = if y % 22 > 6 && rnd(x / 3, y / 3) > 140.0 { 235 } else { 24 };
                    }
                }
                f
            })
            .collect()
    }

    fn upload(gpu: &Gpu, w: u32, h: u32, px: &[u8], bind: u32) -> ID3D11Texture2D {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_NV12,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT, BindFlags: bind, CPUAccessFlags: 0, MiscFlags: 0,
        };
        let data = D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr() as *const _, SysMemPitch: w, SysMemSlicePitch: px.len() as u32 };
        let mut t = None;
        unsafe { gpu.device.CreateTexture2D(&desc, Some(&data), Some(&mut t)).unwrap() };
        t.unwrap()
    }

    /// Abre o vídeo com o decodificador do Windows e devolve os quadros em NV12.
    fn decode(sps: &[u8], pps: &[u8], packets: &[Packet], w: usize, h: usize, each: &mut dyn FnMut(usize, &[u8], usize, usize)) {
        unsafe {
            let info = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
            let (mut list, mut n) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0u32);
            MFTEnumEx(MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_SYNCMFT, Some(&info), None, &mut list, &mut n).unwrap();
            let mft: IMFTransform = std::ptr::read(list).unwrap().ActivateObject().unwrap();
            let i = MFCreateMediaType().unwrap();
            i.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).unwrap();
            i.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264).unwrap();
            i.SetUINT64(&MF_MT_FRAME_SIZE, pack(w as u32, h as u32)).unwrap();
            mft.SetInputType(0, &i, 0).unwrap();
            let nv12 = |mft: &IMFTransform| {
                for k in 0.. {
                    let t = mft.GetOutputAvailableType(0, k).unwrap();
                    if t.GetGUID(&MF_MT_SUBTYPE).unwrap() == MFVideoFormat_NV12 {
                        mft.SetOutputType(0, &t, 0).unwrap();
                        let s = t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap();
                        return ((s >> 32) as usize, s as u32 as usize);
                    }
                }
                unreachable!()
            };
            let mut size = nv12(&mft);
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0).unwrap();
            let mut count = 0;
            let mut pull = |size: &mut (usize, usize)| loop {
                let s = MFCreateSample().unwrap();
                s.AddBuffer(&MFCreateMemoryBuffer((size.0 * size.1 * 3 / 2).max(4_000_000) as u32).unwrap()).unwrap();
                let mut buf = [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(Some(s)), ..Default::default() }];
                let mut st = 0;
                let r = mft.ProcessOutput(0, &mut buf, &mut st);
                let s = ManuallyDrop::take(&mut buf[0].pSample);
                match r {
                    Ok(()) => {
                        let b = s.unwrap().ConvertToContiguousBuffer().unwrap();
                        let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
                        b.Lock(&mut p, None, Some(&mut n)).unwrap();
                        each(count, std::slice::from_raw_parts(p, n as usize), size.0, size.1);
                        count += 1;
                        b.Unlock().unwrap();
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => *size = nv12(&mft),
                    Err(_) => return,
                }
            };
            for (k, p) in packets.iter().enumerate() {
                let mut d = Vec::new();
                if p.key {
                    for x in [sps, pps] {
                        d.extend([0, 0, 0, 1]);
                        d.extend(x);
                    }
                }
                let mut at = 0;
                while at < p.data.len() {
                    let n = u32::from_be_bytes(p.data[at..at + 4].try_into().unwrap()) as usize;
                    d.extend([0, 0, 0, 1]);
                    d.extend(&p.data[at + 4..at + 4 + n]);
                    at += 4 + n;
                }
                let b = MFCreateMemoryBuffer(d.len() as u32).unwrap();
                let mut q = std::ptr::null_mut();
                b.Lock(&mut q, None, None).unwrap();
                std::ptr::copy_nonoverlapping(d.as_ptr(), q, d.len());
                b.Unlock().unwrap();
                b.SetCurrentLength(d.len() as u32).unwrap();
                let s = MFCreateSample().unwrap();
                s.AddBuffer(&b).unwrap();
                s.SetSampleTime(k as i64 * 166_667).unwrap();
                while mft.ProcessInput(0, &s, 0).is_err() {
                    pull(&mut size);
                }
                pull(&mut size);
            }
            let _ = mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
            pull(&mut size);
        }
    }

    /// Custo e qualidade de cada ajuste do codificador da placa.
    #[test]
    #[ignore]
    fn mede_codificador() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL).unwrap();
        }
        let a = crate::gfx::adapters().into_iter().find(|a| has_hardware(a.luid)).unwrap();
        println!("{}", a.name);
        let gpu = Gpu::new(Some(a.luid)).unwrap();
        let (w, h, n) = (1920u32, 1080u32, 45usize);
        let frames = scene(w as usize, h as usize, n);
        let order: Vec<usize> = (0..240).map(|i| { let k = i % (2 * n - 2); if k < n { k } else { 2 * n - 2 - k } }).collect();
        let cases = std::env::var("BLAY_CASOS").unwrap_or("60fps=;30fps-repete=REP:2;30fps-pula=REP:2,PULA:1;30fps-pula-2x=REP:2,PULA:1,KBPS:16000".into());
        for case in cases.split(';') {
            let (name, sets) = case.split_once('=').unwrap();
            for k in ["REP", "PULA", "KBPS"] {
                std::env::remove_var(format!("BLAY_{k}"));
            }
            for (k, v) in sets.split(',').filter_map(|s| s.split_once(':')) {
                std::env::set_var(format!("BLAY_{k}"), v);
            }
            let tex: Vec<_> = frames.iter().map(|f| upload(&gpu, w, h, f, D3D11_BIND_RENDER_TARGET.0 as u32)).collect();
            let cfg = VideoConfig { width: w, height: h, fps: 60, bitrate: tune("KBPS").unwrap_or(8000) * 1000 };
            // REP = quantas vezes cada imagem se repete; PULA = não manda as repetidas.
            let rep = tune("REP").unwrap_or(1) as usize;
            let order: Vec<(usize, usize)> = (0..240).map(|i| (i, order[i / rep])).filter(|(i, _)| tune("PULA").is_none() || i % rep == 0).collect();
            let mut enc = Encoder::new(&gpu, Some(a.luid), cfg).unwrap();
            let mut out = Vec::new();
            let run = |enc: &mut Encoder, out: &mut Vec<Packet>, depth: u32| {
                let begin = std::time::Instant::now();
                let mut lat = 0.0;
                for (i, k) in order.iter() {
                    enc.drain(out).unwrap();
                    while !enc.ready() || enc.in_flight >= depth {
                        std::thread::sleep(std::time::Duration::from_micros(200));
                        enc.drain(out).unwrap();
                    }
                    enc.push(&tex[*k], *i as u64 * 16_667).unwrap();
                }
                while enc.in_flight > 0 && begin.elapsed().as_secs() < 20 {
                    std::thread::sleep(std::time::Duration::from_micros(200));
                    enc.drain(out).unwrap();
                }
                lat += begin.elapsed().as_secs_f64();
                lat
            };
            let secs = run(&mut enc, &mut out, 4);
            let got = out.len();
            let bytes: usize = out.iter().map(|p| p.data.len()).sum();
            let (mut mse, mut worst, mut count) = (0f64, 0f64, 0);
            decode(&enc.sps, &enc.pps, &out, w as usize, h as usize, &mut |i, d, sw, _| {
                if i < 30 || i % if rep > 1 { 3 } else { 4 } != 0 { return; }
                let src = &frames[order[i].1];
                let mut e = 0u64;
                for y in 0..h as usize {
                    for x in 0..w as usize {
                        let v = src[y * w as usize + x] as i64 - d[y * sw + x] as i64;
                        e += (v * v) as u64;
                    }
                }
                let e = e as f64 / (w * h) as f64;
                mse += e;
                worst = worst.max(e);
                count += 1;
            });
            let psnr = |m: f64| 10.0 * (65025.0 / m.max(0.01)).log10();
            println!("{name:<12} {:>5.0} fps no maximo = {:>4.1}% do chip a 60 | {:>5.2} Mbps | PSNR {:.2} dB, pior {:.2} | {got} quadros, perfil {} nivel {}",
                got as f64 / secs, 6000.0 * secs / got as f64, bytes as f64 * 8.0 / 4.0 / 1e6, psnr(mse / count.max(1) as f64), psnr(worst), enc.sps[1], enc.sps[3]);
        }
    }
}