package io.github.blaiddss.blaylive;

import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaCodecList;
import android.media.MediaFormat;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.view.Surface;
import java.nio.ByteBuffer;

/** H.264 pelo chip de vídeo do celular (ou pelo processador), direto da imagem para o motor. */
final class Codificador {
    private static final String AVC = "video/avc";
    final int saida, w, h, fps, alvo;
    final Surface entrada;
    private final MediaCodec codec;
    private final HandlerThread fio = new HandlerThread("codificador");
    private volatile boolean fim;
    volatile int quadros;

    Codificador(int saida, int fonteW, int fonteH, int lado, int fps, boolean cpu, Runnable falhou) throws Exception {
        this.saida = saida;
        MediaCodecInfo info = achar(cpu);
        MediaCodecInfo.VideoCapabilities v = info.getCapabilitiesForType(AVC).getVideoCapabilities();
        int ew = Math.max(2, v.getWidthAlignment()), eh = Math.max(2, v.getHeightAlignment());
        // A imagem segue o formato da tela (em pé ou deitada), sem barras e sem aumentar.
        double k = Math.min(1.0, lado / (double) Math.min(fonteW, fonteH));
        int cw, ch;
        while (true) {
            cw = (int) Math.round(fonteW * k / ew) * ew;
            ch = (int) Math.round(fonteH * k / eh) * eh;
            if (v.isSizeSupported(cw, ch) || Math.min(cw, ch) < 240) break;
            k *= .9;
        }
        int f = fps;
        for (int menos : new int[]{fps, 60, 45, 30}) if (menos <= fps) { f = menos; if (v.areSizeAndRateSupported(cw, ch, menos)) break; }
        this.w = cw; this.h = ch; this.fps = f;
        alvo = v.getBitrateRange().clamp(Blay.bits(saida, cw, ch, f));

        fio.start();
        MediaCodec c = null; Surface s = null; Exception erro = null;
        for (int jeito = 0; jeito < 3 && s == null; jeito++) {
            try {
                c = MediaCodec.createByCodecName(info.getName());
                c.setCallback(new MediaCodec.Callback() {
                    @Override public void onInputBufferAvailable(MediaCodec m, int i) {}
                    @Override public void onOutputFormatChanged(MediaCodec m, MediaFormat x) {
                        for (String n : new String[]{"csd-0", "csd-1"}) {
                            ByteBuffer b = x.getByteBuffer(n);
                            if (b == null || fim) continue;
                            ByteBuffer d = ByteBuffer.allocateDirect(b.remaining());
                            int t = b.remaining();
                            d.put(b.duplicate());
                            Nucleo.cabecalho(Codificador.this.saida, d, 0, t);
                        }
                    }
                    @Override public void onOutputBufferAvailable(MediaCodec m, int i, MediaCodec.BufferInfo b) {
                        if (fim) return;
                        try {
                            ByteBuffer d = m.getOutputBuffer(i);
                            if (d != null && b.size > 0) {
                                if ((b.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0) Nucleo.cabecalho(Codificador.this.saida, d, b.offset, b.size);
                                else { Nucleo.video(Codificador.this.saida, d, b.offset, b.size, b.presentationTimeUs); quadros++; }
                            }
                            m.releaseOutputBuffer(i, false);
                        } catch (IllegalStateException e) { if (!fim) { fim = true; falhou.run(); } }
                    }
                    @Override public void onError(MediaCodec m, MediaCodec.CodecException e) {
                        Nucleo.anotar("codificador: " + e.getDiagnosticInfo());
                        if (fim) return;
                        // Solto já: quem estiver entregando um quadro a um codificador morto esperaria para sempre.
                        fim = true;
                        m.release();
                        falhou.run();
                    }
                }, new Handler(fio.getLooper()));
                c.configure(formato(jeito, info), null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
                s = c.createInputSurface();
            } catch (Exception e) { erro = e; if (c != null) c.release(); }
        }
        if (s == null) { fio.quitSafely(); throw erro; }
        codec = c; entrada = s;
        Nucleo.formato(saida, w, h, this.fps);
        codec.start();
    }

    /** Cada jeito pede menos do codificador: nem todo celular aceita tudo. */
    private MediaFormat formato(int jeito, MediaCodecInfo info) {
        MediaFormat f = MediaFormat.createVideoFormat(AVC, w, h);
        f.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
        f.setInteger(MediaFormat.KEY_BIT_RATE, alvo);
        f.setInteger(MediaFormat.KEY_FRAME_RATE, fps);
        f.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 2);
        if (jeito < 2) {
            f.setInteger(MediaFormat.KEY_PRIORITY, 0);
            f.setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0);
            f.setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709);
            f.setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO);
            f.setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED);
        }
        if (jeito == 0) {
            f.setInteger(MediaFormat.KEY_LATENCY, 1);
            int modo = saida == Nucleo.LIVE ? MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR : MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_VBR;
            if (info.getCapabilitiesForType(AVC).getEncoderCapabilities().isBitrateModeSupported(modo)) f.setInteger(MediaFormat.KEY_BITRATE_MODE, modo);
        }
        return f;
    }

    private static MediaCodecInfo achar(boolean cpu) throws Exception {
        MediaCodecInfo outro = null;
        for (MediaCodecInfo i : new MediaCodecList(MediaCodecList.REGULAR_CODECS).getCodecInfos()) {
            if (!i.isEncoder() || i.isAlias()) continue;
            for (String t : i.getSupportedTypes()) if (t.equalsIgnoreCase(AVC)) {
                if (i.isSoftwareOnly() == cpu) return i;
                outro = i;
            }
        }
        if (outro == null) throw new Exception(Blay.tr("este celular não codifica H.264", "this phone cannot encode H.264"));
        return outro;
    }

    private void ajustar(String k, int v) {
        Bundle b = new Bundle();
        b.putInt(k, v);
        try { codec.setParameters(b); } catch (IllegalStateException ignored) {}
    }

    void completo() { ajustar(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0); }
    void bits(int b) { ajustar(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, b); }

    void fechar() {
        fim = true;
        try { codec.stop(); } catch (IllegalStateException ignored) {}
        codec.release();
        entrada.release();
        fio.quitSafely();
    }
}