package io.github.blaiddss.blaylive;

import android.Manifest;
import android.annotation.SuppressLint;
import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Insets;
import android.media.projection.MediaProjectionConfig;
import android.media.projection.MediaProjectionManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.DocumentsContract;
import android.provider.Settings;
import android.view.WindowInsets;
import android.webkit.JavascriptInterface;
import android.webkit.WebResourceRequest;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import java.util.ArrayList;
import org.json.JSONObject;

/** A tela do aplicativo: as páginas ficam em assets/ e nada vem da internet. */
public final class MainActivity extends Activity {
    private static final int CAPTURA = 1, PASTA = 2, PERMISSOES = 3;
    static volatile boolean aberta;
    private WebView v;
    private int pedido = -1;
    private String bordas = "";

    @SuppressLint("SetJavaScriptEnabled")
    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        aberta = true;
        if (b != null) pedido = b.getInt("pedido", -1);
        if (Build.VERSION.SDK_INT >= 30) getWindow().setDecorFitsSystemWindows(false);
        getWindow().setStatusBarColor(0);
        getWindow().setNavigationBarColor(0);
        getWindow().setNavigationBarContrastEnforced(false);
        v = new WebView(this);
        v.setBackgroundColor(0xff050505);
        v.setOverScrollMode(WebView.OVER_SCROLL_NEVER);
        v.setVerticalScrollBarEnabled(false);
        v.getSettings().setJavaScriptEnabled(true);
        v.getSettings().setAllowFileAccess(false);
        v.getSettings().setAllowContentAccess(false);
        v.getSettings().setTextZoom(100);
        v.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView w, WebResourceRequest r) { return true; }
            @Override public void onPageFinished(WebView w, String u) { w.evaluateJavascript(bordas, null); aba(getIntent()); }
        });
        v.addJavascriptInterface(new Ponte(), "Android");
        v.setOnApplyWindowInsetsListener((w, i) -> {
            int c, f;
            if (Build.VERSION.SDK_INT >= 30) { Insets x = i.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout()); c = x.top; f = x.bottom; }
            else { c = i.getSystemWindowInsetTop(); f = i.getSystemWindowInsetBottom(); }
            float d = getResources().getDisplayMetrics().density;
            bordas = "document.documentElement.style.setProperty('--cima','" + c / d + "px');document.documentElement.style.setProperty('--baixo','" + f / d + "px')";
            v.evaluateJavascript(bordas, null);
            return i;
        });
        setContentView(v);
        v.loadUrl("file:///android_asset/index.html");
    }

    private void aba(Intent i) { if (i != null && "clipar".equals(i.getStringExtra("aba"))) { i.removeExtra("aba"); v.evaluateJavascript("aba('clipar')", null); } }

    @Override protected void onNewIntent(Intent i) { super.onNewIntent(i); aba(i); }
    @Override protected void onSaveInstanceState(Bundle b) { super.onSaveInstanceState(b); b.putInt("pedido", pedido); }
    /** Com o BlayLive na frente, o botão flutuante sai de cima dos botões daqui. */
    static volatile boolean naTela;
    private static void naTela(boolean sim) { naTela = sim; Servico s = Servico.eu; if (s != null) s.mostrar(); }
    // O link demora uns segundos para nascer: a espera corre enquanto a pessoa escolhe.
    @Override protected void onStart() {
        super.onStart();
        naTela(true);
        Atualizar.olhar();
        v.removeCallbacks(guardarLink);
        new Thread(() -> { try {
            Tunel.garantir(Nucleo.porta(), p -> {}, () -> !aberta && !Servico.live);
            for (long inicio = System.currentTimeMillis(); aberta && !Servico.live && Tunel.vivo() && !Tunel.pronto() && System.currentTimeMillis() - inicio < Tunel.PACIENCIA; ) Thread.sleep(Tunel.PERGUNTA);
        } catch (Exception e) { Nucleo.anotar("preparar link: " + e.getMessage()); } }, "preparar link").start();
    }
    // Fora da tela e sem nada ligado, não gasta bateria com o link.
    private final Runnable guardarLink = () -> { if (Servico.eu == null) new Thread(Tunel::fechar).start(); };
    @Override protected void onStop() { super.onStop(); naTela(false); v.postDelayed(guardarLink, 60_000); }
    @Override protected void onResume() { super.onResume(); v.onResume(); }
    @Override protected void onPause() { super.onPause(); v.onPause(); }

    @Override protected void onDestroy() {
        super.onDestroy();
        aberta = false;
        v.removeCallbacks(guardarLink);
        v.destroy();
        if (Servico.eu == null) new Thread(Tunel::fechar).start();
    }

    private void ligar(int q) {
        ArrayList<String> falta = new ArrayList<>();
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) falta.add(Manifest.permission.RECORD_AUDIO);
        if (Build.VERSION.SDK_INT >= 33 && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) falta.add(Manifest.permission.POST_NOTIFICATIONS);
        pedido = q;
        if (falta.isEmpty()) capturar(); else requestPermissions(falta.toArray(new String[0]), PERMISSOES);
    }

    @Override public void onRequestPermissionsResult(int c, String[] p, int[] r) { if (c == PERMISSOES && pedido >= 0) capturar(); }

    private void capturar() {
        JSONObject o;
        try { o = Servico.estado(); if (o.getBoolean("capturando")) { Servico.mandar(this, Servico.LIGAR, pedido); return; } } catch (Exception e) { }
        MediaProjectionManager m = getSystemService(MediaProjectionManager.class);
        Intent i = Build.VERSION.SDK_INT < 34 ? m.createScreenCaptureIntent()
            : m.createScreenCaptureIntent(Blay.num("app", 0) == 1 ? MediaProjectionConfig.createConfigForUserChoice() : MediaProjectionConfig.createConfigForDefaultDisplay());
        startActivityForResult(i, CAPTURA);
    }

    @Override protected void onActivityResult(int c, int r, Intent d) {
        if (r != RESULT_OK || d == null) return;
        if (c == CAPTURA && pedido >= 0) {
            startForegroundService(new Intent(this, Servico.class).setAction(Servico.INICIAR).putExtra("dados", d).putExtra("qual", pedido).putExtra("app", Build.VERSION.SDK_INT >= 34 && Blay.num("app", 0) == 1));
        } else if (c == PASTA && d.getData() != null) {
            getContentResolver().takePersistableUriPermission(d.getData(), Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
            Blay.guardar("clipe_pasta", d.getData().toString());
        }
    }

    private void abrir(Intent i) { try { startActivity(i); } catch (RuntimeException e) { Nucleo.anotar("abrir: " + e); } }

    private final class Ponte {
        @JavascriptInterface public String estado() {
            try {
                JSONObject o = Servico.estado();
                for (String k : new String[]{"live_preset", "clipe_preset", "live_res", "clipe_res", "clipe_aviso"}) o.put(k, Blay.num(k, 1));
                for (String k : new String[]{"tema", "clipe_tempo", "app", "cpu", "botao", "clipe_mudo", "clipe_mic"}) o.put(k, Blay.num(k, 0));
                for (String k : new String[]{"clipe_som_volume", "clipe_mic_volume"}) o.put(k, Blay.num(k, 100));
                org.json.JSONArray mics = new org.json.JSONArray();
                for (int m = Microfone.CELULAR; m <= Microfone.USB; m++) if (Microfone.aparelho(m) != null) mics.put(m);
                o.put("mics", mics);
                for (String k : new String[]{"live_fps", "clipe_fps"}) o.put(k, Blay.num(k, 60));
                o.put("clipe_segundos", Blay.num("clipe_segundos", 120)).put("segundos", Blay.segundos()).put("ingles", Blay.ingles());
                o.put("android", Build.VERSION.SDK_INT).put("podeBotao", Settings.canDrawOverlays(MainActivity.this)).put("versao", Atualizar.versao());
                o.put("nova", Atualizar.nova).put("baixando", Atualizar.feito).put("novaErro", Atualizar.erro);
                String p = Blay.texto("clipe_pasta", "");
                o.put("pasta", p.isEmpty() ? "" : DocumentsContract.getTreeDocumentId(Uri.parse(p)).replaceFirst("^primary:", ""));
                android.graphics.Point t = new android.graphics.Point();
                getDisplay0().getRealSize(t);
                o.put("lado", Math.min(t.x, t.y)).put("comprido", Math.max(t.x, t.y));
                return o.toString();
            } catch (Exception e) { return "{}"; }
        }

        @SuppressWarnings("deprecation") private android.view.Display getDisplay0() { return getWindowManager().getDefaultDisplay(); }

        @JavascriptInterface public void guardar(String k, int n) {
            if (!k.matches("(live|clipe)_(preset|res|fps)|clipe_(tempo|segundos|aviso|mudo|mic|mic_volume|som_volume)|tema|ingles|app|cpu|botao")) return;
            Blay.guardar(k, n);
            runOnUiThread(() -> {
                if (Servico.eu != null) Servico.mandar(MainActivity.this, Servico.APLICAR, 0);
                if (k.equals("botao") && n == 1 && !Settings.canDrawOverlays(MainActivity.this)) abrir(new Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.parse("package:" + getPackageName())));
            });
        }

        @JavascriptInterface public void fazer(String o) {
            runOnUiThread(() -> {
                switch (o) {
                    case "live": ligar(Nucleo.LIVE); break;
                    case "clipe": ligar(Nucleo.CLIPE); break;
                    case "pararLive": Servico.mandar(MainActivity.this, Servico.PARAR, Nucleo.LIVE); break;
                    case "pararClipe": Servico.mandar(MainActivity.this, Servico.PARAR, Nucleo.CLIPE); break;
                    case "salvar": Servico.mandar(MainActivity.this, Servico.SALVAR, Nucleo.CLIPE); break;
                    case "copiar": getSystemService(ClipboardManager.class).setPrimaryClip(ClipData.newPlainText("BlayLive", link())); break;
                    case "mandar": abrir(Intent.createChooser(new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, link()), null)); break;
                    case "pasta": try { startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE), PASTA); } catch (RuntimeException e) { Nucleo.anotar("pasta: " + e); } break;
                    case "galeria": Blay.guardar("clipe_pasta", ""); break;
                    case "atualizar": if (!Servico.live && !Servico.clipe) Atualizar.baixar(); break;
                    case "ver": if (Servico.ultimoClipe() != null) abrir(new Intent(Intent.ACTION_VIEW).setDataAndType(Servico.ultimoClipe(), "video/mp4").addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)); break;
                    default:
                }
            });
        }

        private String link() { try { return Servico.estado().getString("link"); } catch (Exception e) { return ""; } }
    }
}