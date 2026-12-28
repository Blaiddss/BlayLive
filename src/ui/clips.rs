//! A aba Clipar. Tudo aqui é só dos clipes: nada muda na transmissão.
use super::*;
use crate::clip::{self, Place, Stage, MAX, MIN, TIMES};
use crate::keys;
use std::path::PathBuf;

/// O que a aba precisa lembrar entre um quadro e outro.
pub struct State {
    /// A tela ou janela em uso.
    pub source: Option<Source>,
    /// Escolhendo o atalho: as teclas já apertadas (`None` = ainda soltando as de antes).
    picking: Option<Option<Vec<u16>>>,
    /// Pasta escolhida na janela do Windows.
    folder: Arc<Mutex<Option<PathBuf>>>,
    choosing: Arc<AtomicBool>,
    /// Último clipe já avisado.
    seen: Instant,
}

impl Default for State {
    fn default() -> Self {
        Self { source: None, picking: None, folder: Default::default(), choosing: Default::default(), seen: Instant::now() }
    }
}

/// Botão da ponta direita de uma linha.
struct Choice<'a> {
    text: &'a str,
    on: bool,
}

/// Linha de vidro com um título à esquerda e botões à direita. Devolve o que foi clicado.
fn options(ui: &Ui, p: &Painter, r: Rect, id: &str, title: &str, note: &str, items: &[Choice]) -> Option<usize> {
    glass(p, r, 20.0, 0.0, 0.0);
    let pills: Vec<Pill> = items.iter().map(|c| Pill { text: c.text, icon: None, on: c.on, h: 38.0, font: 13.5 }).collect();
    let total: f32 = pills.iter().map(|b| pill_width(p, b) + 8.0).sum();
    let mut x = r.max.x - 13.0 - total + 8.0;
    let (left, y) = (r.min.x + 20.0, r.center().y);
    let room = x - left - 14.0;
    let up = if note.is_empty() { 0.0 } else { 10.0 };
    label(p, pos2(left, y - up), Align2::LEFT_CENTER, title, bold(14.5), INK, room);
    label(p, pos2(left, y + 10.0), Align2::LEFT_CENTER, note, body(12.5), SOFT, room);
    let mut hit = None;
    for (i, b) in pills.into_iter().enumerate() {
        let (resp, pr) = pill(ui, p, pos2(x, y - 19.0), (id, i), b, true);
        x = pr.max.x + 8.0;
        if resp.clicked() {
            hit = Some(i);
        }
    }
    hit
}

impl App {
    /// Passa as escolhas para a gravação.
    pub(super) fn clip_apply(&mut self) {
        if self.device.is_some() {
            self.clip.device = self.device;
        }
        self.clip.cursor = self.cursor;
        clip::apply(&self.clip);
    }

    pub(super) fn clip_change(&mut self) {
        self.clip_apply();
        self.save();
    }

    /// Com o aviso da tela desligado, ou se deu errado, avisa dentro do programa.
    pub(super) fn clip_toast(&mut self) {
        let Some(s) = clip::last().filter(|s| s.at > self.clips.seen) else { return };
        self.clips.seen = s.at;
        let text = match s.result {
            Ok(_) if self.clip.notify => return,
            Ok(p) => {
                let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
                msg!("Clipe salvo: {name}", "Clip saved: {name}")
            }
            Err(e) => msg!("O clipe não foi salvo. {e}", "The clip was not saved. {e}"),
        };
        self.toast = Some((Instant::now(), text));
    }

    /// Destaque da aba: diz se está gravando, o que guarda, e salva na hora.
    pub(super) fn clip_hero(&mut self, ui: &mut Ui, r: Rect) {
        let view = clip::view();
        // Desligado, mostra o que seria gravado.
        self.clips.source = view.source.clone().filter(|_| self.clip.on).or_else(|| match &self.clip.place {
            Place::Screen(i) => self.screens.get(*i).or(self.screens.first()).cloned(),
            Place::App { exe, title } => {
                let mine = |s: &&Source| Some(s.target) == self.clip.target || s.detail == *exe && s.title == *title;
                self.windows.iter().find(mine).cloned()
            }
        });
        let (p, back) = self.backdrop(ui, r, self.clips.source.as_ref().map(|s| s.target));
        let pad = 24.0;
        let x = r.min.x + pad;
        tag(&p, r.min + vec2(pad, pad + 2.0), tr("Clipes", "Clips"), Some(CLIP), back);
        let state = match view.stage {
            Stage::Off => tr("Desligado", "Off"),
            Stage::Waiting => tr("Esperando", "Waiting"),
            Stage::Starting => tr("Começando", "Starting"),
            Stage::Recording => tr("Pronto para clipar", "Ready to clip"),
        };
        let dot = if view.stage == Stage::Recording { CLIP } else { DIM };
        let w = p.layout_no_wrap(state.into(), bold(13.0), INK).size().x + 43.0;
        tag(&p, pos2(r.max.x - pad - w, r.min.y + pad + 2.0), state, Some(dot), back);

        let time = clip::length(self.clip.length());
        let key = keys::label(self.clip.keys);
        let app = match (&self.clips.source, &self.clip.place) {
            (Some(s), _) => s.name().to_string(),
            (None, Place::App { exe, .. }) => exe.trim_end_matches(".exe").to_string(),
            _ => String::new(),
        };
        let (title, text) = match view.stage {
            Stage::Off => (
                tr("Salve o que acabou de acontecer", "Save what just happened").to_string(),
                msg!("Ligue os clipes e aperte {key}: os últimos {time} viram um vídeo no seu PC.", "Turn clips on and press {key}: the last {time} become a video on your PC."),
            ),
            Stage::Waiting if app.is_empty() => (
                tr("Escolha uma janela", "Pick a window").to_string(),
                msg!("Clique, aqui embaixo, na janela que você quer gravar.", "Click the window you want to record, down here."),
            ),
            Stage::Waiting => (
                app,
                msg!("Essa janela está fechada. Quando ela abrir, a gravação começa sozinha.", "This window is closed. Recording starts by itself when it opens."),
            ),
            _ => {
                let clock = |s: u32| format!("{}:{:02}", s / 60, s % 60);
                let (now, all) = (clock(view.held as u32), clock(self.clip.length()));
                let text = match &view.error {
                    Some(e) => msg!("A gravação falhou e vai tentar de novo. {e}", "Recording failed and will try again. {e}"),
                    None if (view.held as u32) < self.clip.length() => msg!("Aperte {key} para salvar. Já tem {now} de {all}.", "Press {key} to save. {now} of {all} so far."),
                    None => msg!("Aperte {key} para salvar os últimos {time}.", "Press {key} to save the last {time}."),
                };
                (app, text)
            }
        };
        let by = r.max.y - pad - 42.0;
        let g = fit(&p, &title, head((r.width() / 26.0).clamp(21.0, 30.0)), INK, r.width() - pad * 2.0, 1);
        p.galley(pos2(x, by - 44.0 - g.size().y), g, INK);
        label(&p, pos2(x, by - 26.0), Align2::LEFT_CENTER, text.text(), body(14.5), SOFT, r.width() - pad * 2.0);

        let b = |text, icon, on| Pill { text, icon, on, h: 42.0, font: 14.5 };
        if view.stage == Stage::Off {
            if pill(ui, &p, pos2(x, by), "clipes-ligar", b(tr("Ligar clipes", "Turn clips on"), Some(Icon::Scissors), true), true).0.clicked() {
                self.clip.on = true;
                self.clip_change();
            }
            return;
        }
        let saved = clip::last().is_some_and(|s| s.result.is_ok() && s.at.elapsed() < Duration::from_secs(3));
        let now = match (view.saving, saved) {
            (true, _) => b(tr("Salvando…", "Saving…"), Some(Icon::Down), true),
            (_, true) => b(tr("Clipe salvo", "Clip saved"), Some(Icon::Check), true),
            _ => b(tr("Clipar agora", "Clip now"), Some(Icon::Scissors), true),
        };
        let ready = view.held > 0.0;
        let (resp, pr) = pill(ui, &p, pos2(x, by), "clipes-agora", now, ready);
        if resp.clicked() && ready {
            clip::save();
        }
        let off = b(tr("Desligar", "Turn off"), None, false);
        let at = Rect::from_min_size(pos2(pr.max.x + 10.0, by), vec2(pill_width(&p, &off), 42.0));
        back.paint(&p, at, 21.0);
        if pill(ui, &p, at.min, "clipes-desligar", off, true).0.clicked() {
            self.clip.on = false;
            self.clip_change();
        }
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }

    pub(super) fn clipping(&mut self, ui: &mut Ui) {
        self.heading(ui, tr("Clipar", "Clip"), tr("Fica só no seu PC e não muda nada na transmissão", "Stays on your PC and changes nothing in the stream"));
        let mut n = 0;
        let mut line = |app: &Self, ui: &mut Ui| {
            n += 1;
            let (a, dy) = app.enter(n);
            let mut p = ui.painter().clone();
            p.multiply_opacity(a);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, 64.0), Sense::hover());
            ui.add_space(10.0);
            (p, r.translate(vec2(0.0, dy)), dy)
        };

        // O que gravar.
        let (p, r, _) = line(self, ui);
        let apps = matches!(self.clip.place, Place::App { .. });
        let kinds = [
            Choice { text: tr("Tela inteira", "Entire screen"), on: !apps },
            Choice { text: tr("Janela específica", "Specific window"), on: apps },
        ];
        match options(ui, &p, r, "clipe-onde", tr("O que gravar", "What to record"), tr("O som do Discord vai junto", "Discord sound is included"), &kinds) {
            Some(0) if apps => {
                (self.clip.place, self.clip.target) = (Place::Screen(0), None);
                self.clip_change();
            }
            Some(1) if !apps => {
                // Só começa a gravar quando a pessoa escolher a janela.
                (self.clip.place, self.clip.target) = (Place::App { exe: String::new(), title: String::new() }, None);
                self.clip_change();
            }
            _ => {}
        }
        let list = if apps { self.windows.clone() } else { self.screens.clone() };
        if apps || list.len() > 1 {
            let chosen = self.clips.source.as_ref().map(|s| s.target);
            if list.is_empty() {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
                ui.painter().text(r.left_center() + vec2(4.0, 0.0), Align2::LEFT_CENTER, tr("Abra um aplicativo ou jogo e ele aparece aqui.", "Open an app or game and it shows up here."), body(14.5), DIM);
            }
            self.cards(ui, &list, chosen, |app, s| {
                (app.clip.place, app.clip.target) = match s.target {
                    Target::Window(_) => (Place::App { exe: s.detail, title: s.title }, Some(s.target)),
                    Target::Screen(_) => (Place::Screen(app.screens.iter().position(|x| x.target == s.target).unwrap_or(0)), None),
                };
                app.clip_change();
            });
        }

        // Duração.
        let (p, r, _) = line(self, ui);
        let names = TIMES.map(clip::length);
        let mut times: Vec<Choice> = names.iter().enumerate().map(|(i, m)| Choice { text: m.text(), on: self.clip.time == i }).collect();
        times.push(Choice { text: "Custom", on: self.clip.time == TIMES.len() });
        if let Some(i) = options(ui, &p, r, "clipe-tempo", tr("Duração", "Length"), "", &times) {
            self.clip.time = i;
            self.clip_change();
        }
        let open = ease(ui.ctx().animate_bool_with_time(Id::unique("clipe-custom"), self.clip.time == TIMES.len(), 0.25));
        if open > 0.0 {
            let (area, _) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, 74.0 * open), Sense::hover());
            let mut p = ui.painter_at(area);
            p.multiply_opacity(open);
            let r = Rect::from_min_size(area.min, vec2(area.width(), 64.0));
            p.rect(r, 20.0, shade(13, 14), Stroke::new(1.0, white(0.07)), StrokeKind::Inside);
            // Metade da barra para os tempos curtos, que são os mais usados.
            let scale: [fn(f32) -> f32; 2] = [
                |v| ((v - MIN as f32) / (MAX - MIN) as f32).sqrt(),
                |k| {
                    let v = MIN as f32 + k * k * (MAX - MIN) as f32;
                    let step = if v < 60.0 { 5.0 } else if v < 300.0 { 15.0 } else { 60.0 };
                    (v / step).round() * step
                },
            ];
            let name = tr("Minutos e segundos", "Minutes and seconds");
            let (secs, settled) = Self::slider(ui, &p, r.shrink2(vec2(20.0, 0.0)), "clipe-segundos", name, self.clip.secs, MIN..=MAX, scale, |d| {
                d.custom_formatter(|v, _| format!("{}:{:02}", v as u32 / 60, v as u32 % 60)).custom_parser(parse_time)
            });
            self.clip.secs = secs;
            if settled && clip::config().secs != secs {
                self.clip_change();
            }
        }

        // Atalho.
        let (p, r, _) = line(self, ui);
        self.shortcut(ui, &p, r);

        // Pasta.
        let new = self.clips.folder.hold().take();
        if let Some(d) = new {
            self.clip.dir = d;
            self.clip_change();
        }
        let (p, r, _) = line(self, ui);
        let dir = self.clip.dir.display().to_string();
        let buttons = [Choice { text: tr("Mudar pasta", "Change folder"), on: false }, Choice { text: tr("Abrir", "Open"), on: false }];
        match options(ui, &p, r, "clipe-pasta", tr("Salvar em", "Save to"), &dir, &buttons) {
            Some(0) if !self.clips.choosing.swap(true, Relaxed) => {
                let (slot, busy, ctx, now) = (self.clips.folder.clone(), self.clips.choosing.clone(), ui.ctx().clone(), self.clip.dir.clone());
                guard::spawn("escolher pasta", move || {
                    if let Some(Some(d)) = guard::catch(|| clip::ask_folder(WINDOW.load(Relaxed), &now)) {
                        *slot.hold() = Some(d);
                    }
                    busy.store(false, Relaxed);
                    ctx.request_repaint();
                });
            }
            Some(1) => {
                let clip = clip::last().and_then(|s| s.result.ok()).filter(|p| p.starts_with(&self.clip.dir));
                clip::show_folder(self.clip.dir.clone(), clip);
            }
            _ => {}
        }

        // Qualidade, separada da transmissão.
        self.heading(ui, tr("Qualidade do clipe", "Clip quality"), tr("Separada da qualidade da transmissão", "Separate from the stream quality"));
        self.quality_cards(ui, true);
        ui.add_space(4.0);

        let (a, dy) = self.enter(8);
        let mut p = ui.painter().clone();
        p.multiply_opacity(a);
        let note = tr("Um aviso no canto da tela, que não sai no vídeo, e um som baixinho", "A note in the corner of the screen, not visible in the video, and a soft sound");
        if Self::switch(ui, &p, dy, "clipe-aviso", self.clip.notify, tr("Avisar quando salvar", "Tell me when it is saved"), note) {
            self.clip.notify = !self.clip.notify;
            self.clip_change();
        }
        ui.add_space(10.0);
        let keep = tray::KEEP.load(Relaxed);
        let note = tr("O BlayLive fica na setinha da barra de tarefas", "BlayLive stays in the taskbar arrow");
        if Self::switch(ui, &p, dy, "clipe-setinha", keep, tr("Continuar clipando ao fechar a janela", "Keep clipping when the window is closed"), note) {
            tray::KEEP.store(!keep, Relaxed);
            self.save();
        }
        ui.add_space(24.0);
    }

    /// Uma tecla ou duas: a pessoa aperta, e pronto.
    fn shortcut(&mut self, ui: &Ui, p: &Painter, r: Rect) {
        let focused = ui.ctx().input(|i| i.focused);
        if let Some(state) = &mut self.clips.picking {
            ui.ctx().request_repaint_after(Duration::from_millis(12));
            let held = keys::held();
            let done = match state {
                None => {
                    if held.is_empty() {
                        *state = Some(vec![]);
                    }
                    false
                }
                Some(seen) => {
                    for k in &held {
                        if seen.len() < 2 && !seen.contains(k) {
                            seen.push(*k);
                        }
                    }
                    !seen.is_empty() && seen.iter().any(|k| !held.contains(k))
                }
            };
            if done || !focused || keys::down(keys::ESC) {
                let new = self.clips.picking.take().flatten().filter(|_| done).and_then(|k| keys::combo(&k));
                if let Some(k) = new {
                    self.clip.keys = k;
                    self.clip_change();
                }
                clip::PICKING.store(false, Relaxed);
            }
        }
        let picking = self.clips.picking.is_some();
        let shown = match &self.clips.picking {
            Some(Some(k)) if !k.is_empty() => keys::combo(k).map(keys::label).unwrap_or_default(),
            Some(_) => tr("Aperte as teclas…", "Press the keys…").into(),
            None => keys::label(self.clip.keys),
        };
        let note = if picking {
            tr("Uma tecla ou duas juntas. Esc cancela", "One key or two together. Esc cancels")
        } else if keys::common(self.clip.keys) {
            tr("Atenção: essa tecla também é usada para escrever e vai salvar clipes sem querer", "Careful: this key is also used for typing and will save clips by accident")
        } else {
            tr("Funciona dentro dos jogos. Clique para trocar", "Works inside games. Click to change it")
        };
        if options(ui, p, r, "clipe-atalho", tr("Atalho para salvar", "Shortcut to save"), note, &[Choice { text: &shown, on: true }]).is_some() && !picking {
            self.clips.picking = Some(None);
            clip::PICKING.store(true, Relaxed);
            // As teclas são do atalho: não podem apertar o próprio botão.
            ui.ctx().memory_mut(|m| if let Some(f) = m.focused() { m.surrender_focus(f) });
        }
    }

    /// Saiu da aba no meio da escolha do atalho.
    pub(super) fn clip_leave(&mut self) {
        if self.clips.picking.take().is_some() {
            clip::PICKING.store(false, Relaxed);
        }
    }
}

/// "1:30", "90" (segundos) ou "2m".
fn parse_time(s: &str) -> Option<f64> {
    let s = s.trim().to_lowercase();
    if let Some((m, s)) = s.split_once(':') {
        return Some(m.trim().parse::<f64>().ok()? * 60.0 + s.trim().parse::<f64>().ok()?);
    }
    match s.strip_suffix("min").or(s.strip_suffix('m')) {
        Some(m) => Some(m.trim().parse::<f64>().ok()? * 60.0),
        None => s.trim_end_matches(['s', ' ']).parse().ok(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tempo_digitado() {
        let p = super::parse_time;
        assert_eq!([p("1:30"), p("90"), p("2m"), p("45 s"), p("3 min"), p("abc")], [Some(90.0), Some(90.0), Some(120.0), Some(45.0), Some(180.0), None]);
    }
}
