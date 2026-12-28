package io.github.blaiddss.blaylive;

import android.app.PendingIntent;
import android.content.Intent;
import android.os.Build;
import android.service.quicksettings.Tile;
import android.service.quicksettings.TileService;

/** Botão "Clipar" nas configurações rápidas do Android: funciona dentro dos jogos. */
public final class Atalho extends TileService {
    @Override public void onStartListening() {
        Tile t = getQsTile();
        if (t == null) return;
        t.setState(Servico.clipe ? Tile.STATE_ACTIVE : Tile.STATE_INACTIVE);
        t.setLabel(Blay.tr("Clipar", "Clip"));
        t.updateTile();
    }

    @Override public void onClick() {
        Servico s = Servico.eu;
        if (Servico.clipe && s != null) { s.salvar(); return; }
        Intent i = new Intent(this, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK).putExtra("aba", "clipar");
        if (Build.VERSION.SDK_INT >= 34) startActivityAndCollapse(PendingIntent.getActivity(this, 1, i, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
        else startActivityAndCollapse(i);
    }
}