package io.github.blaiddss.blaylive;

import static io.github.blaiddss.blaylive.Blay.tr;

import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ServiceInfo;
import android.graphics.PixelFormat;
import android.graphics.Point;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.Icon;
import android.hardware.display.DisplayManager;
import android.hardware.display.VirtualDisplay;
import android.media.projection.MediaProjection;
import android.media.projection.MediaProjectionManager;
import android.net.Uri;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.provider.DocumentsContract;
import android.provider.MediaStore;
import android.provider.Settings;
import android.view.Display;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.WindowManager;
import android.widget.ImageView;
import java.io.File;
import java.io.FileInputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.text.SimpleDateFormat;
import java.util.Date;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONException;
import org.json.JSONObject;

/** Mantém a transmissão e os clipes ligados, mesmo com o aplicativo fora da tela. */
public final class Servico extends Service {
    static final String INICIAR = "iniciar", LIGAR = "ligar", PARAR = "parar", SALVAR = "salvar", APLICAR = "aplicar";
    private static final int AVISO = 1;

    static volatile Servico eu;
    static volatile boolean live, clipe, salvando;
    /** O link já pode ser enviado, mas quem abrir ainda espera o endereço existir na internet. */
    private static volatile boolean abrindo;
    private static volatile String passo = "", link = "", erro = "", recado = "", ultimo = "", ultimoErro = "";
    private static volatile Uri ultimoArquivo;
    private static volatile long desde, recadoEm, ultimoEm;
    private static volatile float fps, mbps;

    private final Handler tela = new Handler(Looper.getMainLooper());
    private HandlerThread fio;
    private Handler mao;
    private final ExecutorService discos = Executors.newSingleThreadExecutor(), fita = Executors.newSingleThreadExecutor();
    private MediaProjection projecao;
    private VirtualDisplay espelho;
    private Imagem imagem;
    private final Som[] som = new Som[2];
    private final int[] falhas = new int[2];
    private boolean app, desligando;
    private long base, conta;
    private int bits, calma;
    private volatile int vezLive;
    private PowerManager.WakeLock acordado;
    private ImageView botao;

    static void mandar(Context c, String acao, int qual) {
        c.startService(new Intent(c, Servico.class).setAction(acao).putExtra("qual", qual));
    }

    static JSONObject estado() throws JSONException {
        long agora = System.currentTimeMillis();
        JSONObject o = new JSONObject();
        o.put("live", live).put("clipe", clipe).put("capturando", eu != null && eu.projecao != null).put("passo", passo).put("link", link).put("abrindo", abrindo).put("erro", erro);
        o.put("recado", agora - recadoEm < 6000 ? recado : "").put("desde", desde).put("agora", agora);
        o.put("fps", Math.round(fps)).put("mbps", Math.round(mbps * 10) / 10.0).put("assistindo", live ? Nucleo.assistindo() : 0);
        o.put("tem", clipe ? Math.floor(Nucleo.fitaTem()) : 0).put("salvando", salvando).put("semVolume", clipe && Som.semVolume());
        o.put("salvo", agora - ultimoEm < 6000 ? ultimo : "").put("salvoErro", agora - ultimoEm < 6000 ? ultimoErro : "").put("temClipe", ultimoArquivo != null).put("micErro", clipe ? Microfone.problema : "");
        return o;
    }

    static Uri ultimoClipe() { return ultimoArquivo; }

    private static void recado(String t) { recado = t; recadoEm = System.currentTimeMillis(); }

    @Override public IBinder onBind(Intent i) { return null; }

    @Override public void onCreate() {
        eu = this;
        fio = new HandlerThread("serviço");
        fio.start();
        mao = new Handler(fio.getLooper());
        base = System.nanoTime();
        acordado = getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "BlayLive:live");
        getSystemService(DisplayManager.class).registerDisplayListener(giro, mao);
        NotificationChannel c = new NotificationChannel("ligado", tr("Transmissão e clipes", "Stream and clips"), NotificationManager.IMPORTANCE_LOW);
        c.setShowBadge(false);
        getSystemService(NotificationManager.class).createNotificationChannel(c);
    }

    @Override public int onStartCommand(Intent i, int f, int id) {
        String acao = i == null ? "" : String.valueOf(i.getAction());
        int qual = i == null ? 0 : i.getIntExtra("qual", 0);
        switch (acao) {
            case INICIAR:
                // O Android exige o aviso fixo antes de liberar a captura.
                fixar(qual == Nucleo.CLIPE);
                Intent dados = i.getParcelableExtra("dados");
                app = i.getBooleanExtra("app", false);
                mao.post(() -> { if (abrir(dados)) ligar(qual); });
                break;
            case LIGAR: mao.post(() -> { if (projecao != null) ligar(qual); else sair(); }); break;
            case PARAR: mao.post(() -> desligar(qual)); break;
            case APLICAR: mao.post(() -> { aplicar(); if (projecao == null) sair(); }); break;
            case SALVAR: if (clipe) salvar(); else if (projecao == null) sair(); break;
            default: if (projecao == null) sair();
        }
        return START_NOT_STICKY;
    }

    /** Com um microfone escolhido para os clipes, o Android precisa saber que ele será usado com o jogo na frente. */
    private void fixar(boolean clipes) {
        boolean mic = clipes && Build.VERSION.SDK_INT >= 30 && Blay.num("clipe_mic", 0) != 0 && checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED;
        int tela = ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION;
        try { startForeground(AVISO, aviso(), mic ? tela | ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE : tela); }
        catch (RuntimeException e) { if (!mic) throw e; Nucleo.anotar("microfone no aviso: " + e); startForeground(AVISO, aviso(), tela); }
    }

    // ---------- captura

    private final MediaProjection.Callback aoParar = new MediaProjection.Callback() {
        @Override public void onStop() {
            if (desligando) return;
            if (live || clipe) erro = tr("O Android encerrou a captura da tela.", "Android ended the screen capture.");
            tudo();
        }
        @Override public void onCapturedContentResize(int w, int h) { if (app) mudar(w, h); }
    };

    private final DisplayManager.DisplayListener giro = new DisplayManager.DisplayListener() {
        @Override public void onDisplayAdded(int i) {}
        @Override public void onDisplayRemoved(int i) {}
        @Override public void onDisplayChanged(int i) {
            if (i == Display.DEFAULT_DISPLAY) tela.post(Servico.this::arrumarBotao);
            if (i != Display.DEFAULT_DISPLAY || imagem == null || app) return;
            Point t = tamanho();
            mudar(t.x, t.y);
        }
    };

    private Point tamanho() {
        Point t = new Point();
        getSystemService(DisplayManager.class).getDisplay(Display.DEFAULT_DISPLAY).getRealSize(t);
        return t;
    }

    private boolean abrir(Intent dados) {
        try {
            if (projecao != null) return true;
            erro = "";
            projecao = getSystemService(MediaProjectionManager.class).getMediaProjection(Activity.RESULT_OK, dados);
            projecao.registerCallback(aoParar, mao);
            Point t = tamanho();
            imagem = new Imagem(t.x, t.y, base, new Runnable[]{() -> mao.post(() -> refazer(0)), () -> mao.post(() -> refazer(1))});
            espelho = projecao.createVirtualDisplay("BlayLive", t.x, t.y, getResources().getConfiguration().densityDpi, DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, imagem.entrada, null, mao);
            mao.postDelayed(segundo, 1000);
            return true;
        } catch (Exception e) {
            Nucleo.anotar("captura: " + e);
            erro = tr("Não consegui capturar a tela: ", "Could not capture the screen: ") + e.getMessage();
            tudo();
            return false;
        }
    }

    private void mudar(int w, int h) {
        if (imagem == null || w < 2 || h < 2) return;
        int[] t = imagem.tamanho();
        if (t[0] == w && t[1] == h) return;
        try {
            imagem.tamanho(w, h);
            espelho.resize(w, h, getResources().getConfiguration().densityDpi);
        } catch (Exception e) { Nucleo.anotar("girar: " + e); }
        for (int q = 0; q < 2; q++) if (ligado(q)) saida(q);
    }

    private static boolean ligado(int q) { return q == Nucleo.LIVE ? live : clipe; }

    /** O codificador falhou: refaz só essa saída, no mesmo link. */
    private final long[] falhou = new long[2];
    private void refazer(int q) {
        if (!ligado(q)) return;
        // Só desiste se falhar cinco vezes seguidas, sem funcionar entre uma e outra.
        long agora = System.nanoTime();
        if (agora - falhou[q] > 5_000_000_000L) falhas[q] = 0;
        falhou[q] = agora;
        if (++falhas[q] > 5) { erro = tr("O codificador de vídeo parou.", "The video encoder stopped."); desligar(q); return; }
        mao.postDelayed(() -> { if (ligado(q)) saida(q); }, 300);
    }

    private void saida(int q) {
        try {
            int[] c = Blay.qualidade(q);
            usado[q] = escolha(q);
            imagem.saida(q, c[0], c[1], Blay.num("cpu", 0) == 1);
            if (q == Nucleo.LIVE) { bits = imagem.codificador(q).alvo; calma = 0; }
        } catch (Exception e) {
            Nucleo.anotar("saída " + q + ": " + e);
            erro = tr("Não consegui iniciar o vídeo: ", "Could not start the video: ") + e.getMessage();
            desligar(q);
        }
    }

    private void ligar(int q) {
        if (ligado(q)) return;
        erro = "";
        falhas[q] = 0;
        boolean comSom = checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED;
        if (q == Nucleo.LIVE) {
            String codigo = Tunel.codigo();
            int porta = Nucleo.abrir(codigo);
            if (porta == 0) { erro = tr("Não consegui abrir o servidor.", "Could not start the server."); if (!clipe) tudo(); return; }
            link = ""; abrindo = false; fps = mbps = 0; passo = tr("Preparando", "Getting ready");
            desde = System.currentTimeMillis();
            live = true;
            int vez = ++vezLive;
            new Thread(() -> publicar(porta, codigo, vez), "link").start();
            acordado.acquire();
        } else {
            long total = memoria();
            Nucleo.fitaAbrir(Blay.segundos(), Math.max(64L << 20, Math.min(256L << 20, total / 24)), new File(getCacheDir(), "fita").getPath());
            clipe = true;
            fixar(true);
        }
        saida(q);
        if (!ligado(q)) return;
        if (comSom) som[q] = new Som(projecao, q, base);
        else recado(tr("Sem som: falta permitir o áudio nas configurações do Android.", "No sound: audio permission is missing in Android settings."));
        mostrar();
    }

    private long memoria() {
        android.app.ActivityManager.MemoryInfo m = new android.app.ActivityManager.MemoryInfo();
        getSystemService(android.app.ActivityManager.class).getMemoryInfo(m);
        return m.totalMem;
    }

    private void desligar(int q) {
        if (ligado(q)) {
            if (q == Nucleo.LIVE) { live = false; vezLive++; link = passo = ""; abrindo = false; Nucleo.fechar(); if (acordado.isHeld()) acordado.release(); }
            else clipe = false;
            if (som[q] != null) { som[q].parar(); som[q] = null; }
            try { if (imagem != null) imagem.saida(q, 0, 0, false); } catch (Exception e) { Nucleo.anotar("parar: " + e); }
            if (q == Nucleo.CLIPE) { Nucleo.fitaFechar(); if (live) fixar(false); }
        }
        if (live || clipe) mostrar(); else tudo();
    }

    private void tudo() {
        if (desligando) return;
        if (live || clipe) { boolean l = live, c = clipe; if (l && c) desligar(0); if (live) { desligar(0); return; } if (clipe) { desligar(1); return; } }
        desligando = true;
        mao.removeCallbacks(segundo);
        if (espelho != null) { espelho.release(); espelho = null; }
        if (imagem != null) { imagem.fechar(); imagem = null; }
        if (projecao != null) { projecao.unregisterCallback(aoParar); projecao.stop(); projecao = null; }
        sair();
    }

    private void sair() { tela.post(() -> { soltarBotao(); stopForeground(STOP_FOREGROUND_REMOVE); stopSelf(); }); }

    /** Qualidade, duração, botão ou idioma mudaram com tudo ligado: o link continua o mesmo. */
    private void aplicar() {
        if (imagem == null) return;
        for (int q = 0; q < 2; q++) {
            if (!ligado(q)) continue;
            if (!escolha(q).equals(usado[q])) saida(q);
        }
        if (clipe) { Nucleo.fitaTempo(Blay.segundos()); fixar(true); }
        mostrar();
    }
    private final String[] usado = new String[2];
    private static String escolha(int q) { return Blay.qualidade(q)[0] + "/" + Blay.qualidade(q)[1] + "/" + Blay.num("cpu", 0); }

    private final Runnable segundo = new Runnable() {
        @Override public void run() {
            mao.postDelayed(this, 1000);
            long agora = System.nanoTime();
            float t = conta == 0 ? 1 : (agora - conta) / 1e9f;
            conta = agora;
            if (clipe) fita.execute(Nucleo::fitaDisco);
            if (!live || imagem == null) return;
            Codificador c = imagem.codificador(Nucleo.LIVE);
            if (c == null) return;
            int n = c.quadros;
            c.quadros = 0;
            fps = n / t;
            mbps = Nucleo.enviados() * 8 / 1e6f / t;
            // Ajuste à internet, como no Windows: só baixa se pelo menos metade estiver travando.
            int travou = Nucleo.travadas(), novo = bits;
            if (travou > 0 && travou * 2 >= Nucleo.assistindo()) { calma = 0; novo = (int) Math.max(bits * .75, c.alvo * .25); }
            else if (++calma % 10 == 0) novo = (int) Math.min(bits * 1.2, c.alvo);
            if (novo != bits) { bits = novo; c.bits(novo); }
        }
    };

    // ---------- link

    /** Mostra o link curto assim que ele existe; quem abrir cedo demais espera em uma página que entra sozinha (servidor/worker.js). */
    private void publicar(int porta, String codigo, int vez) {
        String ruim = "", completo = null;
        for (int n = 0; n < 3 && completo == null && vez == vezLive; n++) {
            try {
                completo = Tunel.garantir(porta, p -> { if (vez == vezLive) passo = p; }, () -> vez != vezLive) + "/" + codigo;
            } catch (Exception e) {
                ruim = String.valueOf(e.getMessage());
                if (Tunel.limite) break;
                try { Thread.sleep(1000); } catch (InterruptedException x) { return; }
            }
        }
        if (vez != vezLive) return;
        if (completo == null) { Nucleo.anotar("link: " + ruim); erro = tr("Não consegui criar o link: ", "Could not create the link: ") + ruim; return; }
        String curto = Tunel.encurtar(completo, codigo);
        if (vez != vezLive) return;
        if (curto == null) recado(tr("O encurtador não respondeu, então desta vez o link é o completo.", "The link shortener did not answer, so this time you get the full link."));
        boolean pronto = Tunel.conferido();
        passo = tr("Liberando o link", "Activating the link");
        // O completo só serve depois que o endereço existe: antes disso, daria erro para quem abre.
        if (curto != null) link = curto; else if (pronto) link = completo;
        abrindo = !pronto;
        tela.post(this::mostrar);
        try {
            for (long inicio = System.currentTimeMillis(); vez == vezLive; Thread.sleep(pronto ? 500 : Tunel.PERGUNTA)) {
                if (!Tunel.vivo()) { link = ""; abrindo = false; erro = tr("O link caiu. Pare e comece de novo para gerar outro.", "The link went down. Stop and start again to get a new one."); return; }
                if (pronto) continue;
                pronto = Tunel.pronto();
                if (vez != vezLive) return;
                if (pronto) { if (curto == null) link = completo; abrindo = false; tela.post(this::mostrar); }
                else if (System.currentTimeMillis() - inicio > Tunel.PACIENCIA) { link = ""; abrindo = false; Tunel.esquecer(); Tunel.fechar(); erro = tr("O endereço do link não ficou pronto. Pare e comece de novo.", "The link address never got ready. Stop and start again."); return; }
            }
        } catch (InterruptedException fim) { }
    }
    // ---------- clipes

    void salvar() {
        if (salvando) return;
        salvando = true;
        discos.execute(() -> {
            File tmp = new File(getCacheDir(), "clipe.mp4");
            try {
                String r = Nucleo.fitaSalvar(tmp.getPath());
                if (r == null || r.isEmpty()) throw new Exception(tr("ainda não há nada gravado", "nothing recorded yet"));
                if (r.startsWith("!")) throw new Exception(r.substring(1));
                ultimoArquivo = guardar(tmp);
                int s = Math.round(Math.min(Float.parseFloat(r), Blay.segundos()));
                ultimo = s >= 60 ? s / 60 + ":" + String.format(Locale.ROOT, "%02d", s % 60) : s + " s";
                ultimoErro = "";
                if (Blay.num("clipe_aviso", 1) == 1) {
                    Vibrator v = getSystemService(Vibrator.class);
                    if (v != null) v.vibrate(VibrationEffect.createWaveform(new long[]{0, 40, 70, 40}, -1));
                }
            } catch (Exception e) {
                Nucleo.anotar("clipe: " + e);
                ultimo = "";
                ultimoErro = String.valueOf(e.getMessage());
            } finally {
                tmp.delete();
                ultimoEm = System.currentTimeMillis();
                salvando = false;
                tela.post(this::mostrar);
                tela.postDelayed(this::mostrar, 6100);
            }
        });
    }

    /** Vai para a galeria (Movies/BlayLive) ou para a pasta que a pessoa escolheu. */
    private Uri guardar(File f) throws Exception {
        ContentResolver r = getContentResolver();
        String nome = "BlayLive " + new SimpleDateFormat("yyyy-MM-dd HH-mm-ss", Locale.ROOT).format(new Date()) + ".mp4", pasta = Blay.texto("clipe_pasta", "");
        if (!pasta.isEmpty()) {
            Uri raiz = Uri.parse(pasta);
            Uri u = null;
            try {
                u = DocumentsContract.createDocument(r, DocumentsContract.buildDocumentUriUsingTree(raiz, DocumentsContract.getTreeDocumentId(raiz)), "video/mp4", nome);
                if (u == null) throw new Exception("pasta");
                copiar(r, f, u);
                return u;
            } catch (Exception e) {
                Nucleo.anotar("pasta: " + e);
                if (u != null) try { DocumentsContract.deleteDocument(r, u); } catch (Exception x) { }
                recado(tr("A pasta escolhida não abriu, então o clipe foi para a galeria.", "The chosen folder did not open, so the clip went to the gallery."));
            }
        }
        ContentValues v = new ContentValues();
        v.put(MediaStore.Video.Media.DISPLAY_NAME, nome);
        v.put(MediaStore.Video.Media.MIME_TYPE, "video/mp4");
        v.put(MediaStore.Video.Media.RELATIVE_PATH, "Movies/BlayLive");
        v.put(MediaStore.Video.Media.IS_PENDING, 1);
        Uri u = r.insert(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, v);
        if (u == null) throw new Exception(tr("a galeria não respondeu", "the gallery did not answer"));
        try { copiar(r, f, u); } catch (Exception e) { r.delete(u, null, null); throw e; }
        v.clear();
        v.put(MediaStore.Video.Media.IS_PENDING, 0);
        r.update(u, v, null, null);
        return u;
    }

    private static void copiar(ContentResolver r, File de, Uri para) throws Exception {
        try (InputStream i = new FileInputStream(de); OutputStream o = r.openOutputStream(para)) {
            if (o == null) throw new Exception("arquivo");
            byte[] b = new byte[1 << 18];
            for (int n; (n = i.read(b)) > 0; ) o.write(b, 0, n);
        }
    }

    // ---------- aviso fixo e botão flutuante

    void mostrar() {
        tela.post(() -> {
            if (!live && !clipe || desligando) return;
            getSystemService(NotificationManager.class).notify(AVISO, aviso());
            if (clipe && Blay.num("botao", 0) == 1 && Settings.canDrawOverlays(this) && !MainActivity.naTela) porBotao(); else soltarBotao();
        });
    }

    private PendingIntent toque(String acao, int qual) {
        return PendingIntent.getService(this, acao.hashCode() + qual, new Intent(this, Servico.class).setAction(acao).putExtra("qual", qual), PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    private Notification aviso() {
        String salvo = System.currentTimeMillis() - ultimoEm < 6000 ? (ultimo.isEmpty() ? tr("O clipe não foi salvo", "The clip was not saved") : tr("Clipe salvo", "Clip saved") + " · " + ultimo) : "";
        String titulo = !salvo.isEmpty() ? salvo : live && clipe ? tr("Ao vivo e pronto para clipar", "Live and ready to clip") : live ? tr("Ao vivo", "Live") : clipe ? tr("Pronto para clipar", "Ready to clip") : tr("Preparando", "Getting ready");
        Notification.Builder b = new Notification.Builder(this, "ligado").setSmallIcon(R.drawable.aviso).setContentTitle(titulo).setOngoing(true).setOnlyAlertOnce(true).setVisibility(Notification.VISIBILITY_PUBLIC)
            .setContentIntent(PendingIntent.getActivity(this, 0, new Intent(this, MainActivity.class), PendingIntent.FLAG_IMMUTABLE));
        if (live && !link.isEmpty()) b.setContentText(link.replace("https://", ""));
        if (Build.VERSION.SDK_INT >= 31) b.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE);
        if (clipe) b.addAction(new Notification.Action.Builder(Icon.createWithResource(this, R.drawable.clipar), tr("Clipar agora", "Clip now"), toque(SALVAR, 1)).build());
        if (live) b.addAction(new Notification.Action.Builder(null, tr("Parar live", "Stop live"), toque(PARAR, 0)).build());
        if (clipe) b.addAction(new Notification.Action.Builder(null, tr("Parar clipes", "Clips off"), toque(PARAR, 1)).build());
        return b.build();
    }

    private void porBotao() {
        if (botao != null) return;
        float d = getResources().getDisplayMetrics().density;
        ImageView v = new ImageView(this);
        GradientDrawable g = new GradientDrawable();
        g.setShape(GradientDrawable.OVAL);
        g.setColor(0xB0101012);
        g.setStroke((int) d, 0x60FFFFFF);
        v.setBackground(g);
        v.setImageResource(R.drawable.clipar);
        int m = (int) (14 * d);
        v.setPadding(m, m, m, m);
        v.setContentDescription(tr("Clipar agora", "Clip now"));
        WindowManager.LayoutParams l = new WindowManager.LayoutParams((int) (52 * d), (int) (52 * d), WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE, PixelFormat.TRANSLUCENT);
        l.gravity = Gravity.TOP | Gravity.START;
        lugar(l);
        WindowManager w = getSystemService(WindowManager.class);
        float[] de = new float[4];
        boolean[] andou = {false};
        v.setOnTouchListener((x, e) -> {
            switch (e.getActionMasked()) {
                case MotionEvent.ACTION_DOWN: de[0] = e.getRawX(); de[1] = e.getRawY(); de[2] = l.x; de[3] = l.y; andou[0] = false; v.setAlpha(.6f); return true;
                case MotionEvent.ACTION_MOVE:
                    float dx = e.getRawX() - de[0], dy = e.getRawY() - de[1];
                    if (andou[0] || Math.hypot(dx, dy) > 10 * d) { andou[0] = true; l.x = (int) (de[2] + dx); l.y = (int) (de[3] + dy); w.updateViewLayout(v, l); }
                    return true;
                case MotionEvent.ACTION_UP:
                    v.setAlpha(1);
                    if (andou[0]) {
                        Point t = tamanho();
                        Blay.guardar("botao_x", 1000 * Math.max(0, Math.min(t.x - l.width, l.x)) / Math.max(1, t.x - l.width));
                        Blay.guardar("botao_y", 1000 * Math.max(0, Math.min(t.y - l.height, l.y)) / Math.max(1, t.y - l.height));
                    } else v.performClick();
                    return true;
                default: v.setAlpha(1); return true;
            }
        });
        v.setOnClickListener(x -> salvar());
        try { w.addView(v, l); botao = v; } catch (RuntimeException e) { Nucleo.anotar("botão: " + e); }
    }

    /** O lugar é guardado em milésimos da tela: girando o celular, o botão continua na mesma borda. */
    private void lugar(WindowManager.LayoutParams l) {
        Point t = tamanho();
        l.x = Math.min(1000, Blay.num("botao_x", 1000)) * (t.x - l.width) / 1000;
        l.y = Math.min(1000, Blay.num("botao_y", 350)) * (t.y - l.height) / 1000;
    }

    private void arrumarBotao() {
        if (botao == null) return;
        WindowManager.LayoutParams l = (WindowManager.LayoutParams) botao.getLayoutParams();
        lugar(l);
        try { getSystemService(WindowManager.class).updateViewLayout(botao, l); } catch (RuntimeException e) { }
    }

    private void soltarBotao() {
        if (botao == null) return;
        try { getSystemService(WindowManager.class).removeView(botao); } catch (RuntimeException e) { }
        botao = null;
    }

    @Override public void onDestroy() {
        getSystemService(DisplayManager.class).unregisterDisplayListener(giro);
        soltarBotao();
        if (acordado.isHeld()) acordado.release();
        fio.quitSafely();
        fita.shutdown();
        discos.shutdown();
        eu = null;
        if (!MainActivity.aberta) Tunel.fechar();
    }
}