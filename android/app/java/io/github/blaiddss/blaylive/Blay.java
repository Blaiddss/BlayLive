package io.github.blaiddss.blaylive;

import android.app.Application;
import android.content.Context;
import android.content.SharedPreferences;
import java.util.Locale;

/** Escolhas da pessoa, guardadas só neste celular. */
public final class Blay extends Application {
    static Blay eu;
    private static SharedPreferences p;
    static final int[] LADOS = {720, 1080, 1440};
    static final int[] TEMPOS = {30, 60, 300};

    @Override public void onCreate() {
        super.onCreate();
        eu = this;
        p = getSharedPreferences("config", Context.MODE_PRIVATE);
        Nucleo.iniciar(getFilesDir().getPath());
    }

    static int num(String k, int d) { return p.getInt(k, d); }
    static String texto(String k, String d) { return p.getString(k, d); }
    static void guardar(String k, int v) { p.edit().putInt(k, v).apply(); }
    static void guardar(String k, String v) { p.edit().putString(k, v).apply(); }

    static boolean ingles() {
        int i = num("ingles", -1);
        return i < 0 ? !Locale.getDefault().getLanguage().equals("pt") : i == 1;
    }

    static String tr(String pt, String en) { return ingles() ? en : pt; }

    /** Lado menor da imagem e quadros por segundo: opção pronta ou personalizada. */
    static int[] qualidade(int saida) {
        String s = saida == Nucleo.LIVE ? "live_" : "clipe_";
        switch (num(s + "preset", 1)) {
            case 0: return new int[]{720, 30};
            case 1: return new int[]{1080, 60};
            case 2: return new int[]{1440, 60};
            default: return new int[]{LADOS[Math.max(0, Math.min(2, num(s + "res", 1)))], Math.max(15, Math.min(120, num(s + "fps", 60)))};
        }
    }

    static int segundos() {
        int t = num("clipe_tempo", 0);
        return t >= 0 && t < TEMPOS.length ? TEMPOS[t] : Math.max(5, Math.min(1200, num("clipe_segundos", 120)));
    }

    /** A mesma conta do Windows (src/engine.rs): 1080p60 fica perto de 8 Mbps; clipe leva 1,5 vez. */
    static int bits(int saida, int w, int h, int fps) {
        double k = Math.pow(w * (double) h / 2073600.0, .8) * Math.pow(fps / 60.0, .65);
        int b = (int) Math.max(1e6, Math.min(45e6, 8e6 * k));
        return saida == Nucleo.CLIPE ? b / 2 * 3 : b;
    }
}