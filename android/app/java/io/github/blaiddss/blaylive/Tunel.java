package io.github.blaiddss.blaylive;

import java.io.BufferedReader;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Link público, como no Windows (src/tunnel.rs): Cloudflare Tunnel embutido + encurtador próprio. */
final class Tunel {
    private static final Pattern LINK = Pattern.compile("https://(?!api\\.)[a-z0-9-]+\\.trycloudflare\\.com");
    private static Process processo;
    private static volatile String endereco = "", ultimo = "";
    private static volatile boolean ligado, conferido;
    /** O serviço pediu para esperar: insistir só piora. */
    static volatile boolean limite;

    /** Abre (se preciso) e confere pela internet. Devolve o endereço completo. */
    static synchronized String garantir(int porta, Consumer<String> passo, BooleanSupplier parou) throws Exception {
        if (processo == null || !processo.isAlive()) {
            passo.accept(Blay.tr("Criando o link", "Creating the link"));
            abrir(porta, parou);
        }
        passo.accept(conferido ? Blay.tr("Testando o link", "Testing the link") : Blay.tr("Liberando o link", "Activating the link"));
        try { conferir(parou); } catch (Exception e) { if (!parou.getAsBoolean()) fechar(); throw e; }
        return endereco;
    }

    static boolean vivo() { Process p = processo; return p != null && p.isAlive(); }

    private static void abrir(int porta, BooleanSupplier parou) throws Exception {
        fechar();
        File casa = Blay.eu.getFilesDir(), vazio = new File(casa, "tunnel.yml");
        new FileOutputStream(vazio).close();
        ProcessBuilder b = new ProcessBuilder(Blay.eu.getApplicationInfo().nativeLibraryDir + "/libcloudflared.so",
            "tunnel", "--no-autoupdate", "--config", vazio.getPath(), "--url", "http://127.0.0.1:" + porta);
        b.environment().put("HOME", casa.getPath());
        b.environment().put("TMPDIR", Blay.eu.getCacheDir().getPath());
        b.redirectErrorStream(true);
        Process p = processo = b.start();
        Thread t = new Thread(() -> {
            try (BufferedReader r = new BufferedReader(new InputStreamReader(p.getInputStream(), StandardCharsets.UTF_8))) {
                for (String l; (l = r.readLine()) != null; ) {
                    if (p != processo) continue;
                    Matcher m = LINK.matcher(l);
                    if (m.find()) endereco = m.group();
                    if (l.contains("Registered tunnel connection")) ligado = true;
                    if (l.contains(" ERR ") && !l.contains("was empty") && !l.contains("DNS local resolver") || l.contains("failed with status") || l.contains("panic")) ultimo = l;
                }
            } catch (IOException fechou) { }
        }, "túnel");
        t.setDaemon(true);
        t.start();
        long fim = System.nanoTime() + 40_000_000_000L;
        while (System.nanoTime() < fim && p.isAlive() && !parou.getAsBoolean()) {
            if (ligado && !endereco.isEmpty()) return;
            Thread.sleep(100);
        }
        String l = ultimo;
        fechar();
        if (parou.getAsBoolean()) throw new Exception("");
        if (!l.isEmpty()) Nucleo.anotar("túnel: " + l);
        limite = l.contains("429") || l.contains("1015");
        if (limite) throw new Exception(Blay.tr("o serviço de link está com limite de uso agora; tente de novo em alguns minutos", "the link service is over its usage limit right now; try again in a few minutes"));
        throw new Exception(Blay.tr("sem resposta da internet; confira sua conexão", "no answer from the internet; check your connection"));
    }

    private static void conferir(BooleanSupplier parou) throws Exception {
        long inicio = System.nanoTime();
        String nome = endereco.substring(8);
        // Pergunta primeiro via HTTPS: cedo demais, o DNS do celular guardaria "não existe".
        while (!conferido && System.nanoTime() - inicio < 30e9 && !parou.getAsBoolean()) {
            try { if (pedir("GET", "https://cloudflare-dns.com/dns-query?name=" + nome + "&type=A", "application/dns-json", null, 5).contains("\"Answer\"")) break; } catch (IOException e) { }
            Thread.sleep(600);
        }
        String erro = Blay.tr("o endereço ainda não apareceu na internet", "the address is not on the internet yet");
        while (System.nanoTime() - inicio < 90e9 && !parou.getAsBoolean()) {
            try { if (pedir("GET", endereco + "/ping", "text/plain", null, 8).equals("blaylive")) { conferido = true; return; } } catch (IOException e) { erro = e.getMessage(); }
            Thread.sleep(800);
        }
        throw new Exception(erro);
    }

    /** Registra o código no encurtador. `null` = não respondeu. */
    static String encurtar(String completo, String codigo) {
        String site;
        try (InputStream i = Blay.eu.getAssets().open("endereco.txt")) { site = ler(i).trim(); } catch (IOException e) { return null; }
        if (site.isEmpty()) return null;
        for (int n = 0; n < 2; n++) {
            try { pedir("PUT", "https://" + site + "/" + codigo, "*/*", completo, 8); return "https://" + site + "/" + codigo; } catch (IOException e) { Nucleo.anotar("encurtador: " + e.getMessage()); }
        }
        return null;
    }

    static String codigo() {
        String letras = "23456789ABCDEFGHJKMNPQRSTUVWXYZ";
        SecureRandom r = new SecureRandom();
        StringBuilder s = new StringBuilder();
        for (int i = 0; i < 6; i++) s.append(letras.charAt(r.nextInt(letras.length())));
        return s.toString();
    }

    private static String pedir(String metodo, String url, String aceita, String corpo, int segundos) throws IOException {
        HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
        try {
            c.setConnectTimeout(segundos * 1000);
            c.setReadTimeout(segundos * 1000);
            c.setUseCaches(false);
            c.setRequestMethod(metodo);
            c.setRequestProperty("accept", aceita);
            if (corpo != null) {
                c.setDoOutput(true);
                c.setRequestProperty("content-type", "text/plain; charset=utf-8");
                try (OutputStream o = c.getOutputStream()) { o.write(corpo.getBytes(StandardCharsets.UTF_8)); }
            }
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

    static void fechar() {
        Process p = processo;
        processo = null;
        endereco = ultimo = "";
        ligado = conferido = false;
        if (p != null) p.destroy();
    }
}