package io.github.blaiddss.blaylive;

import android.graphics.SurfaceTexture;
import android.opengl.EGL14;
import android.opengl.EGLConfig;
import android.opengl.EGLContext;
import android.opengl.EGLDisplay;
import android.opengl.EGLExt;
import android.opengl.EGLSurface;
import android.opengl.GLES11Ext;
import android.opengl.GLES20;
import android.os.Handler;
import android.os.HandlerThread;
import android.view.Surface;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;
import java.util.concurrent.CountDownLatch;

/** Uma captura só alimenta a transmissão e os clipes, cada um na sua qualidade, pela GPU. */
final class Imagem {
    /** Com a tela parada, repete o último quadro de vez em quando: mantém o vídeo vivo. */
    private static final long REPETE = 100_000_000L, COMPLETO = 1_950_000_000L;

    private static final class Saida {
        Codificador cod;
        EGLSurface tela;
        boolean novo;
        long proximo, ultimo, completo, carimbo;
    }

    private final HandlerThread fio = new HandlerThread("imagem", android.os.Process.THREAD_PRIORITY_DISPLAY);
    private final Handler mao;
    private final Saida[] saidas = new Saida[2];
    private final long base;
    private final Runnable passo = this::passo;
    private final Runnable[] falhou;
    private EGLDisplay tela;
    private EGLContext contexto;
    private EGLConfig config;
    private EGLSurface nada;
    private SurfaceTexture fonte;
    private int programa, matriz;
    /** A GPU lê daqui a cada quadro: precisa ficar guardado, senão a limpeza de memória leva embora. */
    private FloatBuffer pontos;
    private final float[] m = new float[16];
    private boolean tem;
    private long ultima, chegou;
    private int erros;
    private volatile int w, h;
    volatile Surface entrada;

    interface Tarefa { void fazer() throws Exception; }

    Imagem(int w, int h, long base, Runnable[] falhou) throws Exception {
        chegou = System.nanoTime();
        this.w = w; this.h = h; this.base = base; this.falhou = falhou;
        fio.start();
        mao = new Handler(fio.getLooper());
        try { esperar(this::abrir); } catch (Exception e) { fio.quitSafely(); throw e; }
    }

    private void esperar(Tarefa t) throws Exception {
        Exception[] erro = {null};
        CountDownLatch pronto = new CountDownLatch(1);
        if (!mao.post(() -> { try { t.fazer(); } catch (Exception e) { erro[0] = e; } finally { pronto.countDown(); } })) return;
        pronto.await();
        if (erro[0] != null) throw erro[0];
    }

    private void abrir() throws Exception {
        tela = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY);
        int[] v = new int[2];
        if (!EGL14.eglInitialize(tela, v, 0, v, 1)) throw new Exception("EGL");
        int[] quer = {EGL14.EGL_RED_SIZE, 8, EGL14.EGL_GREEN_SIZE, 8, EGL14.EGL_BLUE_SIZE, 8, EGL14.EGL_RENDERABLE_TYPE, EGL14.EGL_OPENGL_ES2_BIT, EGLExt.EGL_RECORDABLE_ANDROID, 1, EGL14.EGL_NONE};
        EGLConfig[] c = new EGLConfig[1];
        if (!EGL14.eglChooseConfig(tela, quer, 0, c, 0, 1, v, 0) || v[0] == 0) throw new Exception("EGL config");
        config = c[0];
        contexto = EGL14.eglCreateContext(tela, config, EGL14.EGL_NO_CONTEXT, new int[]{EGL14.EGL_CONTEXT_CLIENT_VERSION, 2, EGL14.EGL_NONE}, 0);
        nada = EGL14.eglCreatePbufferSurface(tela, config, new int[]{EGL14.EGL_WIDTH, 1, EGL14.EGL_HEIGHT, 1, EGL14.EGL_NONE}, 0);
        if (!EGL14.eglMakeCurrent(tela, nada, nada, contexto)) throw new Exception("EGL current");
        programa = GLES20.glCreateProgram();
        parte(GLES20.GL_VERTEX_SHADER, "attribute vec2 p;uniform mat4 m;varying vec2 t;void main(){gl_Position=vec4(p*2.-1.,0.,1.);t=(m*vec4(p,0.,1.)).xy;}");
        parte(GLES20.GL_FRAGMENT_SHADER, "#extension GL_OES_EGL_image_external : require\nprecision mediump float;varying vec2 t;uniform samplerExternalOES s;void main(){gl_FragColor=vec4(texture2D(s,t).rgb,1.);}");
        GLES20.glBindAttribLocation(programa, 0, "p");
        GLES20.glLinkProgram(programa);
        GLES20.glGetProgramiv(programa, GLES20.GL_LINK_STATUS, v, 0);
        if (v[0] == 0) throw new Exception("GL: " + GLES20.glGetProgramInfoLog(programa));
        GLES20.glUseProgram(programa);
        matriz = GLES20.glGetUniformLocation(programa, "m");
        pontos = ByteBuffer.allocateDirect(24).order(ByteOrder.nativeOrder()).asFloatBuffer();
        // Um triângulo só, maior que a tela: sem emenda no meio da imagem.
        pontos.put(new float[]{0, 0, 2, 0, 0, 2}).position(0);
        GLES20.glEnableVertexAttribArray(0);
        GLES20.glVertexAttribPointer(0, 2, GLES20.GL_FLOAT, false, 0, pontos);
        int alvo = GLES11Ext.GL_TEXTURE_EXTERNAL_OES;
        GLES20.glGenTextures(1, v, 0);
        GLES20.glBindTexture(alvo, v[0]);
        GLES20.glTexParameteri(alvo, GLES20.GL_TEXTURE_MIN_FILTER, GLES20.GL_LINEAR);
        GLES20.glTexParameteri(alvo, GLES20.GL_TEXTURE_MAG_FILTER, GLES20.GL_LINEAR);
        GLES20.glTexParameteri(alvo, GLES20.GL_TEXTURE_WRAP_S, GLES20.GL_CLAMP_TO_EDGE);
        GLES20.glTexParameteri(alvo, GLES20.GL_TEXTURE_WRAP_T, GLES20.GL_CLAMP_TO_EDGE);
        fonte = new SurfaceTexture(v[0]);
        fonte.setDefaultBufferSize(w, h);
        fonte.setOnFrameAvailableListener(x -> { pegar(true); passo(); }, mao);
        entrada = new Surface(fonte);
    }
    /** Traz a imagem mais nova da tela. Sem aviso do Android, só conta como nova se a hora dela mudou. */
    private void pegar(boolean avisado) {
        try { fonte.updateTexImage(); } catch (RuntimeException e) { if (erros++ == 0) Nucleo.anotar("imagem da tela: " + e); return; }
        long quando = fonte.getTimestamp();
        if (!avisado && quando == ultima) return;
        ultima = quando;
        chegou = System.nanoTime();
        fonte.getTransformMatrix(m);
        tem = true;
        for (Saida s : saidas) if (s != null) s.novo = true;
    }

    private void parte(int tipo, String codigo) {
        int s = GLES20.glCreateShader(tipo);
        GLES20.glShaderSource(s, codigo);
        GLES20.glCompileShader(s);
        GLES20.glAttachShader(programa, s);
    }

    int[] tamanho() { return new int[]{w, h}; }

    /** A tela girou, ou o aplicativo mudou de tamanho: quem usa a captura refaz as saídas. */
    void tamanho(int w, int h) throws Exception {
        esperar(() -> { this.w = w; this.h = h; fonte.setDefaultBufferSize(w, h); });
    }

    /** Liga, troca ou (com lado = 0) desliga uma saída. */
    void saida(int qual, int lado, int fps, boolean cpu) throws Exception {
        esperar(() -> {
            Saida velha = saidas[qual];
            saidas[qual] = null;
            if (velha != null) { solta(velha); velha.cod.fechar(); }
            if (lado == 0) return;
            Saida s = new Saida();
            s.cod = new Codificador(qual, w, h, lado, fps, cpu, falhou[qual]);
            s.tela = EGL14.eglCreateWindowSurface(tela, config, s.cod.entrada, new int[]{EGL14.EGL_NONE}, 0);
            if (s.tela == null || s.tela == EGL14.EGL_NO_SURFACE) { s.cod.fechar(); throw new Exception("EGL " + EGL14.eglGetError()); }
            s.novo = tem;
            saidas[qual] = s;
            passo();
        });
    }

    private void solta(Saida s) {
        EGL14.eglMakeCurrent(tela, nada, nada, contexto);
        EGL14.eglDestroySurface(tela, s.tela);
    }

    Codificador codificador(int qual) { Saida s = saidas[qual]; return s == null ? null : s.cod; }

    private void passo() {
        mao.removeCallbacks(passo);
        long agora = System.nanoTime(), espera = REPETE;
        // Tela parada, ou um aviso que se perdeu: confere, senão a fila encheria e a captura pararia.
        if (agora - chegou > REPETE) pegar(false);
        for (int i = 0; i < 2; i++) {
            Saida s = saidas[i];
            if (s == null || !tem) continue;
            // Sem ninguém assistindo, não gasta nada codificando.
            if (i == Nucleo.LIVE && Nucleo.assistindo() == 0) continue;
            long periodo = 1_000_000_000L / s.cod.fps;
            boolean pedido = i == Nucleo.LIVE && Nucleo.pedeQuadro();
            boolean vez = s.novo && agora >= s.proximo - periodo / 4;
            if (pedido || vez || agora - s.ultimo >= REPETE) {
                if (pedido || agora - s.completo >= COMPLETO) { s.cod.completo(); s.completo = agora; }
                desenha(s, agora);
                s.proximo = Math.max(s.proximo + periodo, agora + periodo / 2);
                s.ultimo = agora;
                s.novo = false;
            }
            espera = Math.min(espera, s.novo ? s.proximo - agora : s.ultimo + REPETE - agora);
        }
        mao.postDelayed(passo, Math.max(1, espera / 1_000_000));
    }

    private void desenha(Saida s, long agora) {
        if (!EGL14.eglMakeCurrent(tela, s.tela, s.tela, contexto)) return;
        GLES20.glViewport(0, 0, s.cod.w, s.cod.h);
        GLES20.glUniformMatrix4fv(matriz, 1, false, m, 0);
        GLES20.glDrawArrays(GLES20.GL_TRIANGLES, 0, 3);
        s.carimbo = Math.max(s.carimbo + 1_000_000, agora - base);
        EGLExt.eglPresentationTimeANDROID(tela, s.tela, s.carimbo);
        EGL14.eglSwapBuffers(tela, s.tela);
    }

    void fechar() {
        try {
            esperar(() -> {
                mao.removeCallbacks(passo);
                for (int i = 0; i < 2; i++) if (saidas[i] != null) { solta(saidas[i]); saidas[i].cod.fechar(); saidas[i] = null; }
                entrada.release();
                fonte.release();
                EGL14.eglMakeCurrent(tela, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT);
                EGL14.eglDestroySurface(tela, nada);
                EGL14.eglDestroyContext(tela, contexto);
                EGL14.eglReleaseThread();
            });
        } catch (Exception e) { Nucleo.anotar("fechar imagem: " + e); }
        fio.quitSafely();
    }
}