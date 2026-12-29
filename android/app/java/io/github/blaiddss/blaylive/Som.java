package io.github.blaiddss.blaylive;

import android.annotation.SuppressLint;
import android.content.pm.PackageManager;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioPlaybackCaptureConfiguration;
import android.media.AudioRecord;
import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaFormat;
import android.media.projection.MediaProjection;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayDeque;
import java.util.HashSet;
import java.util.Set;

/** O som do celular em AAC. A transmissão nunca leva o do Discord; os clipes levam o que o Android deixar. */
final class Som extends Thread {
    private static final int TAXA = 48_000, BLOCO = 1024, BYTES = BLOCO * 4, LOTE = 4;
    /** O codificador AAC entrega o som com este atraso, em amostras. */
    private static final int ATRASO = 2048;
    private final MediaProjection projecao;
    private final int saida;
    private final long base;
    /** O Discord e os clientes alternativos dele; a lista precisa estar também em <queries>. */
    private static final String[] DISCORD = {"com.discord", "com.discord.canary", "com.discord.beta", "com.discord.ptb", "com.aliucord", "com.aliucord.manager", "dev.beefers.vendetta", "dev.beefers.vendetta.manager", "io.github.pyoncord.app", "io.github.revenge", "app.revenge", "app.revenge.manager", "cocobo1.pupu.app"};
    private volatile boolean fim;
    private volatile Set<Integer> fora = new HashSet<>();
    /** O Discord foi instalado (ou trocou de número) no meio da transmissão. */
    private volatile boolean mudou;
    /** O Android entrega até o som que ninguém ouve: com o volume no zero, o clipe fica em silêncio. */
    private volatile boolean mudo;

    static boolean semVolume() {
        return Blay.num("clipe_mudo", 0) == 0 && Blay.eu.getSystemService(AudioManager.class).getStreamVolume(AudioManager.STREAM_MUSIC) == 0;
    }

    private static Set<Integer> discord() {
        Set<Integer> u = new HashSet<>();
        for (String p : DISCORD) try { u.add(Blay.eu.getPackageManager().getPackageUid(p, 0)); } catch (PackageManager.NameNotFoundException semEle) { }
        return u;
    }

    Som(MediaProjection projecao, int saida, long base) {
        super(saida == Nucleo.LIVE ? "som" : "som do clipe");
        this.projecao = projecao; this.saida = saida; this.base = base;
        mudo = saida == Nucleo.CLIPE && semVolume();
        start();
        // Perguntar ao Android demora: fica fora da linha que lê o som.
        new Thread(this::vigiar, "vigia do som").start();
    }

    private void vigiar() {
        while (!fim) {
            if (saida == Nucleo.CLIPE) microfone(volume("clipe_mic_volume") > 0 ? Blay.num("clipe_mic", 0) : 0);
            try { sleep(saida == Nucleo.LIVE ? 1000 : 200); } catch (InterruptedException e) { return; }
            if (saida == Nucleo.CLIPE) mudo = semVolume();
            else if (!discord().equals(fora)) mudou = true;
        }
        microfone(0);
    }

    /** O microfone dos clipes; na transmissão é sempre `null`. */
    private volatile Microfone mic;

    private void microfone(int qual) {
        Microfone m = mic;
        if ((m == null ? 0 : m.qual) == qual) return;
        mic = null;
        if (m != null) m.parar();
        if (qual != 0) mic = new Microfone(qual);
    }

    private static float volume(String k) { return Math.max(0, Math.min(200, Blay.num(k, 100))) / 100f; }

    private final short[] voz = new short[BLOCO * LOTE];
    /** Volumes do último pedaço: a troca vai aos poucos, para não estalar. */
    private float antes = 1, antesVoz = 1;

    /** Segura os picos quando dois sons se somam, em vez de cortar (cortar chia). */
    private static short segura(float v) {
        float a = Math.abs(v) / 32768;
        if (a > .8f) v = Math.signum(v) * 32767 * (.8f + .2f * (float) Math.tanh((a - .8f) / .2f));
        return (short) v;
    }

    /** O som do celular e a voz, cada um no volume escolhido. */
    private void misturar(ByteBuffer pcm, ByteBuffer d, int n) {
        Microfone m = mic;
        float a = mudo ? 0 : volume("clipe_som_volume"), v = volume("clipe_mic_volume");
        if (m == null && a == 1 && antes == 1) { d.put(pcm); return; }
        if (m != null) m.pegar(voz, n);
        d.order(ByteOrder.nativeOrder());
        for (int i = 0; i < n; i++) {
            float k = i / (float) n, g = antes + (a - antes) * k, x = m == null ? 0 : voz[i] * (antesVoz + (v - antesVoz) * k);
            d.putShort(segura(pcm.getShort() * g + x)).putShort(segura(pcm.getShort() * g + x));
        }
        antes = a; antesVoz = v;
    }

    void parar() {
        fim = true;
        try { join(1500); } catch (InterruptedException e) { Thread.currentThread().interrupt(); }
    }

    @SuppressLint("MissingPermission")
    private AudioRecord abrir() {
        AudioPlaybackCaptureConfiguration.Builder c = new AudioPlaybackCaptureConfiguration.Builder(projecao)
            .addMatchingUsage(AudioAttributes.USAGE_MEDIA).addMatchingUsage(AudioAttributes.USAGE_GAME).addMatchingUsage(AudioAttributes.USAGE_UNKNOWN);
        if (saida == Nucleo.LIVE) {
            mudou = false;
            fora = discord();
            for (int u : fora) c.excludeUid(u);
        }
        AudioFormat f = new AudioFormat.Builder().setSampleRate(TAXA).setChannelMask(AudioFormat.CHANNEL_IN_STEREO).setEncoding(AudioFormat.ENCODING_PCM_16BIT).build();
        AudioRecord r = new AudioRecord.Builder().setAudioFormat(f).setBufferSizeInBytes(TAXA * 4).setAudioPlaybackCaptureConfig(c.build()).build();
        r.startRecording();
        return r;
    }

    @Override public void run() {
        android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_URGENT_AUDIO);
        for (int vez = 0; !fim && vez < 20; vez++) {
            boolean refez = false;
            long comecou = System.nanoTime();
            AudioRecord rec = null;
            MediaCodec aac = null;
            try {
                rec = abrir();
                aac = MediaCodec.createEncoderByType("audio/mp4a-latm");
                MediaFormat f = MediaFormat.createAudioFormat("audio/mp4a-latm", TAXA, 2);
                f.setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC);
                f.setInteger(MediaFormat.KEY_BIT_RATE, 192_000);
                f.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, BYTES * LOTE);
                aac.configure(f, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
                aac.start();
                refez = gravar(rec, aac);
            } catch (Exception e) {
                if (!fim) Nucleo.anotar("som: " + e);
            } finally {
                if (rec != null) rec.release();
                if (aac != null) aac.release();
            }
            if (refez || System.nanoTime() - comecou > 5_000_000_000L) vez = 0;
            if (refez) continue;
            if (!fim) try { sleep(1000); } catch (InterruptedException e) { return; }
        }
    }

    /** Um quadro AAC de silêncio, em estéreo, já pronto: preencher um buraco não pode custar tempo. */
    private static final ByteBuffer SILENCIO = ByteBuffer.allocateDirect(9).put(new byte[]{0x21, 0x00, 0x49, (byte) 0x90, 0x02, 0x19, 0x00, 0x23, (byte) 0x80});
    private long ultimo = -1;
    private final ArrayDeque<Long> instantes = new ArrayDeque<>();
    private final MediaCodec.BufferInfo b = new MediaCodec.BufferInfo();

    /** Devolve `true` se for para abrir de novo na hora: o Discord foi instalado no meio da transmissão. */
    private boolean gravar(AudioRecord rec, MediaCodec aac) throws Exception {
        ByteBuffer pcm = ByteBuffer.allocateDirect(BYTES * LOTE).order(ByteOrder.nativeOrder());
        instantes.clear();
        long conta = -1;
        while (!fim) {
            if (mudou) return true;
            int tem = 0;
            boolean emDia = false;
            pcm.clear();
            // Um bloco por vez; se o celular estiver sem fôlego e juntar som, vão até quatro na mesma viagem.
            while (!fim) {
                pcm.position(tem);
                int n = rec.read(pcm.slice(), (emDia ? Math.max(1, (tem + BYTES - 1) / BYTES) : LOTE) * BYTES - tem, AudioRecord.READ_NON_BLOCKING);
                if (n < 0) throw new Exception("leitura " + n);
                tem += n;
                if (n == 0) emDia = true;
                if (tem > 0 && tem % BYTES == 0 && (emDia || tem == BYTES * LOTE)) break;
                if (n == 0) sleep(4);
            }
            if (fim) return false;
            int blocos = tem / BYTES;
            // Conta pelas amostras; só acerta pelo relógio se os dois se afastarem, e nunca com som atrasado na fila.
            long agora = (System.nanoTime() - base) / 1000 * TAXA / 1_000_000 - blocos * BLOCO;
            if (conta < 0) {
                // O que juntou enquanto o codificador abria é som velho: começa do que está tocando agora.
                if (!emDia) continue;
                conta = agora;
            }
            // Um buraco vira silêncio na saída, para nada sair do lugar.
            if (emDia && agora - conta > 4800) conta = agora;
            else if (emDia && conta - agora > 2400) continue;
            // A fila do Android guarda 1 s: atraso maior do que isso é som que já se perdeu.
            else if (agora - conta > TAXA + 4800) conta = agora - TAXA;
            boolean quer = saida == Nucleo.CLIPE || Nucleo.assistindo() > 0;
            if (!quer) ultimo = -1;
            // Celular sobrecarregado: ao vivo, pula para o som de agora em vez de seguir atrasado.
            else if (saida == Nucleo.CLIPE || agora - conta < TAXA / 2) codificar(aac, pcm, conta, blocos);
            conta += blocos * BLOCO;
        }
        return false;
    }

    private void codificar(MediaCodec aac, ByteBuffer pcm, long conta, int blocos) {
        int i = aac.dequeueInputBuffer(40_000);
        if (i >= 0) {
            ByteBuffer d = aac.getInputBuffer(i);
            d.clear();
            blocos = Math.min(blocos, d.capacity() / BYTES);
            pcm.position(0).limit(blocos * BYTES);
            if (saida == Nucleo.CLIPE) misturar(pcm, d, blocos * BLOCO);
            else d.put(pcm);
            aac.queueInputBuffer(i, 0, blocos * BYTES, conta * 1_000_000 / TAXA, 0);
            for (int k = 0; k < blocos; k++) instantes.add(conta + k * BLOCO);
        }
        for (int o; (o = aac.dequeueOutputBuffer(b, 0)) != MediaCodec.INFO_TRY_AGAIN_LATER; ) {
            if (o < 0) continue;
            if ((b.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0 && b.size > 0) {
                Long quando = instantes.poll();
                if (quando != null && quando >= ATRASO) {
                    long t = quando - ATRASO;
                    if (ultimo >= 0 && t - ultimo < 30L * TAXA) for (long x = ultimo + BLOCO; x + BLOCO / 2 < t; x += BLOCO) Nucleo.som(saida, SILENCIO, 0, SILENCIO.capacity(), x);
                    Nucleo.som(saida, aac.getOutputBuffer(o), b.offset, b.size, t);
                    ultimo = t;
                }
            }
            aac.releaseOutputBuffer(o, false);
        }
    }
}
