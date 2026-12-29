package io.github.blaiddss.blaylive;

import android.annotation.SuppressLint;
import android.media.AudioDeviceInfo;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioRecord;
import android.media.AudioRecordingConfiguration;
import android.media.MediaRecorder;

/** O microfone dos clipes. Só abre com os clipes ligados e um microfone escolhido; a transmissão nunca passa por aqui. */
final class Microfone extends Thread {
    static final int DESLIGADO = 0, CELULAR = 1, FONE = 2, USB = 3;
    /** Por que a voz não está entrando: "", "desconectado", "ocupado" ou "falhou". */
    static volatile String problema = "";
    private static final int TAXA = 48_000;
    /** Folga para o som não falhar entre uma leitura e outra, e o máximo que ele pode ficar atrasado. */
    private static final int FOLGA = 1920, ATRASO = 9600;
    final int qual;
    private volatile boolean fim;
    private final short[] fila = new short[TAXA];
    private int de, tem;
    private boolean enchendo = true;

    Microfone(int qual) { super("microfone"); this.qual = qual; problema = ""; start(); }

    /** O aparelho escolhido, se estiver ligado agora. Fone Bluetooth fica de fora: ele só grava em modo de ligação. */
    static AudioDeviceInfo aparelho(int qual) {
        for (AudioDeviceInfo d : Blay.eu.getSystemService(AudioManager.class).getDevices(AudioManager.GET_DEVICES_INPUTS)) {
            int t = d.getType();
            if (qual == (t == AudioDeviceInfo.TYPE_BUILTIN_MIC ? CELULAR : t == AudioDeviceInfo.TYPE_WIRED_HEADSET ? FONE
                : t == AudioDeviceInfo.TYPE_USB_HEADSET || t == AudioDeviceInfo.TYPE_USB_DEVICE || t == AudioDeviceInfo.TYPE_USB_ACCESSORY ? USB : -1)) return d;
        }
        return null;
    }

    void parar() {
        fim = true;
        try { join(1000); } catch (InterruptedException e) { Thread.currentThread().interrupt(); }
        problema = "";
    }

    @Override public void run() {
        android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_URGENT_AUDIO);
        while (!fim) {
            AudioDeviceInfo d = aparelho(qual);
            // Nunca troca por outro microfone sozinho.
            if (d == null) problema = "desconectado";
            else try { gravar(d); } catch (Exception e) {
                if (!fim) { if (!problema.equals("falhou")) Nucleo.anotar("microfone: " + e); problema = "falhou"; }
            }
            if (!fim) try { sleep(1000); } catch (InterruptedException e) { return; }
        }
    }

    @SuppressLint("MissingPermission")
    private void gravar(AudioDeviceInfo d) throws Exception {
        AudioFormat f = new AudioFormat.Builder().setSampleRate(TAXA).setChannelMask(AudioFormat.CHANNEL_IN_MONO).setEncoding(AudioFormat.ENCODING_PCM_16BIT).build();
        AudioRecord r = new AudioRecord.Builder().setAudioSource(MediaRecorder.AudioSource.MIC).setAudioFormat(f).setBufferSizeInBytes(TAXA / 2).build();
        try {
            r.setPreferredDevice(d);
            r.startRecording();
            short[] b = new short[480];
            for (int vez = 0; !fim; vez++) {
                int n = r.read(b, 0, b.length);
                if (n < 0) throw new Exception("leitura " + n);
                synchronized (fila) {
                    for (int i = 0; i < n; i++) {
                        if (tem == fila.length) { de = (de + 1) % fila.length; tem--; }
                        fila[(de + tem++) % fila.length] = b[i];
                    }
                }
                if (vez % 100 != 50) continue;
                // Em uma ligação ou no chat de voz de um jogo, o Android pode entregar só silêncio.
                AudioRecordingConfiguration c = r.getActiveRecordingConfiguration();
                problema = c != null && c.isClientSilenced() ? "ocupado" : "";
                if (aparelho(qual) == null) return;
            }
        } finally { r.release(); }
    }

    /** Coloca em `s` a voz das próximas amostras; o que ainda não chegou vira silêncio. */
    void pegar(short[] s, int n) {
        synchronized (fila) {
            int sobra = tem - n - ATRASO;
            if (sobra > 0) { de = (de + sobra) % fila.length; tem -= sobra; }
            if (enchendo && tem < n + FOLGA) { java.util.Arrays.fill(s, 0, n, (short) 0); return; }
            enchendo = false;
            for (int i = 0; i < n; i++) {
                if (tem == 0) { enchendo = true; java.util.Arrays.fill(s, i, n, (short) 0); return; }
                s[i] = fila[de];
                de = (de + 1) % fila.length;
                tem--;
            }
        }
    }
}
