package io.github.blaiddss.blaylive;

import java.nio.ByteBuffer;

/** O motor em Rust (android/nucleo): servidor, MP4 e a fita dos clipes, os mesmos do Windows. */
final class Nucleo {
    static final int LIVE = 0, CLIPE = 1;

    static { System.loadLibrary("blaylive"); }

    static native void iniciar(String pasta);
    static native void anotar(String falha);
    static native int porta();
    static native int abrir(String codigo);
    /** Põe a transmissão aberta no link. Estado: 0 = conectando, 1 = no ar, 2 = tentando de novo, 3 = código em uso. */
    static native void link(int ponte, String chave);
    static native int linkEstado();
    static native void fechar();
    static native void formato(int saida, int w, int h, int fps);
    static native void cabecalho(int saida, ByteBuffer b, int em, int tam);
    static native void video(int saida, ByteBuffer b, int em, int tam, long us);
    static native void som(int saida, ByteBuffer b, int em, int tam, long amostra);
    static native int assistindo();
    static native boolean pedeQuadro();
    static native int ajuste(int agora, int alvo);
    static native long enviados();
    static native void fitaAbrir(int segundos, long memoria, String pasta);
    static native void fitaTempo(int segundos);
    static native void fitaFechar();
    static native float fitaTem();
    static native void fitaDisco();
    static native String fitaSalvar(String arquivo);
}