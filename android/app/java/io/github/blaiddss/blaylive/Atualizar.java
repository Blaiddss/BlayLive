package io.github.blaiddss.blaylive;

import android.content.Intent;
import android.net.Uri;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.security.MessageDigest;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Versão nova do aplicativo: o site diz qual é, o APK vem do GitHub e quem instala é o Android. */
final class Atualizar {
    private static final String ONDE = "https://blaiddss.github.io/BlayLive/android.txt", APK = "https://github.com/Blaiddss/BlayLive/releases/download/android-v%s/BlayLive.apk";
    /** Uma linha: a versão e o SHA-256 do APK dela. */
    private static final Pattern LINHA = Pattern.compile("^(\\d{1,4}(?:\\.\\d{1,4}){2}) ([0-9a-f]{64})\\s*$");
    static volatile String nova = "", erro = "";
    /** Quanto já baixou, de 0 a 100; -1 = parado. */
    static volatile int feito = -1;
    private static volatile String soma = "";
    private static volatile long olhou;

    static File arquivo() { return new File(Blay.eu.getCacheDir(), "atualizacao.apk"); }

    static String versao() {
        try { return Blay.eu.getPackageManager().getPackageInfo(Blay.eu.getPackageName(), 0).versionName; } catch (Exception e) { return "0.0.0"; }
    }

    /** Pergunta no máximo uma vez por hora. Sem internet, tenta de novo quando o aplicativo voltar para a tela. */
    static void olhar() {
        long agora = System.nanoTime();
        if (feito >= 0 || olhou != 0 && agora - olhou < 3_600_000_000_000L) return;
        new Thread(() -> {
            try {
                Matcher m = LINHA.matcher(Tunel.pedir("GET", ONDE, "text/plain", null, 10));
                if (!m.find()) return;
                olhou = agora;
                if (feito >= 0) return;
                if (maior(m.group(1), versao())) { soma = m.group(2); nova = m.group(1); } else { nova = ""; arquivo().delete(); }
            } catch (IOException semInternet) { }
        }, "versão nova").start();
    }

    private static boolean maior(String a, String b) {
        String[] x = a.split("\\."), y = b.split("\\.");
        for (int i = 0; i < 3; i++) {
            int p = Integer.parseInt(x[i]), q = i < y.length ? Integer.parseInt(y[i]) : 0;
            if (p != q) return p > q;
        }
        return false;
    }

    static synchronized void baixar() {
        if (feito >= 0 || nova.isEmpty()) return;
        erro = "";
        feito = 0;
        String versao = nova, certo = soma;
        new Thread(() -> {
            try {
                File f = arquivo();
                if (!f.exists() || !certo.equals(conferir(f))) trazer(String.format(APK, versao), f, certo);
                instalar(f);
            } catch (Exception e) {
                Nucleo.anotar("atualizar: " + e);
                erro = Blay.tr("Não consegui baixar. Confira a internet e tente de novo.", "Could not download it. Check your connection and try again.");
            } finally { feito = -1; }
        }, "atualizar").start();
    }

    private static void trazer(String url, File f, String certo) throws Exception {
        HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
        try {
            c.setConnectTimeout(15_000);
            c.setReadTimeout(30_000);
            if (c.getResponseCode() != 200) throw new IOException("HTTP " + c.getResponseCode());
            long total = Math.max(1, c.getContentLengthLong()), tem = 0;
            byte[] b = new byte[1 << 16];
            try (InputStream i = c.getInputStream(); OutputStream o = new FileOutputStream(f)) {
                for (int n; (n = i.read(b)) > 0; ) { o.write(b, 0, n); tem += n; feito = (int) Math.min(99, tem * 100 / total); }
            }
        } finally { c.disconnect(); }
        if (!certo.equals(conferir(f))) { f.delete(); throw new IOException("arquivo diferente do publicado"); }
    }

    private static String conferir(File f) throws Exception {
        MessageDigest d = MessageDigest.getInstance("SHA-256");
        byte[] b = new byte[1 << 16];
        try (InputStream i = new java.io.FileInputStream(f)) { for (int n; (n = i.read(b)) > 0; ) d.update(b, 0, n); }
        StringBuilder s = new StringBuilder();
        for (byte x : d.digest()) s.append(String.format("%02x", x));
        return s.toString();
    }

    /** O Android mostra a confirmação e, na primeira vez, pede para permitir que o BlayLive instale aplicativos. */
    private static void instalar(File f) {
        Uri u = Uri.parse("content://" + Blay.eu.getPackageName() + ".atualizacao/" + f.getName());
        Blay.eu.startActivity(new Intent(Intent.ACTION_VIEW).setDataAndType(u, Entrega.TIPO).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_GRANT_READ_URI_PERMISSION));
    }
}