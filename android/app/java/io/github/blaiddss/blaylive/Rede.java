package io.github.blaiddss.blaylive;

import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import javax.net.ssl.SSLParameters;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.SSLSocketFactory;

/** Internet do BlayLive no Android. O link é o mesmo do Windows (src/relay.rs); aqui fica a parte segura da conexão. */
final class Rede {
    private static volatile String site = "";
    private static ServerSocket ponte;

    /** Onde fica o servidor do link, por exemplo live.blay.workers.dev. */
    static String site() {
        if (site.isEmpty()) try (InputStream i = Blay.eu.getAssets().open("endereco.txt")) { site = ler(i).trim(); } catch (IOException e) { Nucleo.anotar("endereço: " + e); }
        return site;
    }

    /**
     * O motor (Rust) fala por uma porta só deste celular, e daqui sai com a segurança do Android.
     * Ela só leva ao servidor do link.
     */
    static synchronized int ponte() throws IOException {
        if (ponte != null && !ponte.isClosed()) return ponte.getLocalPort();
        ServerSocket s = ponte = new ServerSocket(0, 4, InetAddress.getByName("127.0.0.1"));
        fio("ponte", () -> {
            while (!s.isClosed()) {
                try { Socket de = s.accept(); fio("ponte ida", () -> levar(de)); } catch (IOException e) { Nucleo.anotar("ponte: " + e); return; }
            }
        });
        return s.getLocalPort();
    }

    private static void levar(Socket de) {
        SSLSocket para = null;
        try {
            // Pouca coisa guardada no caminho: com a internet lenta, o motor percebe logo e pula para o agora.
            de.setReceiveBufferSize(64 << 10);
            de.setTcpNoDelay(true);
            Socket cru = conectar();
            para = (SSLSocket) ((SSLSocketFactory) SSLSocketFactory.getDefault()).createSocket(cru, site(), 443, true);
            SSLParameters p = para.getSSLParameters();
            p.setEndpointIdentificationAlgorithm("HTTPS"); // confere se o certificado é mesmo desse endereço
            para.setSSLParameters(p);
            para.setSoTimeout(8000);
            para.startHandshake();
            para.setSoTimeout(0);
            SSLSocket fim = para;
            fio("ponte volta", () -> { try { copiar(fim.getInputStream(), de.getOutputStream()); } catch (IOException e) { } finally { fechar(fim); fechar(de); } });
            copiar(de.getInputStream(), para.getOutputStream());
        } catch (IOException | RuntimeException e) {
            if (para == null || !para.isClosed()) Nucleo.anotar("ponte: " + e);
        } finally { fechar(para); fechar(de); }
    }

    private static Socket conectar() throws IOException {
        IOException ruim = null;
        // Muita rede tem IPv6 pela metade: o IPv4 vai primeiro.
        for (int v = 4; v <= 16; v += 12) for (InetAddress a : InetAddress.getAllByName(site())) {
            if (a.getAddress().length != v) continue;
            Socket s = new Socket();
            try { s.setTcpNoDelay(true); s.connect(new InetSocketAddress(a, 443), 4000); return s; } catch (IOException e) { ruim = e; fechar(s); }
        }
        throw ruim != null ? ruim : new IOException("sem endereço");
    }

    private static void copiar(InputStream i, OutputStream o) throws IOException {
        byte[] b = new byte[32 << 10];
        for (int n; (n = i.read(b)) > 0; ) { o.write(b, 0, n); o.flush(); }
    }

    private static void fechar(Socket s) { if (s != null) try { s.close(); } catch (IOException e) { } }

    private static void fio(String nome, Runnable r) { Thread t = new Thread(r, nome); t.setDaemon(true); t.start(); }

    /** 0 = ainda não perguntou, 1 = disponíveis, 2 = indisponíveis. */
    private static volatile int servidores;
    private static volatile boolean perguntando;
    private static volatile long perguntou;

    /** Os servidores do link respondem? Pergunta de vez em quando, e só com a tela do BlayLive aberta. */
    static int servidores() {
        long agora = System.currentTimeMillis();
        if (!perguntando && agora - perguntou > (servidores == 1 ? 120_000 : 10_000)) {
            perguntando = true;
            perguntou = agora;
            fio("servidores", () -> {
                // Uma falha sozinha pode ser um soluço da rede: só vale depois da segunda.
                boolean ok = responde();
                if (!ok) { try { Thread.sleep(700); } catch (InterruptedException e) { } ok = responde(); }
                servidores = ok ? 1 : 2;
                perguntando = false;
            });
        }
        return servidores;
    }

    private static boolean responde() {
        try { return pedir("https://" + site() + "/estado", "text/plain", 6).equals("blaylive"); } catch (IOException | RuntimeException e) { return false; }
    }

    static String codigo() {
        String letras = "23456789ABCDEFGHJKMNPQRSTUVWXYZ";
        SecureRandom r = new SecureRandom();
        StringBuilder s = new StringBuilder();
        for (int i = 0; i < 6; i++) s.append(letras.charAt(r.nextInt(letras.length())));
        return s.toString();
    }

    /** Prova, só entre este celular e o servidor, de que o código é desta transmissão. */
    static String chave() {
        byte[] b = new byte[16];
        new SecureRandom().nextBytes(b);
        StringBuilder s = new StringBuilder();
        for (byte x : b) s.append(Character.forDigit(x >> 4 & 15, 16)).append(Character.forDigit(x & 15, 16));
        return s.toString();
    }

    static String pedir(String url, String aceita, int segundos) throws IOException {
        HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
        try {
            c.setConnectTimeout(segundos * 1000);
            c.setReadTimeout(segundos * 1000);
            c.setUseCaches(false);
            c.setRequestProperty("accept", aceita);
            int n = c.getResponseCode();
            if (n >= 400) throw new IOException("HTTP " + n);
            try (InputStream i = c.getInputStream()) { return ler(i); }
        } finally { c.disconnect(); }
    }

    private static String ler(InputStream i) throws IOException {
        byte[] b = new byte[16384];
        int t = 0;
        for (int n; t < b.length && (n = i.read(b, t, b.length - t)) > 0; ) t += n;
        return new String(b, 0, t, StandardCharsets.UTF_8);
    }
}
