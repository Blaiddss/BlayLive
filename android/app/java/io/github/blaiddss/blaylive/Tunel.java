package io.github.blaiddss.blaylive;

import java.io.BufferedReader;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import org.json.JSONException;
import org.json.JSONObject;

/** Link público, como no Windows (src/tunnel.rs): Cloudflare Tunnel embutido + encurtador próprio. */
final class Tunel {
    private static final Pattern LINK = Pattern.compile("https://(?!api\\.)[a-z0-9-]+\\.trycloudflare\\.com");
    private static Process processo;
    private static volatile String endereco = "", ultimo = "";
    private static volatile boolean ligado, conferido;
    private static volatile long nasceu;
    /** O serviço pediu para esperar: insistir só piora. */
    static volatile boolean limite;

    /** De quanto em quanto tempo pergunta se o endereço novo já existe, e até quando. */
    static final long PERGUNTA = 2_000, PACIENCIA = 40 * 60_000;

    /** Abre, se preciso. O endereço devolvido pode ainda não existir na internet: veja `pronto`. */
    static synchronized String garantir(int porta, Consumer<String> passo, BooleanSupplier parou) throws Exception {
        if (conferido && vivo()) {
            // Já funcionou antes: confere se continua de pé (o celular pode ter trocado de rede).
            passo.accept(Blay.tr("Testando o link", "Testing the link"));
            long fim = System.nanoTime() + 30_000_000_000L;
            while (vivo() && !parou.getAsBoolean()) {
                if (responde()) return endereco;
                if (System.nanoTime() > fim) break;
                Thread.sleep(800);
            }
            if (parou.getAsBoolean()) throw new Exception("");
            fechar();
        }
        if (!vivo()) {
            passo.accept(Blay.tr("Criando o link", "Creating the link"));
            abrir(porta, parou);
        }
        return endereco;
    }

    /** O endereço já responde pela internet? Uma tentativa só: um novo pode levar vários minutos para existir. */
    static synchronized boolean pronto() {
        if (conferido) return true;
        if (!vivo() || endereco.isEmpty()) return false;
        // Pergunta primeiro via HTTPS: cedo demais, o DNS do celular guardaria "não existe".
        try {
            if (!pedir("GET", "https://cloudflare-dns.com/dns-query?name=" + endereco.substring(8) + "&type=A", "application/dns-json", null, 5).contains("\"Answer\"")) return false;
        } catch (IOException bloqueado) {
            if (System.nanoTime() - nasceu < 30_000_000_000L) return false;
        }
        return conferido = responde();
    }

    static boolean conferido() { return conferido; }

    private static boolean responde() {
        try { return pedir("GET", endereco + "/ping", "text/plain", null, 8).equals("blaylive"); } catch (IOException e) { return false; }
    }
    static boolean vivo() { Process p = processo; return p != null && p.isAlive(); }

    /**
     * O endereço deste celular fica guardado: a Cloudflare pode levar minutos para publicar um novo
     * (dezembro de 2026), e o guardado volta já pronto. O que muda a cada transmissão é o código.
     */
    private static File guardado() { return new File(Blay.eu.getNoBackupFilesDir(), "tunel.json"); }

    private static void abrir(int porta, BooleanSupplier parou) throws Exception {
        for (int n = 0; n < 2 && !parou.getAsBoolean(); n++) {
            JSONObject s;
            try { s = carregar(); } catch (Exception e) {
                limite = String.valueOf(e.getMessage()).contains("429");
                if (limite) throw cheio();
                Nucleo.anotar("endereço: " + e.getMessage());
                break;
            }
            try { ligar(porta, s, parou); } catch (Exception e) {
                // Endereço esquecido: pede outro. Qualquer outra falha é da internet.
                if (parou.getAsBoolean() || guardado().exists()) throw e;
                continue;
            }
            // Um endereço que já existiu responde em segundos; se sumiu, troca por outro.
            if (System.currentTimeMillis() - s.getLong("Born") < 3_600_000) return;
            long fim = System.nanoTime() + 12_000_000_000L;
            while (System.nanoTime() < fim && vivo() && !parou.getAsBoolean()) { if (pronto()) return; Thread.sleep(600); }
            if (parou.getAsBoolean()) throw new Exception("");
            esquecer();
        }
        // Do jeito de sempre: o próprio cloudflared pede um endereço, que vale só desta vez.
        ligar(porta, null, parou);
    }

    static void esquecer() { guardado().delete(); }

    private static JSONObject carregar() throws Exception {
        try (InputStream i = new FileInputStream(guardado())) { return new JSONObject(ler(i)); } catch (IOException | JSONException novo) { }
        JSONObject r = new JSONObject(pedir("POST", "https://api.trycloudflare.com/tunnel", "application/json", "", 35)).getJSONObject("result");
        String nome = r.getString("hostname");
        if (!nome.endsWith(".trycloudflare.com")) throw new IOException("resposta inesperada");
        JSONObject s = new JSONObject().put("AccountTag", r.getString("account_tag")).put("TunnelSecret", r.getString("secret")).put("TunnelID", r.getString("id")).put("Host", nome).put("Born", System.currentTimeMillis());
        try (FileOutputStream o = new FileOutputStream(guardado())) { o.write(s.toString().getBytes(StandardCharsets.UTF_8)); }
        return s;
    }

    private static Exception cheio() { return new Exception(Blay.tr("o serviço de link está com limite de uso agora; tente de novo em alguns minutos", "the link service is over its usage limit right now; try again in a few minutes")); }

    private static void ligar(int porta, JSONObject s, BooleanSupplier parou) throws Exception {
        fechar();
        File casa = Blay.eu.getFilesDir(), vazio = new File(casa, "tunnel.yml");
        new FileOutputStream(vazio).close();
        List<String> c = new ArrayList<>(Arrays.asList(Blay.eu.getApplicationInfo().nativeLibraryDir + "/libcloudflared.so", "tunnel", "--no-autoupdate", "--config", vazio.getPath()));
        if (s != null) { Collections.addAll(c, "--ha-connections", "1", "--credentials-file", guardado().getPath()); }
        Collections.addAll(c, "--url", "http://127.0.0.1:" + porta);
        if (s != null) { Collections.addAll(c, "run", s.getString("TunnelID")); endereco = "https://" + s.getString("Host"); }
        ProcessBuilder b = new ProcessBuilder(c);
        b.environment().put("HOME", casa.getPath());
        b.environment().put("TMPDIR", Blay.eu.getCacheDir().getPath());
        b.redirectErrorStream(true);
        Process p = processo = b.start();
        Thread t = new Thread(() -> {
            try (BufferedReader r = new BufferedReader(new InputStreamReader(p.getInputStream(), StandardCharsets.UTF_8))) {
                for (String l; (l = r.readLine()) != null; ) {
                    if (p != processo) continue;
                    Matcher m = LINK.matcher(l);
                    if (s == null && m.find()) endereco = m.group();
                    if (l.contains("Registered tunnel connection")) ligado = true;
                    if (l.contains(" ERR ") && !l.contains("was empty") && !l.contains("DNS local resolver") || l.contains("failed with status") || l.contains("panic")) ultimo = l;
                }
            } catch (IOException fechou) { }
        }, "túnel");
        t.setDaemon(true);
        t.start();
        long fim = System.nanoTime() + 40_000_000_000L;
        while (System.nanoTime() < fim && p.isAlive() && !parou.getAsBoolean()) {
            if (ligado && !endereco.isEmpty()) { nasceu = System.nanoTime(); return; }
            // A Cloudflare não conhece mais o endereço guardado.
            if (s != null && (ultimo.contains("Unauthorized") || ultimo.contains("not found"))) { esquecer(); break; }
            Thread.sleep(100);
        }
        String l = ultimo;
        fechar();
        if (parou.getAsBoolean()) throw new Exception("");
        if (!l.isEmpty()) Nucleo.anotar("túnel: " + l);
        limite = l.contains("429") || l.contains("1015");
        if (limite) throw cheio();
        throw new Exception(Blay.tr("sem resposta da internet; confira sua conexão", "no answer from the internet; check your connection"));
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

    static String pedir(String metodo, String url, String aceita, String corpo, int segundos) throws IOException {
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