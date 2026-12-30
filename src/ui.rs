//! Interface. Tudo é desenhado direto no egui e só redesenha quando algo muda:
//! parado, o programa quase não usa CPU nem GPU.
use crate::capture::{self, Source, Target, Thumbnailer, THUMB};
use crate::engine::{self, Device, Quality, Shared, Wanted};
use crate::guard::{self, Hold};
use crate::lang::{self, tr, Msg};
use crate::{audio, clip, discord, encoder, gfx, msg, news, tray, update};
use eframe::egui;
use egui::epaint::{Mesh, RectShape};
use egui::text::{LayoutJob, TextWrapping};
use egui::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod clips;

const BG: Color32 = Color32::from_rgb(5, 5, 5);
const INK: Color32 = Color32::from_rgb(244, 244, 245);
const DIM: Color32 = Color32::from_rgb(142, 142, 150);
/// Texto secundário sobre a parte clara do fundo.
const SOFT: Color32 = Color32::from_rgb(216, 216, 221);
const LIVE: Color32 = Color32::from_rgb(255, 68, 56);
/// A cor dos clipes, em todos os temas: não se confunde com o vermelho da transmissão.
const CLIP: Color32 = Color32::from_rgb(255, 186, 73);
/// Tudo certo com os servidores.
const GOOD: Color32 = Color32::from_rgb(62, 207, 122);

/// Cores do programa: quanto de vermelho, verde e azul a luz do fundo tem.
const THEMES: [(&str, &str, [f32; 3]); 5] = [
    ("Preto", "Black", [1.0, 1.0, 1.0]),
    ("Vermelho", "Red", [1.45, 0.16, 0.20]),
    ("Azul escuro", "Dark blue", [0.18, 0.36, 1.30]),
    ("Roxo", "Purple", [0.85, 0.28, 1.45]),
    ("Verde Floresta", "Forest green", [0.20, 0.85, 0.36]),
];

/// Vidro de cada tema: brilho, e as duas cores dos botões principais (texto branco se lê nelas).
const GLASS: [[[u8; 3]; 3]; 5] = [
    [[214, 217, 226], [75, 77, 87], [102, 105, 116]],
    [[255, 128, 135], [160, 16, 24], [207, 42, 52]],
    [[134, 164, 255], [27, 54, 180], [61, 98, 230]],
    [[211, 155, 255], [106, 36, 184], [154, 74, 222]],
    [[139, 230, 164], [23, 103, 47], [34, 112, 60]],
];

/// Tudo que muda de cor com o tema: a luz do fundo e as três cores do vidro.
type Look = [f32; 12];

fn look(theme: usize) -> Look {
    std::array::from_fn(|i| match i {
        0..3 => THEMES[theme].2[i],
        _ => GLASS[theme][i / 3 - 1][i % 3] as f32 / 255.0,
    })
}

thread_local! {
    /// Cores em uso (mudam aos poucos ao trocar de tema).
    static LOOK: std::cell::Cell<Look> = const { std::cell::Cell::new([1.0; 12]) };
    /// Texturas do vidro: o reflexo e a passagem de uma cor para a outra.
    static SHEEN: std::cell::Cell<[TextureId; 2]> = const { std::cell::Cell::new([TextureId::Managed(0); 2]) };
}

fn tint() -> [f32; 3] {
    let l = LOOK.get();
    [l[0], l[1], l[2]]
}

/// Cor do vidro no tema: 0 = brilho, 1 e 2 = botão principal.
fn accent(i: usize) -> Color32 {
    let l = LOOK.get();
    let [r, g, b] = std::array::from_fn(|c| (l[3 + i * 3 + c] * 255.0) as u8);
    Color32::from_rgb(r, g, b)
}

/// Um tom da luz do fundo.
fn glow_tone(v: f32, tint: [f32; 3]) -> Color32 {
    let [r, g, b] = tint.map(|k| (v * k).min(255.0) as u8);
    Color32::from_rgb(r, g, b)
}

/// Cinza dos cartões (`b` = azul) com um toque da cor do tema.
fn shade(v: u8, b: u8) -> Color32 {
    let k = tint().map(|k| 0.45 + 0.55 * k);
    Color32::from_rgb((v as f32 * k[0]) as u8, (v as f32 * k[1]) as u8, (b as f32 * k[2]) as u8)
}

fn white(a: f32) -> Color32 {
    Color32::from_white_alpha((a.clamp(0.0, 1.0) * 255.0) as u8)
}
fn black(a: f32) -> Color32 {
    Color32::from_black_alpha((a.clamp(0.0, 1.0) * 255.0) as u8)
}
fn body(s: f32) -> FontId {
    FontId::proportional(s)
}
fn bold(s: f32) -> FontId {
    FontId::new(s, FontFamily::Name("bold".into()))
}
fn head(s: f32) -> FontId {
    FontId::new(s, FontFamily::Name("head".into()))
}
fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let (a, b) = (Rgba::from(a), Rgba::from(b));
    Color32::from(a * (1.0 - t) + b * t)
}

/// Reduz sem serrilhar nas miniaturas pequenas.
const SMOOTH: TextureOptions = TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));

pub const RESOLUTIONS: [(&str, u32, u32); 5] = [
    ("720p", 1280, 720),
    ("1080p", 1920, 1080),
    ("1440p", 2560, 1440),
    ("2K", 2048, 1152),
    ("4K", 3840, 2160),
];
pub const PRESETS: [(&str, Quality); 3] = [
    ("720p", Quality { width: 1280, height: 720, fps: 30 }),
    ("1080p", Quality { width: 1920, height: 1080, fps: 60 }),
    ("1440p", Quality { width: 2560, height: 1440, fps: 120 }),
];

#[derive(Default)]
struct Lists {
    screens: Vec<Source>,
    windows: Vec<Source>,
    /// Fotos novas ainda não enviadas para a tela.
    shots: Vec<(Target, Vec<u8>)>,
    gpus: Option<Vec<gfx::Adapter>>,
    /// Alto-falantes e microfones, só com a aba Clipar aberta.
    gear: [Vec<clip::Gear>; 2],
    clipping: bool,
    /// O que aparece agora: só isso precisa de foto nova.
    chosen: Option<Target>,
    apps: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Source,
    Quality,
    Clip,
    Device,
    Settings,
}

pub struct App {
    lists: Arc<Mutex<Lists>>,
    active: Arc<AtomicBool>,
    screens: Vec<Source>,
    windows: Vec<Source>,
    gpus: Vec<gfx::Adapter>,
    /// Prévia de cada fonte e a cópia borrada dela.
    textures: HashMap<Target, [TextureHandle; 2]>,
    born: Instant,
    mark: TextureHandle,
    shade: TextureHandle,
    /// Só segura as texturas do vidro (os números delas ficam em SHEEN).
    _sheen: [TextureHandle; 2],
    glow: Glow,
    glow_tex: TextureHandle,
    glow_last: Instant,
    theme: usize,
    page: Page,
    page_since: Instant,
    apps: bool,
    source: Option<Source>,
    preset: usize,
    custom_res: usize,
    custom_fps: u32,
    device: Option<Device>,
    saved_device: Option<String>,
    cursor: bool,
    /// As escolhas da aba Clipar, separadas das da transmissão.
    clip: clip::Config,
    clips: clips::State,
    /// Abre junto com o Windows.
    at_boot: bool,
    session: Option<Arc<Shared>>,
    error: Option<Msg>,
    /// Motivo de uma atualização que falhou.
    update_error: Arc<Mutex<Option<Msg>>>,
    toast: Option<(Instant, Msg)>,
    /// Mostrando o que mudou nesta versão.
    news: bool,
    /// Versão que a pessoa tinha antes.
    news_from: Option<news::Version>,
    /// Última versão cujas novidades já foram vistas.
    news_seen: String,
    copied: Option<Instant>,
    link_since: Option<Instant>,
}

/// A transmissão no ar, guardada fora da janela: se a janela falhar, ela continua.
static ON_AIR: Mutex<Option<Arc<Shared>>> = Mutex::new(None);
pub fn on_air() -> Option<Arc<Shared>> {
    ON_AIR.hold().clone()
}

/// Vezes que a janela abriu.
static OPENED: AtomicU32 = AtomicU32::new(0);
/// A última janela falhou (e não foi fechada pela pessoa).
static FELL: AtomicBool = AtomicBool::new(false);
/// Fechar para valer, mesmo com a opção de ficar na setinha: a versão nova já abriu.
static LEAVE: AtomicBool = AtomicBool::new(false);
/// A janela aberta agora.
static WINDOW: AtomicIsize = AtomicIsize::new(0);
/// Tamanho da última janela e se estava maximizada, para voltar igual da setinha.
static SIZE: Mutex<Option<(Vec2, bool)>> = Mutex::new(None);

/// Mostra a janela até o usuário fechar. Se ela falhar (o driver de vídeo reiniciou, faltou
/// memória), abre outra no lugar e a transmissão nem para.
pub fn run() -> Result<(), String> {
    if tray::wake_other() {
        return Ok(());
    }
    let saved = config_path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    let is = |k: &str, v: &str| saved.lines().any(|l| l.split_once('=') == Some((k, v)));
    lang::set(if saved.contains("idioma=") { is("idioma", "en") } else { lang::english() });
    tray::KEEP.store(is("setinha", "1"), Relaxed);
    // Vem ligado. Até a 1.9.2 vinha desligado e se chamava "discord": quem atualiza também começa ligado,
    // e a janela de novidades conta onde desligar.
    discord::set(!is("perfil", "0"));
    // Os clipes voltam a gravar sozinhos, mesmo sem a janela.
    clip::apply(&clip::Config::load(&saved));
    // Ligando o PC, com a opção da setinha, a janela nem aparece.
    let mut hide = tray::KEEP.load(Relaxed) && std::env::args().any(|a| a == tray::AT_BOOT);
    if hide {
        engine::prepare();
    }
    let mut falls = 0;
    let r = loop {
        if hide && !tray::wait() {
            break Ok(());
        }
        hide = false;
        let (began, before) = (Instant::now(), OPENED.load(Relaxed));
        let e = match guard::catch(open) {
            Some(Ok(())) if tray::KEEP.load(Relaxed) && !LEAVE.load(Relaxed) => {
                // A transmissão, se houver, continua.
                FELL.store(false, Relaxed);
                hide = true;
                continue;
            }
            Some(Ok(())) => break Ok(()),
            Some(Err(e)) => e.to_string(),
            None => tr("falha interna", "internal failure").to_string(),
        };
        FELL.store(true, Relaxed);
        guard::note(&format!("a janela parou: {e}"));
        falls = if began.elapsed() > Duration::from_secs(60) { 1 } else { falls + 1 };
        // Nem a primeira abriu: este PC não consegue mostrar a janela, então avisa logo.
        if before == 0 && OPENED.load(Relaxed) == 0 || falls > 10 {
            break Err(e);
        }
        std::thread::sleep(Duration::from_secs(1));
    };
    clip::quit();
    if let Some(s) = ON_AIR.hold().take() {
        s.finish();
        std::thread::sleep(Duration::from_millis(350));
    }
    r
}

fn open() -> eframe::Result {
    let (size, big) = SIZE.hold().unwrap_or((vec2(1180.0, 760.0), false));
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("BlayLive")
            .with_inner_size(size)
            .with_maximized(big)
            .with_min_inner_size([860.0, 600.0])
            .with_drag_and_drop(false)
            // Sem a barra do Windows: os botões e os cantos são nossos.
            .with_decorations(false)
            .with_transparent(true)
            .with_icon(icon()),
        centered: true,
        ..Default::default()
    };
    eframe::run_native("BlayLive", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

/// Ícone da janela e marca, gerados por `tools/icone.ps1 -Logo N`.
fn icon() -> IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icone.png")).unwrap_or_default()
}

fn load_mark(ctx: &Context) -> TextureHandle {
    let i = eframe::icon_data::from_png_bytes(include_bytes!("../assets/marca.png")).unwrap_or_default();
    let img = ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba);
    ctx.load_texture("marca", img, SMOOTH)
}

/// Sombra de baixo do destaque: transparente em cima, quase preta embaixo.
fn load_shade(ctx: &Context) -> TextureHandle {
    let px = (0..64).map(|y| black(0.96 * (y as f32 / 63.0).powf(0.8))).collect();
    ctx.load_texture("sombra", ColorImage::new([1, 64], px), TextureOptions::LINEAR)
}

/// Reflexo do vidro (claro em cima, some no meio, volta de leve embaixo) e a passagem de cor.
fn load_sheen(ctx: &Context) -> [TextureHandle; 2] {
    let sheen = (0..32 * 32)
        .map(|i| {
            let k = 0.88 * (i / 32) as f32 / 31.0 + 0.12 * (i % 32) as f32 / 31.0;
            white(if k < 0.5 { 0.085 - 0.13 * k } else { 0.02 + 0.04 * (k - 0.5) })
        })
        .collect();
    let ramp = (0..32).map(|x| white(x as f32 / 31.0)).collect();
    [
        ctx.load_texture("reflexo", ColorImage::new([32, 32], sheen), TextureOptions::LINEAR),
        ctx.load_texture("passagem", ColorImage::new([32, 1], ramp), TextureOptions::LINEAR),
    ]
}

/// Cópia minúscula e borrada da prévia: é o fundo embaçado do vidro sobre a imagem.
fn blurred(img: &ColorImage) -> ColorImage {
    const N: [usize; 2] = [24, 14];
    let [w, h] = img.resolution();
    let at = |i: usize, n: usize, full: usize| (i * full / n)..((i + 1) * full / n).max(i * full / n + 1).min(full);
    let small: Vec<[u32; 3]> = (0..N[0] * N[1])
        .map(|i| {
            let (mut s, mut n) = ([0u32; 3], 0);
            for y in at(i / N[0], N[1], h).step_by(3) {
                for x in at(i % N[0], N[0], w).step_by(3) {
                    let c = img.pixels()[y * w + x];
                    s = [s[0] + c.r() as u32, s[1] + c.g() as u32, s[2] + c.b() as u32];
                    n += 1;
                }
            }
            s.map(|v| v / n.max(1))
        })
        .collect();
    let px = (0..N[0] * N[1])
        .map(|i| {
            let (x, y) = ((i % N[0]) as i32, (i / N[0]) as i32);
            let mut s = [0u32; 3];
            for (dx, dy) in (-1..=1).flat_map(|a| (-1..=1).map(move |b| (a, b))) {
                let q = (y + dy).clamp(0, N[1] as i32 - 1) as usize * N[0] + (x + dx).clamp(0, N[0] as i32 - 1) as usize;
                s = std::array::from_fn(|c| s[c] + small[q][c]);
            }
            let [r, g, b] = s.map(|v| (v / 9) as u8);
            Color32::from_rgb(r, g, b)
        })
        .collect();
    ColorImage::new(N, px)
}

const FULL_UV: Rect = Rect { min: pos2(0.0, 0.0), max: pos2(1.0, 1.0) };

/// Fundo: luz na cor do tema que passeia pelo topo. São só umas centenas de pontos coloridos;
/// quem mistura as cores é a placa de vídeo.
#[derive(Clone, Copy)]
struct Glow {
    area: Rect,
    t: f32,
}

impl Glow {
    /// 30 quadros por segundo.
    const FRAME: Duration = Duration::from_millis(33);
    const SPEED: f32 = 7.0;

    /// Fundo inteiro, com os cantos da janela. Uma imagem minúscula que a placa de vídeo estica.
    fn window(&self, p: &Painter, tex: &mut TextureHandle, radius: u8, alpha: f32) {
        const N: [usize; 2] = [30, 22];
        let px = (0..N[0] * N[1])
            .map(|i| {
                let k = vec2((i % N[0]) as f32 / (N[0] - 1) as f32, (i / N[0]) as f32 / (N[1] - 1) as f32);
                glow_tone(self.color(self.area.min + k * self.area.size()), tint())
            })
            .collect();
        tex.set_partial([0, 0], ColorImage::new(N, px), TextureOptions::LINEAR);
        self.stretch(p, tex, radius, alpha);
    }

    fn stretch(&self, p: &Painter, tex: &TextureHandle, radius: u8, alpha: f32) {
        let half = vec2(0.5 / 30.0, 0.5 / 22.0);
        let uv = Rect::from_min_max(half.to_pos2(), pos2(1.0 - half.x, 1.0 - half.y));
        p.add(RectShape::filled(self.area, radius, white(alpha)).with_texture(tex.id(), uv));
    }

    fn color(&self, q: Pos2) -> f32 {
        let (x, y) = ((q.x - self.area.min.x) / self.area.width(), (q.y - self.area.min.y) / self.area.height());
        let blob = |cx: f32, cy: f32, rx: f32, ry: f32| (-((x - cx) / rx).powi(2) - ((y - cy) / ry).powi(2)).exp();
        let t = self.t;
        let main = blob(0.34 + 0.20 * (t * 0.23).sin(), -0.06 + 0.10 * (t * 0.31).cos(), 0.46, 0.52);
        let side = blob(0.02 + 0.10 * (t * 0.19).cos(), 0.16 + 0.16 * (t * 0.27).sin(), 0.30, 0.42);
        let far = blob(0.80 + 0.16 * (t * 0.17).sin(), 0.98 + 0.10 * (t * 0.21).cos(), 0.36, 0.30);
        5.0 + 92.0 * main + 30.0 * side + 26.0 * far
    }

    /// Pinta um pedaço do fundo, com opacidade diferente em cima e embaixo.
    fn paint(&self, p: &Painter, r: Rect, top: f32, bottom: f32) {
        let (nx, ny) = ((r.width() / 48.0).ceil().max(1.0) as u32, (r.height() / 40.0).ceil().max(1.0) as u32);
        let mut m = Mesh::default();
        for j in 0..=ny {
            for i in 0..=nx {
                let k = vec2(i as f32 / nx as f32, j as f32 / ny as f32);
                let q = r.min + k * r.size();
                m.colored_vertex(q, glow_tone(self.color(q), tint()).gamma_multiply(top + (bottom - top) * k.y));
            }
        }
        for j in 0..ny {
            for i in 0..nx {
                let a = j * (nx + 1) + i;
                m.add_triangle(a, a + 1, a + nx + 2);
                m.add_triangle(a, a + nx + 2, a + nx + 1);
            }
        }
        p.add(m);
    }
}

fn config_path() -> Option<std::path::PathBuf> {
    Some(std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("BlayLive/config.txt"))
}

/// Letras do programa; o que faltar nelas vem das que já acompanham o egui.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let data = include_bytes!("../assets/Archivo.ttf");
    for (name, weight, width) in [("body", 480.0, 100.0), ("bold", 640.0, 104.0), ("head", 740.0, 125.0)] {
        let mut f = FontData::from_static(data);
        f.tweak.coords = egui::epaint::text::VariationCoords::new([(b"wght", weight), (b"wdth", width)]);
        fonts.font_data.insert(name.into(), Arc::new(f));
    }
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (family, name) in [
        (FontFamily::Proportional, "body"),
        (FontFamily::Name("bold".into()), "bold"),
        (FontFamily::Name("head".into()), "head"),
    ] {
        let mut list = vec![name.to_string()];
        list.extend(fallback.clone());
        fonts.families.insert(family, list);
    }
    fonts
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        cc.egui_ctx.set_fonts(fonts());
        cc.egui_ctx.set_theme(Theme::Dark);
        cc.egui_ctx.all_styles_mut(|s| {
            s.visuals.panel_fill = BG;
            s.visuals.override_text_color = Some(INK);
            s.visuals.selection.bg_fill = white(0.25);
            s.spacing.item_spacing = Vec2::ZERO;
            s.spacing.scroll.floating = true;
            s.interaction.selectable_labels = false;
            for w in [&mut s.visuals.widgets.inactive, &mut s.visuals.widgets.hovered, &mut s.visuals.widgets.active] {
                w.corner_radius = CornerRadius::same(12);
                w.weak_bg_fill = shade(26, 28);
                w.bg_stroke = Stroke::NONE;
            }
        });
        dark_title_bar(cc);
        engine::prepare();
        let updated = OPENED.load(Relaxed) == 0 && std::env::args().any(|a| a == update::UPDATED);
        let came_from = if updated { update::previous() } else { None };
        if OPENED.load(Relaxed) == 0 {
            let c = cc.egui_ctx.clone();
            update::watch(move || c.request_repaint());
        }

        let lists = Arc::new(Mutex::new(Lists::default()));
        let active = Arc::new(AtomicBool::new(true));
        let (l, a, ctx) = (lists.clone(), active.clone(), cc.egui_ctx.clone());
        guard::spawn("prévias", move || {
            while guard::catch(|| scan(&l, &a, &ctx)).is_none() {
                std::thread::sleep(Duration::from_secs(1));
            }
        });

        let sheen = load_sheen(&cc.egui_ctx);
        SHEEN.set([sheen[0].id(), sheen[1].id()]);
        clip::PICKING.store(false, Relaxed);
        let mut app = Self {
            lists,
            active,
            screens: vec![],
            windows: vec![],
            gpus: vec![],
            textures: HashMap::new(),
            born: Instant::now(),
            mark: load_mark(&cc.egui_ctx),
            shade: load_shade(&cc.egui_ctx),
            _sheen: sheen,
            glow: Glow { area: Rect::ZERO, t: 0.0 },
            glow_tex: cc.egui_ctx.load_texture("fundo", ColorImage::filled([30, 22], BG), TextureOptions::LINEAR),
            glow_last: Instant::now(),
            theme: 0,
            page: Page::Source,
            page_since: Instant::now() + Duration::from_millis(850),
            apps: false,
            source: None,
            preset: 1,
            custom_res: 1,
            custom_fps: 60,
            device: None,
            saved_device: None,
            cursor: true,
            clip: clip::config(),
            clips: Default::default(),
            at_boot: tray::at_boot(),
            session: None,
            error: None,
            update_error: Default::default(),
            toast: None,
            news: false,
            news_from: None,
            news_seen: String::new(),
            copied: None,
            link_since: None,
        };
        // Nada salvo neste PC: é a primeira vez que a pessoa usa o programa.
        let newcomer = config_path().is_some_and(|p| !p.exists());
        app.load();
        LOOK.set(look(app.theme));
        if OPENED.fetch_add(1, Relaxed) > 0 {
            app.born = Instant::now() - Duration::from_secs(2); // sem a abertura
            app.resume();
            cc.egui_ctx.send_viewport_cmd(ViewportCommand::Focus);
        } else {
            // Só na abertura que vem do botão de atualizar (uma vez por versão) e na primeira de todas.
            app.news = updated && app.news_seen != update::VERSION;
            // Se a pessoa fechou sem ler as da outra vez, elas entram de novo.
            app.news_from = [came_from, update::parse(&app.news_seen)].into_iter().flatten().min();
            if newcomer && !updated {
                app.news = true;
                app.news_from = Some(news::START);
            }
        }
        app
    }

    /// Janela aberta no lugar de uma que falhou: volta para onde estava.
    fn resume(&mut self) {
        let Some(s) = ON_AIR.hold().clone() else { return };
        let w = s.wanted.hold().clone();
        self.apps = matches!(w.source.target, Target::Window(_));
        self.source = Some(w.source);
        self.device = Some(w.device);
        self.session = Some(s);
        if !FELL.load(Relaxed) {
            return;
        }
        self.toast = Some((Instant::now(), msg!("A janela falhou e abriu de novo. A transmissão não parou.", "The window failed and opened again. The stream did not stop.")));
    }

    fn load(&mut self) {
        let Some(text) = config_path().and_then(|p| std::fs::read_to_string(p).ok()) else {
            return;
        };
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            let n = v.parse::<u32>().unwrap_or(0);
            match k {
                "preset" => self.preset = (n as usize).min(3),
                "res" => self.custom_res = (n as usize).min(RESOLUTIONS.len() - 1),
                "fps" => self.custom_fps = n.clamp(1, 120),
                "cursor" => self.cursor = n != 0,
                "tema" => self.theme = (n as usize).min(THEMES.len() - 1),
                "idioma" => lang::set(v == "en"),
                "setinha" => tray::KEEP.store(n != 0, Relaxed),
                "aparecer" => show_me(n != 0),
                "novidades" => self.news_seen = v.to_string(),
                "device" => self.saved_device = Some(v.to_string()),
                _ => {}
            }
        }
    }

    fn save(&self) {
        let device = match self.device {
            Some(Device::Cpu) => "cpu".to_string(),
            Some(Device::Gpu(l)) => self.gpus.iter().find(|g| g.luid == l).map_or(String::new(), |g| g.name.clone()),
            None => String::new(),
        };
        if let Some(p) = config_path() {
            let _ = std::fs::create_dir_all(p.parent().unwrap());
            let _ = std::fs::write(
                p,
                format!(
                    "preset={}\nres={}\nfps={}\ncursor={}\ntema={}\nidioma={}\nsetinha={}\naparecer={}\nperfil={}\nnovidades={}\ndevice={device}\n{}",
                    self.preset, self.custom_res, self.custom_fps, self.cursor as u8, self.theme, tr("pt", "en"),
                    tray::KEEP.load(Relaxed) as u8, capture::SHOW_ME.load(Relaxed) as u8, discord::on() as u8, self.news_seen, self.clip.lines()
                ),
            );
        }
    }

    fn quality(&self) -> Quality {
        if let Some((_, q)) = PRESETS.get(self.preset) {
            return *q;
        }
        let (_, width, height) = RESOLUTIONS[self.custom_res];
        Quality { width, height, fps: self.custom_fps }
    }

    fn quality_name(&self) -> String {
        let name = PRESETS.get(self.preset).map_or(RESOLUTIONS[self.custom_res].0, |p| p.0);
        format!("{name} · {} fps", self.quality().fps)
    }

    fn wanted(&self) -> Option<Wanted> {
        Some(Wanted {
            source: self.source.clone()?,
            quality: self.quality(),
            device: self.device?,
            cursor: self.cursor,
        })
    }

    /// Aplica a escolha. No ar, a troca é imediata e o link continua o mesmo.
    fn apply(&mut self) {
        self.save();
        if let (Some(s), Some(w)) = (&self.session, self.wanted()) {
            s.change(w);
        }
        self.clip_apply(); // a placa e o cursor valem para os dois
    }

    fn pick(&mut self, s: Source) {
        self.apps = matches!(s.target, Target::Window(_));
        if self.session.is_some() && self.source.as_ref().map(|c| c.target) != Some(s.target) {
            let name = s.name();
            self.toast = Some((Instant::now(), msg!("Agora no ar: {name}. O link é o mesmo.", "Now live: {name}. The link is the same.")));
        }
        self.source = Some(s);
        self.apply();
    }

    fn go(&mut self, page: Page) {
        if self.page != page {
            self.clip_leave();
            self.page = page;
            self.page_since = Instant::now();
        }
    }

    fn start(&mut self) {
        self.error = None;
        self.copied = None;
        self.link_since = None;
        let Some(w) = self.wanted() else { return };
        match engine::start(w, true) {
            Ok(s) => {
                *ON_AIR.hold() = Some(s.clone());
                self.session = Some(s);
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn stop(&mut self) {
        if let Some(s) = self.session.take() {
            *ON_AIR.hold() = None;
            s.finish();
            self.toast = Some((Instant::now(), msg!("Transmissão encerrada. O próximo link será outro.", "Stream ended. The next link will be a new one.")));
        }
    }

    fn sync(&mut self, ctx: &Context) {
        let mut l = self.lists.hold();
        self.screens.clone_from(&l.screens);
        self.windows.clone_from(&l.windows);
        let shots = std::mem::take(&mut l.shots);
        let gpus = l.gpus.take();
        let clipping = self.page == Page::Clip;
        l.clipping = clipping;
        self.clips.gear.clone_from(&l.gear);
        l.chosen = if clipping { self.clips.source.as_ref() } else { self.source.as_ref() }.map(|s| s.target);
        l.apps = if clipping { matches!(self.clip.place, clip::Place::App { .. }) } else { self.apps && self.page == Page::Source };
        drop(l);
        if let Some(g) = gpus {
            let saved = self.saved_device.take();
            let first = match saved.as_deref() {
                Some("cpu") => Device::Cpu,
                n => g.iter().find(|x| Some(x.name.as_str()) == n).or(g.first()).map_or(Device::Cpu, |x| Device::Gpu(x.luid)),
            };
            // Uma janela reaberta durante a transmissão já sabe qual está em uso.
            self.device = self.device.or(Some(first));
            self.gpus = g;
        }
        for (t, px) in shots {
            let img = ColorImage::from_rgba_unmultiplied([THUMB.0 as usize, THUMB.1 as usize], &px);
            let soft = blurred(&img);
            match self.textures.get_mut(&t) {
                Some([h, b]) => {
                    h.set(img, SMOOTH);
                    b.set(soft, TextureOptions::LINEAR);
                }
                None => {
                    let h = ctx.load_texture("previa", img, SMOOTH);
                    self.textures.insert(t, [h, ctx.load_texture("previa-borrada", soft, TextureOptions::LINEAR)]);
                }
            }
        }
        let known = |t: &Target| self.screens.iter().chain(&self.windows).any(|s| s.target == *t);
        self.textures.retain(|t, _| known(t));
        if self.source.is_none() && !self.apps {
            self.source = self.screens.first().cloned();
        }
        // A janela escolhida mudou de título ou foi fechada.
        if let Some(cur) = &self.source {
            match self.screens.iter().chain(&self.windows).find(|s| s.target == cur.target) {
                Some(s) => self.source = Some(s.clone()),
                None if self.session.is_none() => self.source = None,
                None => {}
            }
        }
    }
}

/// Atualiza a lista de janelas e as prévias, uma por vez, só com o BlayLive à vista.
fn scan(lists: &Arc<Mutex<Lists>>, active: &AtomicBool, ctx: &Context) {
    unsafe {
        use windows::Win32::System::Com::*;
        use windows::Win32::System::Threading::*;
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    let refresh = |first: bool| {
        let (s, w) = (capture::screens(), capture::windows());
        let gear = if lists.hold().clipping || first { audio::gear() } else { lists.hold().gear.clone() };
        let mut l = lists.hold();
        let changed = l.screens != s || l.windows != w || l.gear != gear;
        l.gear = gear;
        l.screens.clone_from(&s);
        l.windows.clone_from(&w);
        drop(l);
        if changed {
            ctx.request_repaint();
        }
        s.into_iter().chain(w).filter(|x| !x.minimized).map(|x| x.target).collect::<Vec<_>>()
    };
    let mut targets = refresh(true);
    let gpus = gfx::adapters().into_iter().filter(|a| encoder::has_hardware(a.luid)).collect();
    lists.hold().gpus = Some(gpus);
    ctx.request_repaint();

    let mut thumbs = Thumbnailer::new().ok();
    let (mut turn, mut listed, mut first_round) = (0usize, Instant::now(), true);
    loop {
        if Arc::strong_count(lists) == 1 {
            return; // esta janela já fechou
        }
        guard::drill("previas");
        if thumbs.as_ref().is_none_or(|t| t.lost()) {
            thumbs = Thumbnailer::new().ok();
        }
        if !active.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(300));
            continue;
        }
        if listed.elapsed() > Duration::from_millis(1500) {
            listed = Instant::now();
            targets = refresh(false);
        }
        let (chosen, apps) = {
            let l = lists.hold();
            (l.chosen, l.apps)
        };
        let show: Vec<Target> = targets
            .iter()
            .copied()
            .filter(|t| first_round || apps || Some(*t) == chosen || !matches!(t, Target::Window(_)))
            .collect();
        if let Some(t) = show.get(turn % show.len().max(1)) {
            if let Some(px) = thumbs.as_mut().and_then(|x| x.shot(*t)) {
                let mut l = lists.hold();
                l.shots.retain(|s| s.0 != *t);
                l.shots.push((*t, px));
                drop(l);
                // Vai de carona no próximo quadro do fundo, sem pedir um só para ela.
                ctx.request_repaint_after(Duration::from_millis(if first_round { 0 } else { 120 }));
            }
        }
        turn += 1;
        first_round &= turn < targets.len();
        // Primeira volta rápida para encher a tela; depois, no ritmo de um slideshow.
        std::thread::sleep(Duration::from_millis(if first_round { 15 } else if apps { 450 } else { 1500 }));
    }
}

fn dark_title_bar(cc: &eframe::CreationContext) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::*;
    if let Ok(RawWindowHandle::Win32(h)) = cc.window_handle().map(|h| h.as_raw()) {
        let hwnd = HWND(h.hwnd.get() as _);
        let (on, color) = (1u32, 0x0005_0505u32);
        unsafe {
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &color as *const _ as _, 4);
        }
        WINDOW.store(hwnd.0 as isize, Relaxed);
        show_me(capture::SHOW_ME.load(Relaxed));
    }
}

/// O BlayLive não aparece na própria transmissão: evita o "espelho infinito" e não mostra o link
/// para quem assiste. A pessoa pode mudar isso nas configurações. (--visivel: para tirar prints.)
fn show_me(on: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::*;
    capture::SHOW_ME.store(on, Relaxed);
    let on = on || std::env::args().any(|a| a == "--visivel");
    let _ = unsafe { SetWindowDisplayAffinity(HWND(WINDOW.load(Relaxed) as _), if on { WDA_NONE } else { WDA_EXCLUDEFROMCAPTURE }) };
}

fn copy(text: &str) -> bool {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let ok = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).is_ok_and(|mem| {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), GlobalLock(mem) as *mut u16, wide.len());
            let _ = GlobalUnlock(mem);
            SetClipboardData(13, Some(HANDLE(mem.0))).is_ok() // CF_UNICODETEXT
        });
        let _ = CloseClipboard();
        ok
    }
}

// ---------------------------------------------------------------- peças

#[derive(Clone, Copy)]
enum Icon {
    Apps,
    Gauge,
    Scissors,
    Chip,
    Gear,
    Play,
    Stop,
    Copy,
    Check,
    Down,
}

fn paint_icon(p: &Painter, c: Pos2, icon: Icon, s: f32, color: Color32) {
    let st = Stroke::new(1.6, color);
    let r = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(c + vec2(x, y) * s, vec2(w, h) * s);
    let line = |a: [f32; 2], b: [f32; 2]| {
        p.line_segment([c + vec2(a[0], a[1]) * s, c + vec2(b[0], b[1]) * s], st);
    };
    match icon {
        Icon::Apps => {
            p.rect_stroke(r(-0.45, -0.38, 0.9, 0.76), 4.0, st, StrokeKind::Middle);
            line([-0.45, -0.13], [0.45, -0.13]);
        }
        Icon::Gauge => {
            let pts = (0..=20)
                .map(|i| {
                    let a = std::f32::consts::PI * (0.85 + 1.3 * i as f32 / 20.0);
                    c + vec2(a.cos(), a.sin()) * 0.45 * s + vec2(0.0, 0.08 * s)
                })
                .collect();
            p.add(Shape::line(pts, st));
            line([0.0, 0.1], [0.2, -0.16]);
        }
        Icon::Scissors => {
            for k in [-1.0, 1.0] {
                p.circle_stroke(c + vec2(0.24 * k, 0.29) * s, 0.15 * s, st);
                line([0.15 * k, 0.17], [-0.26 * k, -0.46]);
            }
        }
        Icon::Chip => {
            p.rect_stroke(r(-0.3, -0.3, 0.6, 0.6), 3.0, st, StrokeKind::Middle);
            for k in [-0.13, 0.13] {
                line([k, -0.48], [k, -0.3]);
                line([k, 0.3], [k, 0.48]);
                line([-0.48, k], [-0.3, k]);
                line([0.3, k], [0.48, k]);
            }
        }
        Icon::Gear => {
            p.circle_stroke(c, 0.32 * s, st);
            p.circle_stroke(c, 0.12 * s, st);
            for i in 0..8 {
                let (y, x) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                line([x * 0.34, y * 0.34], [x * 0.48, y * 0.48]);
            }
        }
        Icon::Play => {
            let t = vec![c + vec2(-0.26, -0.38) * s, c + vec2(0.42, 0.0) * s, c + vec2(-0.26, 0.38) * s];
            p.add(Shape::convex_polygon(t, color, Stroke::new(1.5, color)));
        }
        Icon::Stop => {
            p.rect_filled(r(-0.3, -0.3, 0.6, 0.6), 2.5, color);
        }
        Icon::Copy => {
            p.rect_stroke(r(-0.18, -0.18, 0.6, 0.6), 3.0, st, StrokeKind::Middle);
            p.add(Shape::line(
                [[-0.24, 0.18], [-0.42, 0.18], [-0.42, -0.42], [0.18, -0.42], [0.18, -0.24]]
                    .iter()
                    .map(|v| c + vec2(v[0], v[1]) * s)
                    .collect(),
                st,
            ));
        }
        Icon::Down => {
            line([0.0, -0.42], [0.0, 0.2]);
            p.add(Shape::line([[-0.26, -0.06], [0.0, 0.2], [0.26, -0.06]].iter().map(|v| c + vec2(v[0], v[1]) * s).collect(), st));
            line([-0.36, 0.42], [0.36, 0.42]);
        }
        Icon::Check => {
            p.add(Shape::line(
                [[-0.36, 0.02], [-0.1, 0.28], [0.38, -0.26]]
                    .iter()
                    .map(|v| c + vec2(v[0], v[1]) * s)
                    .collect(),
                Stroke::new(2.2, color),
            ));
        }
    }
}

fn fit(p: &Painter, text: &str, font: FontId, color: Color32, width: f32, rows: usize) -> Arc<Galley> {
    let mut job = LayoutJob::simple(text.to_string(), font, color, width.max(10.0));
    job.wrap = TextWrapping {
        max_width: width.max(10.0),
        max_rows: rows,
        break_anywhere: rows == 1,
        overflow_character: Some('…'),
    };
    p.layout_job(job)
}

/// Texto com largura limitada; devolve a largura usada.
fn label(p: &Painter, pos: Pos2, align: Align2, text: &str, font: FontId, color: Color32, width: f32) -> Rect {
    let g = fit(p, text, font, color, width, 1);
    let r = align.anchor_size(pos, g.size());
    p.galley(r.min, g, color);
    r
}

struct Touch {
    r: Response,
    hover: f32,
    press: f32,
}

/// Área clicável com as animações padrão (passar o mouse e apertar) e foco por teclado.
fn touch(ui: &Ui, rect: Rect, id: impl std::hash::Hash + std::fmt::Debug, name: &str, on: bool) -> Touch {
    let id = Id::unique(("toque", id));
    let r = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
    let ctx = ui.ctx();
    Touch {
        hover: ease(ctx.animate_bool_with_time(id.with("h"), r.hovered() || r.has_focus(), 0.16)),
        press: ctx.animate_bool_with_time(id.with("p"), r.is_pointer_button_down_on(), 0.09),
        r,
    }
}

fn focus_ring(p: &Painter, t: &Touch, rect: Rect, radius: f32) {
    if t.r.has_focus() {
        p.rect_stroke(rect.expand(3.0), radius + 3.0, Stroke::new(2.0, white(0.8)), StrokeKind::Middle);
    }
}

/// Faixa que acompanha a borda por dentro, de `rings.0` a `rings.n` pontos, com cor por altura.
fn ring(p: &Painter, r: Rect, radius: f32, rings: &[(f32, f32)], color: impl Fn(f32) -> Color32) {
    const N: u32 = 6;
    let radius = radius.min(r.width() / 2.0).min(r.height() / 2.0);
    let mut m = Mesh::default();
    let core = r.shrink(radius);
    let corners = [core.right_bottom(), core.left_bottom(), core.left_top(), core.right_top()];
    for (q, c) in corners.into_iter().enumerate() {
        for i in 0..=N {
            let a = (q as f32 + i as f32 / N as f32) * std::f32::consts::FRAC_PI_2;
            for &(d, k) in rings {
                let v = c + vec2(a.cos(), a.sin()) * (radius - d);
                m.colored_vertex(v, color(((v.y - r.min.y) / r.height()).clamp(0.0, 1.0)).gamma_multiply(k));
            }
        }
    }
    let (n, total) = (rings.len() as u32, 4 * (N + 1));
    for i in 0..total {
        for j in 0..n - 1 {
            let (a, b) = (i * n + j, (i + 1) % total * n + j);
            m.add_triangle(a, a + 1, b);
            m.add_triangle(b, a + 1, b + 1);
        }
    }
    p.add(m);
}

/// Vidro: reflexo, brilho na cor do tema por dentro e borda mais clara em cima.
/// `on` = 0 é translúcido; 1 é o botão principal, cheio e com luz em volta.
fn glass(p: &Painter, r: Rect, radius: f32, hover: f32, on: f32) {
    glass_in(p, r, radius, hover, on, [accent(0), accent(1), accent(2)]);
}

fn glass_in(p: &Painter, r: Rect, radius: f32, hover: f32, on: f32, [light, from, to]: [Color32; 3]) {
    let round = CornerRadius::same(radius.min(r.height() / 2.0) as u8);
    let [sheen, ramp] = SHEEN.get();
    let shadow = |y, blur, color| Shadow { offset: [0, y], blur, spread: 0, color }.as_shape(r, round);
    p.add(shadow(5, 16, black(0.26)));
    if on > 0.0 {
        p.add(shadow(0, 20, light.gamma_multiply((0.16 + 0.08 * hover) * on)));
        p.rect_filled(r, round, from.gamma_multiply(on));
        p.add(RectShape::filled(r, round, to.gamma_multiply(on)).with_texture(ramp, FULL_UV));
    }
    p.rect_filled(r, round, white(0.05 * hover));
    p.add(RectShape::filled(r, round, Color32::WHITE).with_texture(sheen, FULL_UV));
    let inner = light.gamma_multiply(0.06 + 0.08 * on + 0.06 * hover);
    ring(p, r, radius, &[(0.5, 1.0), (4.0, 0.5), (radius.min(15.0), 0.0)], |_| inner);
    let (top, bottom) = (white(0.24 + 0.12 * on), mix(white(0.10), light, 0.10 + 0.22 * on.max(hover * 0.6)));
    ring(p, r, radius, &[(-0.5, 0.0), (0.5, 1.0), (1.5, 0.0)], |y| top.lerp_to_gamma(bottom, y.sqrt()));
}

/// Fundo embaçado para o vidro que fica em cima da imagem do destaque.
#[derive(Clone, Copy)]
struct Frost {
    tex: Option<TextureId>,
    area: Rect,
    uv: Rect,
    fade: f32,
}

impl Frost {
    fn paint(&self, p: &Painter, r: Rect, radius: f32) {
        let Some(tex) = self.tex else { return };
        let at = |q: Pos2| self.uv.min + (q - self.area.min) / self.area.size() * self.uv.size();
        // A mesma sombra que escurece a imagem embaixo (veja `load_shade` e `hero`).
        let y = (1.45 * (r.center().y - self.area.min.y) / self.area.height() - 0.45).clamp(0.0, 1.0);
        let light = (0.56 * (1.0 - 0.96 * y.powf(0.8)) * 255.0) as u8;
        let tone = Color32::from_gray(light).gamma_multiply(self.fade);
        p.add(RectShape::filled(r, radius, tone).with_texture(tex, Rect::from_min_max(at(r.min), at(r.max))));
    }
}

struct Pill<'a> {
    text: &'a str,
    icon: Option<Icon>,
    /// Falso = vidro translúcido; verdadeiro = vidro cheio, na cor do tema.
    on: bool,
    h: f32,
    font: f32,
}

fn pill_width(p: &Painter, b: &Pill) -> f32 {
    let w = p.layout_no_wrap(b.text.into(), bold(b.font), INK).size().x;
    w + b.h * 0.9 + if b.icon.is_some() { b.font + 8.0 } else { 0.0 }
}

fn pill(ui: &Ui, p: &Painter, min: Pos2, id: impl std::hash::Hash + std::fmt::Debug + Copy, b: Pill, enabled: bool) -> (Response, Rect) {
    let rect = Rect::from_min_size(min, vec2(pill_width(p, &b), b.h));
    let t = touch(ui, rect, id, b.text, b.on);
    let on = ease(ui.ctx().animate_bool_with_time(Id::unique(("ligado", id)), b.on, 0.22));
    let (hover, press) = if enabled { (t.hover, t.press) } else { (0.0, 0.0) };
    let r = rect.shrink2(vec2(rect.width() * 0.02, rect.height() * 0.05) * press);
    let ink = if enabled { mix(INK, Color32::WHITE, on) } else { Color32::from_rgb(150, 150, 156) };
    glass(p, r, b.h / 2.0, hover, if enabled { on } else { 0.0 });
    focus_ring(p, &t, r, b.h / 2.0);
    let mut x = r.min.x + b.h * 0.45;
    if let Some(i) = b.icon {
        paint_icon(p, pos2(x + b.font * 0.5, r.center().y), i, b.font, ink);
        x += b.font + 8.0;
    }
    p.text(pos2(x, r.center().y), Align2::LEFT_CENTER, b.text, bold(b.font), ink);
    (t.r, rect)
}

/// Bandeirinha do Brasil ou dos Estados Unidos (o Windows não tem esses emojis).
fn flag(p: &Painter, c: Pos2, usa: bool) {
    let r = Rect::from_center_size(c, vec2(22.0, 15.0));
    let round = |nw, ne, sw, se| CornerRadius { nw, ne, sw, se };
    let blue = Color32::from_rgb(0, 39, 118);
    if usa {
        p.rect_filled(r, 3.0, Color32::WHITE);
        let h = r.height() / 7.0;
        for i in (0..7).step_by(2) {
            let corners = match i {
                0 => round(3, 3, 0, 0),
                6 => round(0, 0, 3, 3),
                _ => CornerRadius::ZERO,
            };
            let stripe = Rect::from_min_size(r.min + vec2(0.0, i as f32 * h), vec2(r.width(), h));
            p.rect_filled(stripe, corners, Color32::from_rgb(191, 10, 48));
        }
        p.rect_filled(Rect::from_min_size(r.min, vec2(10.0, h * 4.0)), round(3, 0, 0, 0), blue);
        for i in 0..6 {
            let q = r.min + vec2(2.0 + (i % 3) as f32 * 3.0, 2.6 + (i / 3) as f32 * 3.4);
            p.circle_filled(q, 0.7, Color32::WHITE);
        }
    } else {
        p.rect_filled(r, 3.0, Color32::from_rgb(0, 151, 57));
        let diamond = [[-9.0, 0.0], [0.0, -6.0], [9.0, 0.0], [0.0, 6.0]].map(|v| c + vec2(v[0], v[1]));
        p.add(Shape::convex_polygon(diamond.to_vec(), Color32::from_rgb(254, 221, 0), Stroke::NONE));
        p.circle_filled(c, 3.3, blue);
        p.line_segment([c + vec2(-3.0, -0.6), c + vec2(3.0, 0.8)], Stroke::new(0.9, Color32::WHITE));
    }
    p.rect_stroke(r, 3.0, Stroke::new(1.0, black(0.25)), StrokeKind::Inside);
}

/// Etiqueta sem clique.
fn tag(p: &Painter, min: Pos2, text: &str, dot: Option<Color32>, back: Frost) -> Rect {
    let g = p.layout_no_wrap(text.into(), bold(13.0), INK);
    let extra = if dot.is_some() { 15.0 } else { 0.0 };
    let r = Rect::from_min_size(min, vec2(g.size().x + 28.0 + extra, 32.0));
    back.paint(p, r, 16.0);
    glass(p, r, 16.0, 0.0, 0.0);
    if let Some(c) = dot {
        p.circle_filled(pos2(r.min.x + 18.0, r.center().y), 4.0, c);
    }
    p.galley(pos2(r.min.x + 14.0 + extra, r.center().y - g.size().y / 2.0), g, INK);
    r
}

/// Imagem com cantos arredondados, cortada para preencher (`zoom` > 1 aproxima).
fn picture(p: &Painter, r: Rect, radius: u8, tex: &TextureHandle, zoom: f32, tint: Color32) {
    p.add(RectShape::filled(r, radius, tint).with_texture(tex.id(), cover(r, zoom)));
}

/// Pedaço da imagem que preenche `r` sem esticar.
fn cover(r: Rect, zoom: f32) -> Rect {
    let (img, dst) = (THUMB.0 as f32 / THUMB.1 as f32, r.width() / r.height());
    let size = if dst > img { vec2(1.0, img / dst) } else { vec2(dst / img, 1.0) } / zoom;
    Rect::from_center_size(pos2(0.5, 0.5), size)
}

// ---------------------------------------------------------------- telas

impl eframe::App for App {
    fn clear_color(&self, _: &Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        guard::drill("janela");
        let seen = ctx.input(|i| {
            let v = i.viewport();
            v.minimized != Some(true) && i.focused
        });
        self.active.store(seen, Relaxed);
        self.sync(&ctx);

        let full = ui.max_rect();
        let p = ui.painter().clone();
        // Só anda com a janela em uso: com um jogo na frente, para e não gasta nada.
        let dt = self.glow_last.elapsed().as_secs_f32();
        self.glow_last = Instant::now();
        if seen {
            self.glow.t += dt.min(0.1) * Glow::SPEED;
            ctx.request_repaint_after(Glow::FRAME);
        }
        let (now, goal) = (LOOK.get(), look(self.theme));
        if now != goal {
            // Troca suave de cor, em uns 0,4 s.
            let k = (dt.min(0.1) * 9.0).min(1.0);
            let near = (0..12).all(|i| (goal[i] - now[i]).abs() < 0.01);
            LOOK.set(if near { goal } else { std::array::from_fn(|i| now[i] + (goal[i] - now[i]) * k) });
            ctx.request_repaint();
        }
        self.glow.area = full;
        let big = ctx.input(|i| i.viewport().maximized == Some(true) || i.viewport().fullscreen == Some(true));
        let radius = if big { 0 } else { RADIUS };
        if seen {
            let mut last = SIZE.hold();
            let size = if big { last.map_or(vec2(1180.0, 760.0), |l| l.0) } else { full.size() };
            *last = Some((size, big));
        }
        self.glow.window(&p, &mut self.glow_tex, radius, 1.0);
        let grab = ui.interact(Rect::from_min_size(full.min, vec2(full.width(), 50.0)), Id::unique("arrastar"), Sense::click_and_drag());
        if grab.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!big));
        } else if grab.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }

        let boot = self.born.elapsed().as_secs_f32();
        if boot > 0.75 {
            let side = Rect::from_min_max(full.min, pos2(full.min.x + 262.0, full.max.y));
            let main = Rect::from_min_max(pos2(side.max.x, full.min.y), full.max);
            self.sidebar(ui, side);
            self.main(ui, main);
        }
        self.news_box(ui, full, radius, boot > 1.25);
        window_buttons(ui, full, big);
        if !big {
            resize_edges(&ctx, full);
            p.rect_stroke(full, radius, Stroke::new(1.0, white(0.10)), StrokeKind::Inside);
        }
        self.toasts(ui, full);
        if boot < 1.25 {
            splash(ui, full, boot, &self.mark, self.glow, &self.glow_tex, radius);
            ctx.request_repaint();
        } else if self.page_since.elapsed().as_secs_f32() < 0.9 {
            ctx.request_repaint();
        }
        if self.session.is_some() {
            // No ar, o cronômetro e os números mudam poucas vezes por segundo.
            ctx.request_repaint_after(Duration::from_millis(if seen { 250 } else { 1000 }));
        }
    }
}

/// Cantos da janela, no mesmo estilo dos cartões.
const RADIUS: u8 = 22;

/// Minimizar, maximizar e fechar, desenhados sobre o fundo do programa.
fn window_buttons(ui: &Ui, full: Rect, big: bool) {
    let p = ui.painter();
    for (i, name) in [tr("Fechar", "Close"), if big { tr("Restaurar", "Restore") } else { tr("Maximizar", "Maximize") }, tr("Minimizar", "Minimize")].into_iter().enumerate() {
        let c = pos2(full.max.x - 24.0 - 19.0 - i as f32 * 44.0, full.min.y + 28.0);
        let r = Rect::from_center_size(c, vec2(38.0, 32.0));
        let t = touch(ui, r, ("janela", i), name, false);
        let hot = if i == 0 { LIVE } else { white(0.16) };
        p.rect_filled(r.shrink(t.press), 12.0, hot.gamma_multiply(t.hover));
        focus_ring(p, &t, r, 12.0);
        let st = Stroke::new(1.5, mix(SOFT, Color32::WHITE, t.hover));
        match i {
            0 => {
                p.line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], st);
                p.line_segment([c + vec2(5.0, -5.0), c + vec2(-5.0, 5.0)], st);
            }
            1 if big => {
                p.rect_stroke(Rect::from_center_size(c + vec2(-1.5, 1.5), Vec2::splat(8.5)), 1.5, st, StrokeKind::Middle);
                p.add(Shape::line(vec![c + vec2(-2.0, -5.5), c + vec2(4.5, -5.5), c + vec2(5.5, -4.5), c + vec2(5.5, 2.0)], st));
            }
            1 => drop(p.rect_stroke(Rect::from_center_size(c, Vec2::splat(10.0)), 2.0, st, StrokeKind::Middle)),
            _ => drop(p.line_segment([c + vec2(-5.5, 0.0), c + vec2(5.5, 0.0)], st)),
        }
        if t.r.clicked() {
            ui.ctx().send_viewport_cmd(match i {
                0 => ViewportCommand::Close,
                1 => ViewportCommand::Maximized(!big),
                _ => ViewportCommand::Minimized(true),
            });
        }
    }
}

/// Puxar as bordas para mudar o tamanho, já que a moldura do Windows saiu.
fn resize_edges(ctx: &Context, full: Rect) {
    use ResizeDirection::*;
    let Some(q) = ctx.input(|i| i.pointer.latest_pos()) else { return };
    let near = |d: f32, m: f32| (-1.0..m).contains(&d);
    let side = |m: f32| (near(q.x - full.min.x, m), near(full.max.x - q.x, m), near(q.y - full.min.y, m), near(full.max.y - q.y, m));
    let (w, e, n, s) = side(5.0);
    if !(w || e || n || s) {
        return;
    }
    let (w, e, n, s) = side(16.0); // perto do canto, puxa os dois lados
    let (dir, cursor) = match (w, e, n, s) {
        (true, _, true, _) => (NorthWest, CursorIcon::ResizeNwSe),
        (_, true, _, true) => (SouthEast, CursorIcon::ResizeNwSe),
        (_, true, true, _) => (NorthEast, CursorIcon::ResizeNeSw),
        (true, _, _, true) => (SouthWest, CursorIcon::ResizeNeSw),
        (true, ..) => (West, CursorIcon::ResizeHorizontal),
        (_, true, ..) => (East, CursorIcon::ResizeHorizontal),
        (_, _, true, _) => (North, CursorIcon::ResizeVertical),
        _ => (South, CursorIcon::ResizeVertical),
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
    }
}

/// Abertura: a marca surge, o nome sai de trás dela e a cortina se abre.
fn splash(ui: &Ui, full: Rect, t: f32, mark: &TextureHandle, glow: Glow, back: &TextureHandle, radius: u8) {
    let layer = LayerId::new(Order::Foreground, Id::unique("abertura"));
    let mut p = ui.ctx().layer_painter(layer);
    let out = ease((t - 0.8) / 0.4);
    p.set_opacity(1.0 - out);
    glow.stretch(&p, back, radius, 1.0);
    let c = full.center();
    let s = 68.0 + out * 26.0;
    let word = ease((t - 0.32) / 0.4);
    let g = p.layout_no_wrap("BlayLive".into(), head(44.0), white(word));
    let total = s + (20.0 + g.size().x) * word;
    let x = c.x - total / 2.0;
    let k = ease((t - 0.05) / 0.42);
    let r = Rect::from_center_size(pos2(x + s / 2.0, c.y), Vec2::splat(s * (0.55 + 0.45 * k)));
    p.image(mark.id(), r, FULL_UV, white(k));
    p.galley(pos2(x + s + 20.0 - (1.0 - word) * 14.0, c.y - g.size().y / 2.0), g, INK);
}
impl App {
    /// Entrada em cascata: (opacidade, deslocamento vertical) do item `i`.
    fn enter(&self, i: usize) -> (f32, f32) {
        let now = Instant::now();
        let t = if now < self.page_since {
            0.0
        } else {
            (now - self.page_since).as_secs_f32()
        };
        let k = ease((t - i.min(12) as f32 * 0.035) / 0.38);
        (k, (1.0 - k) * 18.0)
    }

    fn live_time(&self) -> Option<String> {
        let s = self.session.as_ref()?.clock.elapsed().as_secs();
        Some(if s >= 3600 {
            format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
        } else {
            format!("{:02}:{:02}", s / 60, s % 60)
        })
    }

    fn sidebar(&mut self, ui: &mut Ui, area: Rect) {
        let p = ui.painter().clone();
        let x = area.min.x + 22.0;
        p.image(self.mark.id(), Rect::from_min_size(pos2(x + 2.0, area.min.y + 27.0), Vec2::splat(26.0)), FULL_UV, Color32::WHITE);
        p.text(pos2(x + 38.0, area.min.y + 40.0), Align2::LEFT_CENTER, "BlayLive", head(19.0), INK);

        let count = self.windows.len().to_string();
        let device = match self.device {
            Some(Device::Cpu) => "CPU",
            Some(_) => "GPU",
            None => "",
        };
        let clips = if self.clip.on { tr("Ligado", "On") } else { tr("Desligado", "Off") };
        // O título de cada grupo separa o que é só da transmissão do que é só dos clipes.
        let items = [
            (Some((tr("TRANSMISSÃO", "STREAM"), LIVE)), Page::Source, Icon::Apps, tr("Tela e apps", "Screen and apps"), count),
            (None, Page::Quality, Icon::Gauge, tr("Qualidade", "Quality"), self.quality().height.to_string() + "p"),
            (Some((tr("CLIPES", "CLIPS"), CLIP)), Page::Clip, Icon::Scissors, tr("Clipar", "Clip"), clips.to_string()),
            (Some((tr("GERAL", "GENERAL"), DIM)), Page::Device, Icon::Chip, tr("Desempenho", "Performance"), device.to_string()),
            (None, Page::Settings, Icon::Gear, tr("Configurações", "Settings"), tr("PT", "EN").to_string()),
        ];
        // Em uma janela baixa, tudo fica um pouco mais junto.
        let tall = ((area.height() - 600.0) / 120.0).clamp(0.0, 1.0);
        let (pitch, title) = (44.0 + 6.0 * tall, 21.0 + 7.0 * tall);
        let mut end = area.min.y + 74.0;
        let tops = items.each_ref().map(|i| {
            end += if i.0.is_some() { title } else { 0.0 };
            let y = end;
            end += pitch;
            y
        });
        let idx = items.iter().position(|i| i.1 == self.page).unwrap_or(0);
        let y = ui.ctx().animate_value_with_time(Id::unique("nav"), tops[idx] - area.min.y, 0.18);
        let sel = Rect::from_min_size(pos2(x, area.min.y + y), vec2(area.width() - 34.0, pitch - 4.0));
        p.rect_filled(sel, 15.0, black(0.22));
        glass(&p, sel, 15.0, 0.6, 0.0);
        for (i, (group, page, icon, text, info)) in items.into_iter().enumerate() {
            if let Some((name, color)) = group {
                let y = tops[i] - title / 2.0 + 1.0;
                p.circle_filled(pos2(x + 17.0, y), 3.0, color);
                p.text(pos2(x + 27.0, y), Align2::LEFT_CENTER, name, bold(11.0), DIM);
            }
            let r = Rect::from_min_size(pos2(x, tops[i]), sel.size());
            let t = touch(ui, r, ("nav", i), text, page == self.page);
            let on = ease(ui.ctx().animate_bool_with_time(Id::unique(("nav-on", i)), page == self.page, 0.2));
            let ink = mix(SOFT, INK, on.max(t.hover));
            let dx = t.hover * 3.0 * (1.0 - on) + t.press;
            paint_icon(&p, pos2(r.min.x + 32.0 + dx, r.center().y), icon, 18.0, ink);
            p.text(pos2(r.min.x + 60.0 + dx, r.center().y), Align2::LEFT_CENTER, text, bold(15.5), ink);
            p.text(pos2(r.max.x - 14.0, r.center().y), Align2::RIGHT_CENTER, info, body(13.0), SOFT);
            focus_ring(&p, &t, r, 15.0);
            if page == Page::Clip && self.clip.on {
                let w = p.layout_no_wrap(clips.into(), body(13.0), SOFT).size().x;
                p.circle_filled(pos2(r.max.x - 24.0 - w, r.center().y), 3.5, CLIP);
            }
            if t.r.clicked() {
                self.go(page);
            }
        }

        // Temas: uma bolinha para cada cor.
        let y = end + 18.0 + 6.0 * tall;
        let mut shown = tr(THEMES[self.theme].0, THEMES[self.theme].1);
        for (i, (pt, en, tint)) in THEMES.into_iter().enumerate() {
            let name = tr(pt, en);
            let c = pos2(x + 27.0 + i as f32 * 43.0, y + 34.0);
            let t = touch(ui, Rect::from_center_size(c, Vec2::splat(40.0)), ("tema", i), msg!("Tema {name}", "{name} theme").text(), i == self.theme);
            let on = ease(ui.ctx().animate_bool_with_time(Id::unique(("tema-on", i)), i == self.theme, 0.2));
            let r = 12.0 + t.hover - t.press;
            p.circle(c, r, if i == 0 { Color32::from_gray(16) } else { glow_tone(118.0, tint) }, Stroke::new(1.0, white(0.3)));
            let dot = Rect::from_center_size(c, Vec2::splat(r * 2.0));
            p.add(RectShape::filled(dot, r, Color32::WHITE).with_texture(SHEEN.get()[0], FULL_UV));
            ring(&p, dot, r, &[(-0.5, 0.0), (0.5, 1.0), (1.5, 0.0)], |y| white(0.36 - 0.16 * y));
            p.circle_stroke(c, r + 4.0, Stroke::new(2.0, white(on)));
            focus_ring(&p, &t, Rect::from_center_size(c, Vec2::splat(34.0)), 17.0);
            if t.r.hovered() {
                shown = name;
            }
            if t.r.clicked() && i != self.theme {
                self.theme = i;
                self.save();
                ui.ctx().request_repaint();
            }
        }
        p.text(pos2(x + 14.0, y), Align2::LEFT_CENTER, tr("Tema", "Theme"), bold(13.5), SOFT);
        p.text(pos2(area.max.x - 26.0, y), Align2::RIGHT_CENTER, shown, body(13.0), SOFT);

        // Cartão de baixo: começa e para a transmissão de qualquer página.
        let card = Rect::from_min_max(
            pos2(x, area.max.y - 100.0),
            pos2(area.max.x - 12.0, area.max.y - 22.0),
        );
        let live = self.live_time();
        let ready = self.source.is_some() && self.device.is_some();
        let name = if live.is_some() { tr("Parar transmissão", "Stop streaming") } else { tr("Transmitir", "Go live") };
        let t = touch(ui, card, "cartao", name, live.is_some());
        glass(&p, card, 22.0, t.hover, 0.0);
        focus_ring(&p, &t, card, 22.0);
        let (small, big) = match &live {
            Some(time) => (msg!("No ar há {time}", "Live for {time}").to_string(), tr("Parar", "Stop")),
            None if ready => (tr("Tudo pronto", "All set").into(), tr("Transmitir", "Go live")),
            None => (tr("Falta escolher", "Still to pick").into(), tr("Aplicativo", "An app")),
        };
        p.text(card.min + vec2(20.0, 28.0), Align2::LEFT_CENTER, small, body(13.5), SOFT);
        p.text(card.min + vec2(20.0, 50.0), Align2::LEFT_CENTER, big, head(16.5), INK);
        let c = pos2(card.max.x - 38.0, card.center().y);
        let radius = 21.0 + t.hover * 1.5 - t.press * 2.0;
        let ball = Rect::from_center_size(c, Vec2::splat(radius * 2.0));
        if live.is_some() {
            // Parar é vermelho em todos os temas, para ser fácil de achar.
            let red = [Color32::from_rgb(255, 156, 148), Color32::from_rgb(214, 44, 34), Color32::from_rgb(236, 62, 50)];
            glass_in(&p, ball, radius, t.hover, 1.0, red);
            paint_icon(&p, c, Icon::Stop, 18.0, Color32::WHITE);
        } else {
            glass(&p, ball, radius, t.hover, ready as u8 as f32);
            paint_icon(&p, c, Icon::Play, 16.0, white(if ready { 1.0 } else { 0.5 }));
        }
        if t.r.clicked() {
            self.main_action(ready);
        }
        self.update_button(ui, &p, Rect::from_min_max(pos2(card.min.x, card.min.y - 60.0), pos2(card.max.x, card.min.y - 10.0)));
    }

    /// Caixinha de português ou inglês, trocado na hora. `end` = meio da ponta direita.
    fn language_box(&mut self, ui: &Ui, p: &Painter, end: Pos2) {
        let names = [("Português", false), ("English", true)];
        let wide = names.map(|(n, _)| p.layout_no_wrap(n.into(), bold(13.0), INK).size().x + 52.0);
        let size = vec2(wide[0] + wide[1] + 8.0, 40.0);
        let area = Rect::from_min_size(end - vec2(size.x, size.y / 2.0), size);
        p.rect_filled(area, 20.0, black(0.22));
        glass(p, area, 20.0, 0.0, 0.0);
        let mut x = area.min.x + 4.0;
        for (i, (name, en)) in names.into_iter().enumerate() {
            let r = Rect::from_min_size(pos2(x, area.min.y + 4.0), vec2(wide[i], 32.0));
            x = r.max.x;
            let on = lang::english() == en;
            let t = touch(ui, r, ("idioma", i), name, on);
            let k = ease(ui.ctx().animate_bool_with_time(Id::unique(("idioma-on", i)), on, 0.2));
            if k > 0.0 {
                let mut p = p.clone();
                p.multiply_opacity(k);
                glass(&p, r, 16.0, t.hover, 1.0);
            } else {
                p.rect_filled(r, 16.0, white(0.07 * t.hover));
            }
            focus_ring(p, &t, r, 16.0);
            flag(p, pos2(r.min.x + 23.0, r.center().y), en);
            p.text(pos2(r.min.x + 40.0, r.center().y), Align2::LEFT_CENTER, name, bold(13.0), mix(SOFT, Color32::WHITE, k));
            if t.r.clicked() && !on {
                lang::set(en);
                self.save();
                ui.ctx().request_repaint();
            }
        }
    }

    /// Só aparece quando há versão nova no GitHub.
    fn update_button(&mut self, ui: &Ui, p: &Painter, r: Rect) {
        if let Some(e) = self.update_error.hold().take() {
            self.toast = Some((Instant::now(), e));
        }
        let (text, done, version) = match update::state() {
            update::State::Current => return,
            update::State::Replaced => {
                LEAVE.store(true, Relaxed);
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            update::State::Available(v) => (msg!("Atualizar para {v}", "Update to {v}").to_string(), None, v),
            update::State::Downloading(v, k) => (format!("{} {:.0}%", tr("Baixando…", "Downloading…"), k * 100.0), Some(k), v),
        };
        let t = touch(ui, r, "atualizar", &text, false);
        let t_in = ease(ui.ctx().animate_bool_with_time(Id::unique("atualizar-surge"), true, 0.4));
        let mut p = p.clone();
        p.multiply_opacity(t_in);
        glass(&p, r, 18.0, t.hover, done.is_none() as u8 as f32);
        if let Some(k) = done {
            let k = ui.ctx().animate_value_with_time(Id::unique("baixando"), k, 0.15);
            let bar = Rect::from_min_max(pos2(r.min.x + 18.0, r.max.y - 9.0), pos2(r.max.x - 18.0, r.max.y - 6.0));
            p.rect_filled(bar, 1.5, white(0.14));
            p.rect_filled(Rect::from_min_max(bar.min, pos2(bar.min.x + bar.width() * k, bar.max.y)), 1.5, INK);
        }
        focus_ring(&p, &t, r, 18.0);
        paint_icon(&p, pos2(r.min.x + 28.0, r.center().y), Icon::Down, 15.0, Color32::WHITE);
        p.text(pos2(r.min.x + 48.0, r.center().y), Align2::LEFT_CENTER, &text, bold(14.5), Color32::WHITE);
        if t.r.clicked() && done.is_none() {
            if self.session.is_some() {
                self.toast = Some((Instant::now(), msg!("Pare a transmissão para atualizar: o programa precisa reabrir.", "Stop streaming to update: the app has to reopen.")));
                return;
            }
            let (ctx, slot) = (ui.ctx().clone(), self.update_error.clone());
            update::install(version, move || ctx.request_repaint(), move |e| *slot.hold() = Some(e));
        }
    }

    fn main_action(&mut self, ready: bool) {
        if self.session.is_some() {
            self.stop();
        } else if ready {
            self.start();
        } else {
            self.apps = true;
            self.go(Page::Source);
        }
    }

    fn main(&mut self, ui: &mut Ui, area: Rect) {
        let inner = Rect::from_min_max(area.min + vec2(14.0, 54.0), area.max - vec2(24.0, 0.0));
        let clipping = self.page == Page::Clip;
        let hero_h = if clipping { (inner.height() * 0.36).clamp(214.0, 300.0) } else { (inner.height() * 0.44).clamp(250.0, 420.0) };
        let hero = Rect::from_min_size(inner.min, vec2(inner.width(), hero_h));
        if clipping {
            self.clip_hero(ui, hero);
        } else {
            self.hero(ui, hero);
        }

        // Folga dos lados para a luz em volta dos botões não ser cortada.
        const SIDE: i8 = 12;
        let below = Rect::from_min_max(pos2(inner.min.x - SIDE as f32, hero.max.y + 6.0), inner.max + vec2(SIDE as f32, 0.0));
        let mut child = ui.new_child(UiBuilder::new().max_rect(below).id_salt("conteudo"));
        ScrollArea::vertical()
            .id_salt(self.page as u8)
            .auto_shrink(false)
            // Com as novidades na frente, a roda do mouse é só delas.
            .scroll_source(if self.news { scroll_area::ScrollSource::NONE } else { Default::default() })
            .show(&mut child, |ui| {
                Frame::new().inner_margin(Margin::symmetric(SIDE, 0)).show(ui, |ui| match self.page {
                    Page::Source => self.sources(ui),
                    Page::Quality => self.qualities(ui),
                    Page::Clip => self.clipping(ui),
                    Page::Device => self.devices(ui),
                    Page::Settings => self.settings(ui),
                })
            });
        // A lista some suavemente ao passar por baixo do destaque.
        let edge = Rect::from_min_size(below.min, vec2(below.width(), 14.0));
        self.glow.paint(ui.painter(), edge, 1.0, 0.0);
    }

    /// Fundo do destaque: a imagem do que está escolhido, com transição ao trocar.
    fn backdrop(&self, ui: &Ui, r: Rect, target: Option<Target>) -> (Painter, Frost) {
        let t = Instant::now().saturating_duration_since(self.born + Duration::from_millis(850)).as_secs_f32();
        let k = ease(t / 0.5);
        let mut p = ui.painter_at(r.expand(4.0));
        p.multiply_opacity(k);
        p.rect_filled(r, 28.0, shade(15, 16));
        let tex = target.and_then(|t| self.textures.get(&t));
        let fade = ui.ctx().animate_bool_with_time(Id::unique(("destaque", target)), tex.is_some(), 0.35);
        let back = Frost { tex: tex.map(|t| t[1].id()), area: r, uv: cover(r, 1.0), fade };
        if let Some([tex, _]) = tex {
            picture(&p, r, 28, tex, 1.0 + (1.0 - ease(fade)) * 0.06, white(fade));
        }
        p.rect_filled(r, 28.0, black(0.2));
        // A textura começa acima do cartão para a sombra só aparecer do meio para baixo.
        let uv = Rect::from_min_max(pos2(0.0, -0.45), pos2(1.0, 1.0));
        p.add(RectShape::filled(r, 28, Color32::WHITE).with_texture(self.shade.id(), uv));
        (p, back)
    }

    fn hero(&mut self, ui: &mut Ui, r: Rect) {
        let pad = 24.0;
        let (p, back) = self.backdrop(ui, r, self.source.as_ref().map(|s| s.target));
        let first = tag(&p, r.min + vec2(pad, pad + 2.0), tr("Transmissão", "Stream"), Some(LIVE), back);

        let status = self.session.as_ref().map(|s| (s.status(), s.hub.viewers()));
        // No ar, vale a conexão da própria transmissão; fora dele, a última resposta dos servidores.
        let ok = match &status {
            Some((st, _)) if st.down => Some(false),
            Some((st, _)) if st.link.is_some() => Some(true),
            _ => crate::net::online(),
        };
        if let Some(ok) = ok {
            let text = if ok { tr("Servidores disponíveis", "Servers available") } else { tr("Servidores indisponíveis", "Servers unavailable") };
            tag(&p, pos2(first.max.x + 8.0, first.min.y), text, Some(if ok { GOOD } else { LIVE }), back);
        }
        if let Some((st, _)) = &status {
            if st.link.is_some() && self.link_since.is_none() {
                self.link_since = Some(Instant::now());
            }
        }

        // Em cima, só no ar: os números.
        let y = r.min.y + pad;
        if let Some((st, viewers)) = &status {
            let on_air = st.link.is_some();
            let mut right = r.max.x - pad;
            let mut put = |text: String, dot: Option<Color32>| {
                let w = p.layout_no_wrap(text.clone(), bold(13.0), INK).size().x + 28.0 + if dot.is_some() { 15.0 } else { 0.0 };
                right -= w;
                tag(&p, pos2(right, y + 2.0), &text, dot, back);
                right -= 8.0;
            };
            if on_air && *viewers > 0 && r.width() > 760.0 {
                put(format!("{:.0} fps · {:.1} Mbps · {}", st.fps, st.mbps, st.encoder), None);
            }
            if on_air {
                put(format!("{viewers} {}", tr("assistindo", "watching")), None);
                if st.down {
                    put(tr("Reconectando", "Reconnecting").into(), Some(CLIP));
                } else {
                    put(tr("AO VIVO", "LIVE").into(), Some(LIVE));
                }
            }
        }

        // Embaixo: título e qualidade, ou o link. O botão de transmitir e parar fica na barra lateral.
        let by = r.max.y - 60.0;
        let title = match &self.source {
            Some(s) => s.name().to_string(),
            None => tr("Escolha um aplicativo", "Pick an app").into(),
        };
        let size = (r.width() / 22.0).clamp(24.0, 38.0);
        let g = fit(&p, &title, head(size), INK, r.width() - pad * 2.0, 2);
        p.galley(pos2(r.min.x + pad, by - 18.0 - g.size().y), g, INK);

        match &status {
            None => {
                // Só avisa sobre o som quando a transmissão ficaria muda.
                let note = match &self.source {
                    Some(s) if crate::procs::is_discord(&s.detail) => tr("Sem som: o Discord não vai na transmissão", "No sound: Discord is never streamed"),
                    Some(_) => "",
                    None => tr("Clique em uma janela aqui embaixo", "Click a window down here"),
                };
                let mut x = r.min.x + pad;
                if !note.is_empty() {
                    x = tag(&p, pos2(x, by + 5.0), note, None, back).max.x + 8.0;
                }
                if x + 130.0 < r.max.x - pad {
                    tag(&p, pos2(x, by + 5.0), &self.quality_name(), None, back);
                }
            }
            Some((st, _)) => {
                self.link_box(ui, &p, Rect::from_min_max(pos2(r.min.x + pad, by - 2.0), pos2(r.max.x - pad, by + 44.0)), st, back);
            }
        }
    }

    fn link_box(&mut self, ui: &Ui, p: &Painter, area: Rect, st: &engine::Status, back: Frost) {
        let Some(link) = &st.link else {
            // Quadradinhos de progresso enquanto o link é criado e testado.
            let t = self.born.elapsed().as_secs_f32();
            let r = Rect::from_min_size(area.min, vec2(area.width().min(300.0), area.height()));
            back.paint(p, r, 23.0);
            glass(p, r, 23.0, 0.0, 0.0);
            if st.error.is_none() {
                for i in 0..4 {
                    let a = ((t * 5.0 - i as f32 * 0.7).sin() * 0.5 + 0.5).powi(2);
                    let q = Rect::from_min_size(pos2(r.min.x + 20.0 + i as f32 * 12.0, r.center().y - 4.0), vec2(8.0, 8.0));
                    p.rect_filled(q, 2.0, white(0.2 + 0.8 * a));
                }
                ui.ctx().request_repaint_after(Duration::from_millis(33));
            }
            let text = if st.error.is_some() { tr("Sem link", "No link") } else { st.step.text() };
            let dx = if st.error.is_some() { 20.0 } else { 80.0 };
            p.text(pos2(r.min.x + dx, r.center().y), Align2::LEFT_CENTER, text, bold(14.5), INK);
            return;
        };
        let k = ease(self.link_since.map_or(1.0, |t| t.elapsed().as_secs_f32()) / 0.4);
        if k < 1.0 {
            ui.ctx().request_repaint();
        }
        let copied = self.copied.is_some_and(|t| t.elapsed() < Duration::from_secs(2));
        let b = Pill {
            text: if copied { tr("Copiado", "Copied") } else { tr("Copiar link", "Copy link") },
            icon: Some(if copied { Icon::Check } else { Icon::Copy }),
            on: true,
            h: 38.0,
            font: 14.0,
        };
        let bw = pill_width(p, &b);
        let shown = link.trim_start_matches("https://");
        let tw = p.layout_no_wrap(shown.into(), bold(16.0), INK).size().x;
        let r = Rect::from_min_size(area.min, vec2((tw + bw + 44.0).min(area.width()) * (0.7 + 0.3 * k), area.height()));
        back.paint(p, r, 23.0);
        glass(p, r, 23.0, 0.0, 0.0);
        label(p, pos2(r.min.x + 20.0, r.center().y), Align2::LEFT_CENTER, shown, bold(16.0), white(k), r.width() - bw - 40.0);
        let (resp, _) = pill(ui, p, pos2(r.max.x - bw - 4.0, r.min.y + 4.0), "copiar", b, true);
        if resp.clicked() {
            let url = if link.starts_with("http") { link.clone() } else { format!("https://{link}") };
            if copy(&url) {
                self.copied = Some(Instant::now());
            }
        }
        if copied {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
    }

    /// Título da página; devolve a área da linha.
    fn heading(&self, ui: &mut Ui, text: &str, info: &str) -> Rect {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
        let (a, dy) = self.enter(0);
        let mut p = ui.painter().clone();
        p.multiply_opacity(a);
        let t = p.text(pos2(r.min.x + 4.0, r.center().y + dy + 4.0), Align2::LEFT_CENTER, text, head(20.0), INK);
        p.text(pos2(t.max.x + 12.0, t.center().y + 1.0), Align2::LEFT_CENTER, info, body(13.5), DIM);
        r
    }

    /// Grade responsiva: chama `cell(app, ui, retângulo, painter, índice)` para cada item.
    fn grid(&mut self, ui: &mut Ui, n: usize, min_w: f32, height: impl Fn(f32) -> f32, mut cell: impl FnMut(&mut Self, &Ui, Rect, &Painter, usize)) {
        let gap = 14.0;
        let w = ui.available_width() - 6.0;
        let cols = ((w + gap) / (min_w + gap)).floor().max(1.0) as usize;
        let cw = (w - gap * (cols - 1) as f32) / cols as f32;
        let h = height(cw);
        for row in 0..n.div_ceil(cols) {
            let (area, _) = ui.allocate_exact_size(vec2(w, h + gap), Sense::hover());
            if !ui.is_rect_visible(area) {
                continue;
            }
            for c in 0..cols.min(n - row * cols) {
                let i = row * cols + c;
                let (a, dy) = self.enter(i + 1);
                let mut p = ui.painter().clone();
                p.multiply_opacity(a);
                let r = Rect::from_min_size(area.min + vec2(c as f32 * (cw + gap), dy + 2.0), vec2(cw, h));
                cell(self, ui, r, &p, i);
            }
        }
    }

    /// "Tela inteira" ou "Aplicativo / jogo", na linha do título.
    fn kind_switch(&mut self, ui: &Ui, row: Rect) {
        let p = ui.painter().clone();
        let kinds = [(tr("Tela inteira", "Entire screen"), false), (tr("Aplicativo / jogo", "App / game"), true)];
        let make = |text, on| Pill { text, icon: None, on, h: 36.0, font: 14.0 };
        let total: f32 = kinds.iter().map(|k| pill_width(&p, &make(k.0, false)) + 8.0).sum();
        // Posição fixa, depois do maior título: os botões não pulam ao trocar.
        let mut x = row.min.x + 324.0_f32.min(row.width() - total);
        for (i, (text, apps)) in kinds.into_iter().enumerate() {
            let (resp, r) = pill(ui, &p, pos2(x, row.center().y - 14.0), ("tipo", i), make(text, self.apps == apps), true);
            x = r.max.x + 8.0;
            if resp.clicked() && self.apps != apps {
                self.apps = apps;
                self.page_since = Instant::now();
                if !apps {
                    if let Some(s) = self.screens.first().cloned() {
                        self.pick(s);
                    }
                } else if self.session.is_none() {
                    self.source = None;
                }
            }
        }
    }

    fn sources(&mut self, ui: &mut Ui) {
        let list = if self.apps { self.windows.clone() } else { self.screens.clone() };
        let row = if self.apps {
            let n = list.len();
            self.heading(ui, tr("Janelas abertas", "Open windows"), &format!("{n} {}", if n == 1 { tr("janela", "window") } else { tr("janelas", "windows") }))
        } else {
            self.heading(ui, if list.len() > 1 { tr("Suas telas", "Your screens") } else { tr("Sua tela", "Your screen") }, "")
        };
        self.kind_switch(ui, row);
        if list.is_empty() {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 90.0), Sense::hover());
            ui.painter().text(r.left_top() + vec2(4.0, 10.0), Align2::LEFT_TOP, tr("Abra um aplicativo ou jogo e ele aparece aqui.", "Open an app or game and it shows up here."), body(15.0), DIM);
        }
        let chosen = self.source.as_ref().map(|s| s.target);
        self.cards(ui, &list, chosen, Self::pick);
        ui.add_space(24.0);
    }

    /// Cartões com a prévia de cada tela ou janela.
    fn cards(&mut self, ui: &mut Ui, list: &[Source], chosen: Option<Target>, pick: fn(&mut Self, Source)) {
        self.grid(ui, list.len(), 236.0, |w| w * 9.0 / 16.0 + 56.0, |app, ui, r, p, i| {
            let s = &list[i];
            let name = s.name();
            let on = chosen == Some(s.target);
            let t = touch(ui, r, ("fonte", s.target), name.text(), on);
            let sel = ease(ui.ctx().animate_bool_with_time(Id::unique(("sel", s.target)), on, 0.22));
            let img = Rect::from_min_size(r.min, vec2(r.width(), r.width() * 9.0 / 16.0));
            let img = img.shrink(t.press * 3.0).translate(vec2(0.0, -2.0 * t.hover));
            p.rect_filled(img, 16.0, shade(17, 18));
            let has = app.textures.get(&s.target);
            let shown = ui.ctx().animate_bool_with_time(Id::unique(("foto", s.target)), has.is_some(), 0.35);
            if let Some([tex, _]) = has {
                let light = 0.86 + 0.14 * t.hover.max(sel);
                let tint = Color32::WHITE.linear_multiply(shown);
                picture(p, img, 16, tex, 1.0 + 0.05 * t.hover, mix(Color32::TRANSPARENT, tint, light));
            }
            if s.minimized {
                p.text(img.center(), Align2::CENTER_CENTER, tr("Minimizada", "Minimized"), bold(13.5), DIM);
            }
            let edge = mix(white(0.07 + 0.12 * t.hover), mix(accent(0), Color32::WHITE, 0.3), sel);
            p.rect_stroke(img, 16.0, Stroke::new(1.0 + 1.2 * sel, edge), StrokeKind::Inside);
            if sel > 0.0 {
                let c = img.right_top() + vec2(-22.0, 22.0);
                glass(p, Rect::from_center_size(c, Vec2::splat(24.0 * sel)), 12.0 * sel, 0.0, 1.0);
                paint_icon(p, c, Icon::Check, 12.0 * sel, Color32::WHITE);
            }
            focus_ring(p, &t, img, 16.0);
            let y = r.min.y + r.width() * 9.0 / 16.0 + 18.0;
            label(p, pos2(r.min.x + 4.0, y), Align2::LEFT_CENTER, name.text(), bold(14.5), mix(Color32::from_rgb(200, 200, 205), INK, t.hover.max(sel)), r.width() - 8.0);
            label(p, pos2(r.min.x + 4.0, y + 19.0), Align2::LEFT_CENTER, &s.detail, body(12.5), DIM, r.width() - 8.0);
            if t.r.clicked() {
                pick(app, s.clone());
            }
        });
    }

    /// Caixa de escolha: vidro translúcido; cheio, na cor do tema, quando marcada.
    fn choice(ui: &Ui, p: &Painter, r: Rect, id: impl std::hash::Hash + std::fmt::Debug + Copy, on: bool, title: &str, sub: &str, note: &str) -> Response {
        let t = touch(ui, r, id, title, on);
        let sel = ease(ui.ctx().animate_bool_with_time(Id::unique(("caixa", id)), on, 0.24));
        let b = r.shrink(t.press * 3.0).translate(vec2(0.0, -2.0 * t.hover * (1.0 - t.press)));
        glass(p, b, 20.0, t.hover, sel);
        focus_ring(p, &t, b, 20.0);
        let (ink, dim) = (mix(INK, Color32::WHITE, sel), mix(SOFT, INK, sel));
        let w = b.width() - 40.0;
        let g = fit(p, title, head(if title.len() > 9 { 17.0 } else { 27.0 }), ink, w - 20.0, 2);
        p.galley(b.min + vec2(20.0, 18.0), g, ink);
        label(p, pos2(b.min.x + 20.0, b.max.y - 42.0), Align2::LEFT_CENTER, sub, bold(14.5), ink, w);
        label(p, pos2(b.min.x + 20.0, b.max.y - 22.0), Align2::LEFT_CENTER, note, body(12.5), dim, w);
        if sel > 0.0 {
            let c = b.right_top() + vec2(-24.0, 24.0);
            p.circle_filled(c, 11.0 * sel, Color32::WHITE);
            paint_icon(p, c, Icon::Check, 11.0 * sel, accent(1));
        }
        t.r
    }

    fn qualities(&mut self, ui: &mut Ui) {
        self.heading(ui, tr("Qualidade da transmissão", "Stream quality"), tr("Pode mudar no meio dela", "You can change it while live"));
        self.quality_cards(ui);
        self.quality_custom(ui, false);
        ui.add_space(24.0);
    }

    /// Opção, resolução e quadros por segundo da transmissão ou dos clipes.
    fn knobs(&mut self, clip: bool) -> (&mut usize, &mut usize, &mut u32) {
        if clip {
            (&mut self.clip.preset, &mut self.clip.res, &mut self.clip.fps)
        } else {
            (&mut self.preset, &mut self.custom_res, &mut self.custom_fps)
        }
    }

    fn turned(&mut self, clip: bool) {
        if clip { self.clip_change() } else { self.apply() }
    }

    fn quality_cards(&mut self, ui: &mut Ui) {
        self.grid(ui, 4, 176.0, |_| 142.0, |app, ui, r, p, i| {
            let (preset, res, fps) = (app.preset, app.custom_res, app.custom_fps);
            let (title, q) = match PRESETS.get(i) {
                Some((n, q)) => (*n, *q),
                None => {
                    let (_, width, height) = RESOLUTIONS[res];
                    ("Custom", Quality { width, height, fps })
                }
            };
            let sub = if i == 3 {
                format!("{} · {} fps", RESOLUTIONS[res].0, q.fps)
            } else {
                format!("{} fps", q.fps)
            };
            let up = (q.bitrate() as f32 / 1e6).round();
            let note = msg!("Usa {up} Mbps de upload", "Uses {up} Mbps of upload");
            if Self::choice(ui, p, r, ("qualidade", i), preset == i, title, &sub, note.text()).clicked() {
                app.preset = i;
                app.apply();
            }
        });
    }

    /// Resolução e quadros por segundo, com o "Custom" marcado.
    fn quality_custom(&mut self, ui: &mut Ui, clip: bool) {
        let custom = *self.knobs(clip).0 == 3;
        let open = ease(ui.ctx().animate_bool_with_time(Id::unique(("custom", clip)), custom, 0.25));
        if open > 0.0 {
            let (area, _) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, 156.0 * open), Sense::hover());
            let mut p = ui.painter_at(area);
            p.multiply_opacity(open);
            let r = Rect::from_min_size(area.min + vec2(0.0, 2.0), vec2(area.width(), 146.0));
            p.rect(r, 20.0, shade(13, 14), Stroke::new(1.0, white(0.07)), StrokeKind::Inside);
            let mut x = r.min.x + 18.0;
            for (i, (name, w, h)) in RESOLUTIONS.into_iter().enumerate() {
                let b = Pill { text: name, icon: None, on: *self.knobs(clip).1 == i, h: 38.0, font: 14.0 };
                let (resp, pr) = pill(ui, &p, pos2(x, r.min.y + 18.0), ("res", clip, i), b, true);
                x = pr.max.x + 8.0;
                if resp.on_hover_text(format!("{w} × {h}")).clicked() {
                    *self.knobs(clip).1 = i;
                    self.turned(clip);
                }
            }
            let line = Rect::from_min_max(pos2(r.min.x + 20.0, r.min.y + 78.0), pos2(r.max.x - 20.0, r.max.y - 18.0));
            let fps = *self.knobs(clip).2;
            let scale = [|v: f32| (v - 1.0) / 119.0, |k: f32| (1.0 + k * 119.0).round()];
            let name = tr("Quadros por segundo", "Frames per second");
            let (fps, settled) = Self::slider(ui, &p, line, ("fps", clip), name, fps, 1..=120, scale, |d| d);
            *self.knobs(clip).2 = fps;
            // Arrastando, só aplica ao soltar, para não reiniciar o codificador a cada passo.
            let id = Id::unique(("fps em uso", clip));
            if settled && (clip || self.wanted().is_some()) && ui.ctx().data(|m| m.get_temp::<u32>(id)) != Some(fps) {
                ui.ctx().data_mut(|m| m.insert_temp(id, fps));
                self.turned(clip);
            }
        }
    }

    /// Barra de arrastar com o número ao lado. `scale` = do valor para a posição (0 a 1) e de volta.
    /// Devolve o valor e se a pessoa já soltou.
    #[allow(clippy::too_many_arguments)]
    fn slider(
        ui: &mut Ui,
        p: &Painter,
        r: Rect,
        id: impl std::hash::Hash + std::fmt::Debug,
        name: &str,
        value: u32,
        range: std::ops::RangeInclusive<u32>,
        scale: [fn(f32) -> f32; 2],
        look: impl FnOnce(DragValue) -> DragValue,
    ) -> (u32, bool) {
        let y = r.center().y;
        let (min, max, mut now) = (*range.start(), *range.end(), value);
        p.text(pos2(r.min.x, y), Align2::LEFT_CENTER, name, bold(14.0), INK);
        let field = Rect::from_center_size(pos2(r.max.x - 34.0, y), vec2(68.0, 38.0));
        // Nas linhas estreitas (os volumes), o nome é curto e a barra precisa do espaço.
        let start = if r.width() < 480.0 { 104.0 } else { 172.0 };
        let track = Rect::from_min_max(pos2(r.min.x + start, y - 14.0), pos2(field.min.x - 20.0, y + 14.0));
        let id = Id::unique(("barra", id));
        let resp = ui.interact(track, id, Sense::click_and_drag()).on_hover_cursor(CursorIcon::PointingHand);
        resp.widget_info(|| WidgetInfo::slider(true, value as f64, name));
        if let Some(pos) = resp.interact_pointer_pos() {
            let k = ((pos.x - track.min.x) / track.width()).clamp(0.0, 1.0);
            now = (scale[1](k) as u32).clamp(min, max);
        }
        if resp.has_focus() {
            let step = ui.input(|i| i.num_presses(Key::ArrowRight) as i32 - i.num_presses(Key::ArrowLeft) as i32);
            now = (now as i32 + step).clamp(min as i32, max as i32) as u32;
        }
        let k = ui.ctx().animate_value_with_time(id.with("k"), scale[0](now as f32), 0.08);
        let bar = |a: f32, b: f32| Rect::from_min_max(pos2(a, y - 2.5), pos2(b, y + 2.5));
        let kx = track.min.x + k * track.width();
        p.rect_filled(bar(track.min.x, track.max.x), 2.5, shade(44, 47));
        p.rect_filled(bar(track.min.x, kx), 2.5, accent(0));
        let grow = ui.ctx().animate_bool_with_time(id.with("g"), resp.hovered() || resp.dragged() || resp.has_focus(), 0.12);
        p.circle_filled(pos2(kx, y), 8.0 + 2.0 * grow, Color32::WHITE);
        // Em um espaço só dele: o campo não empurra nem puxa o que vem depois na página.
        let mut own = ui.new_child(UiBuilder::new().max_rect(field).id_salt(id));
        let d = own.put(field, look(DragValue::new(&mut now).range(range).speed(0.3)));
        (now.clamp(min, max), !resp.dragged() && !d.dragged() && !d.has_focus())
    }

    fn devices(&mut self, ui: &mut Ui) {
        self.heading(ui, tr("Quem faz o trabalho", "Who does the work"), tr("Vale para a transmissão e para os clipes", "Used for both the stream and the clips"));
        let gpus = self.gpus.clone();
        self.grid(ui, gpus.len() + 1, 250.0, |_| 142.0, |app, ui, r, p, i| {
            let (dev, title, sub, note) = match gpus.get(i) {
                Some(g) => (
                    Device::Gpu(g.luid),
                    g.name.as_str(),
                    if g.dedicated { tr("GPU dedicada", "Dedicated GPU") } else { tr("GPU integrada", "Integrated GPU") },
                    tr("Mais leve: usa o chip de vídeo da placa", "Lighter: uses the GPU's video chip"),
                ),
                None => (Device::Cpu, tr("Processador", "Processor"), "CPU", tr("Pesa mais. Use se a placa falhar", "Heavier. Use it if the GPU fails")),
            };
            if Self::choice(ui, p, r, ("placa", i), app.device == Some(dev), title, sub, note).clicked() {
                app.device = Some(dev);
                app.apply();
            }
        });
        let p = ui.painter().clone();
        if Self::switch(ui, &p, 0.0, "cursor", self.cursor, tr("Mostrar o cursor do mouse", "Show the mouse cursor"), "") {
            self.cursor = !self.cursor;
            self.apply();
        }
        ui.add_space(24.0);
    }

    /// Linha de vidro com um texto e, se houver, uma explicação curta embaixo.
    fn row(p: &Painter, r: Rect, hover: f32, title: &str, note: &str) {
        glass(p, r, 20.0, hover, 0.0);
        let (x, y) = (r.min.x + 20.0, r.center().y);
        let up = if note.is_empty() { 0.0 } else { 10.0 };
        p.text(pos2(x, y - up), Align2::LEFT_CENTER, title, bold(14.5), INK);
        label(p, pos2(x, y + 10.0), Align2::LEFT_CENTER, note, body(12.5), SOFT, r.width() - 110.0);
    }

    /// Linha com um botão de ligar e desligar. Devolve se foi clicada.
    fn switch(ui: &mut Ui, p: &Painter, dy: f32, id: &str, on: bool, title: &str, note: &str) -> bool {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, 64.0), Sense::hover());
        let r = r.translate(vec2(0.0, dy));
        let t = touch(ui, r, id, title, on);
        Self::row(p, r, t.hover, title, note);
        focus_ring(p, &t, r, 20.0);
        let k = ease(ui.ctx().animate_bool_with_time(Id::unique((id, "ligado")), on, 0.18));
        let sw = Rect::from_center_size(pos2(r.max.x - 44.0, r.center().y), vec2(46.0, 26.0));
        glass(p, sw, 13.0, 0.0, k);
        p.circle_filled(pos2(sw.min.x + 13.0 + 20.0 * k, sw.center().y), 9.5, INK);
        // Quem dá um clique duplo quer ligar, e não ligar e desligar em seguida.
        t.r.clicked() && !t.r.double_clicked() && !t.r.triple_clicked()
    }

    fn settings(&mut self, ui: &mut Ui) {
        self.heading(ui, tr("Configurações", "Settings"), "");
        let cascade = |app: &Self, ui: &Ui, i: usize| {
            let (a, dy) = app.enter(i);
            let mut p = ui.painter().clone();
            p.multiply_opacity(a);
            (p, dy)
        };
        let (p, dy) = cascade(self, ui, 1);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, 64.0), Sense::hover());
        let r = r.translate(vec2(0.0, dy));
        Self::row(&p, r, 0.0, tr("Idioma", "Language"), "");
        self.language_box(ui, &p, pos2(r.max.x - 12.0, r.center().y));

        ui.add_space(10.0);
        let (p, dy) = cascade(self, ui, 2);
        let note = tr("Abre sozinho quando você liga o PC", "Opens by itself when you turn on the PC");
        if Self::switch(ui, &p, dy, "inicio", self.at_boot, tr("Iniciar com o computador", "Start with the computer"), note) {
            if tray::set_at_boot(!self.at_boot) {
                self.at_boot = !self.at_boot;
            } else {
                self.toast = Some((Instant::now(), msg!("O Windows não deixou mudar essa opção.", "Windows did not allow this change.")));
            }
        }

        ui.add_space(10.0);
        let (p, dy) = cascade(self, ui, 3);
        let keep = tray::KEEP.load(Relaxed);
        let note = tr("Fica na setinha da barra de tarefas. Botão direito no ícone para encerrar", "Stays in the taskbar arrow. Right-click the icon to quit");
        if Self::switch(ui, &p, dy, "setinha", keep, tr("Continuar aberto ao fechar", "Keep running when closed"), note) {
            tray::KEEP.store(!keep, Relaxed);
            self.save();
        }

        ui.add_space(10.0);
        let (p, dy) = cascade(self, ui, 4);
        let shown = capture::SHOW_ME.load(Relaxed);
        let note = tr("Dá para transmitir o próprio programa, e ele aparece na tela inteira", "Lets you stream the app itself, and it shows up on the entire screen");
        if Self::switch(ui, &p, dy, "aparecer", shown, tr("Mostrar o BlayLive em Tela e apps", "Show BlayLive in Screen and apps"), note) {
            show_me(!shown);
            self.save();
        }

        ui.add_space(10.0);
        let (p, dy) = cascade(self, ui, 5);
        let show = discord::on();
        let note = tr("No ar, seus amigos veem uma prévia e um botão para assistir", "While live, your friends see a preview and a button to watch");
        if Self::switch(ui, &p, dy, "discord", show, tr("Mostrar a transmissão no perfil do Discord", "Show the stream on your Discord profile"), note) {
            discord::set(!show);
            self.save();
        }
        ui.add_space(24.0);
    }

    /// Janela de vidro com o que mudou, uma vez depois de cada atualização.
    fn news_box(&mut self, ui: &mut Ui, full: Rect, radius: u8, ready: bool) {
        let ctx = ui.ctx().clone();
        let k = ease(ctx.animate_bool_with_time(Id::unique("novidades"), self.news && ready, 0.28));
        if k <= 0.0 {
            return;
        }
        let mut p = ui.painter().clone();
        p.multiply_opacity(k);
        // Escurece o resto e segura os cliques (menos na faixa de mover a janela).
        p.rect_filled(full, radius, black(0.66));
        ui.interact(Rect::from_min_max(full.min + vec2(0.0, 50.0), full.max), Id::unique("novidades-fundo"), Sense::click_and_drag());

        const PAD: f32 = 34.0;
        const TOP: f32 = PAD + 62.0;
        const END: f32 = 12.0 + 46.0 + PAD - 6.0;
        let width = (full.width() - 80.0).min(580.0);
        let list = news::since(self.news_from);
        let many = list.len() > 1;
        // Cada linha: o nome da versão (só quando há mais de uma) ou uma novidade dela.
        let mut rows = Vec::new();
        for r in list {
            let [a, b, c] = r.version;
            if many {
                rows.push((true, p.layout_no_wrap(format!("{a}.{b}.{c}"), head(15.0), INK), 34.0));
            }
            for (pt, en) in r.news {
                let g = fit(&p, tr(pt, en), body(15.5), INK, width - PAD * 2.0 - 40.0, 6);
                let h = g.size().y.max(24.0) + 18.0;
                rows.push((false, g, h));
            }
        }
        let total: f32 = rows.iter().map(|r| r.2).sum::<f32>() + 8.0;
        let height = (TOP + total + END).min(full.height() - 120.0);
        let r = Rect::from_center_size(full.center() + vec2(0.0, (1.0 - k) * 18.0), vec2(width, height));
        p.rect_filled(r, 28.0, shade(20, 22).gamma_multiply(0.82));
        glass(&p, r, 28.0, 0.0, 0.0);

        let v = update::VERSION;
        let x = r.min.x + PAD;
        let what = match (many, self.news_from) {
            (_, Some(news::START)) => msg!("Tudo o que já chegou ao BlayLive até a versão {v}", "Everything added to BlayLive up to version {v}"),
            (true, Some([a, b, c])) => msg!("Tudo o que mudou da {a}.{b}.{c} até a {v}", "Everything that changed from {a}.{b}.{c} to {v}"),
            _ => msg!("Você está na versão {v}", "You are on version {v}"),
        };
        p.text(pos2(x, r.min.y + PAD + 8.0), Align2::LEFT_CENTER, tr("Novidades", "What's new"), head(24.0), INK);
        p.text(pos2(x, r.min.y + PAD + 38.0), Align2::LEFT_CENTER, what.text(), body(14.0), SOFT);

        // Folga à esquerda para a luz em volta das bolinhas não ser cortada.
        let view = Rect::from_min_max(pos2(x - 16.0, r.min.y + TOP), pos2(r.max.x - 12.0, r.max.y - END));
        let mut child = ui.new_child(UiBuilder::new().max_rect(view).id_salt("novidades-lista"));
        child.set_opacity(k);
        ScrollArea::vertical().id_salt("novidades-rolagem").auto_shrink(false).show(&mut child, |ui| {
            let (area, _) = ui.allocate_exact_size(vec2(view.width(), total), Sense::hover());
            let mut y = area.min.y + 4.0;
            for (title, g, h) in rows {
                let line = y;
                y += h;
                if y < view.min.y || line > view.max.y {
                    continue;
                }
                // Some aos poucos ao chegar nas pontas da lista.
                let tall = h - if title { 8.0 } else { 18.0 };
                let shown = (line + tall).min(view.max.y) - line.max(view.min.y);
                let near = (shown / tall).clamp(0.0, 1.0).powi(3);
                let mut p = ui.painter().clone();
                p.multiply_opacity(near);
                if title {
                    let end = x + g.size().x + 14.0;
                    p.hline(end..=r.max.x - PAD, line + 13.0, Stroke::new(1.0, white(0.12)));
                    p.galley(pos2(x, line + 13.0 - g.size().y / 2.0), g, INK);
                    continue;
                }
                let ball = Rect::from_center_size(pos2(x + 13.0, line + 12.0), Vec2::splat(26.0));
                glass(&p, ball, 13.0, 0.0, 1.0);
                paint_icon(&p, ball.center(), Icon::Check, 12.0, Color32::WHITE);
                p.galley(pos2(x + 40.0, line + (h - 18.0 - g.size().y) / 2.0), g, INK);
            }
        });

        let b = Pill { text: tr("Entendi", "Got it"), icon: None, on: true, h: 46.0, font: 15.5 };
        let at = pos2(r.max.x - PAD - pill_width(&p, &b), r.max.y - END + 12.0);
        let (ok, _) = pill(ui, &p, at, "novidades-ok", b, true);
        if self.news && (ok.clicked() || ctx.input(|i| i.key_pressed(Key::Escape))) {
            self.news = false;
            self.news_seen = v.into();
            self.save();
            ctx.request_repaint();
        }
    }

    fn toasts(&mut self, ui: &Ui, full: Rect) {
        self.clip_toast();
        let status = self.session.as_ref().map(|s| s.status());
        if let Some(n) = status.as_ref().and_then(|s| s.notice.clone()) {
            if self.toast.as_ref().is_none_or(|t| t.0 < n.0) && n.0.elapsed() < Duration::from_secs(6) {
                self.toast = Some(n);
            }
        }
        let error = self.error.clone().or_else(|| status.and_then(|s| s.error));
        let (text, age, sticky) = match (&error, &self.toast) {
            (Some(e), _) => (e.clone(), 1.0, true),
            (None, Some((t, s))) => (s.clone(), t.elapsed().as_secs_f32(), false),
            _ => return,
        };
        let life = 5.5;
        if !sticky && age > life {
            self.toast = None;
            return;
        }
        let k = if sticky { 1.0 } else { ease(age / 0.25) * ease((life - age) / 0.3) };
        let layer = LayerId::new(Order::Foreground, Id::unique("aviso"));
        let mut p = ui.ctx().layer_painter(layer);
        p.set_opacity(k);
        let g = fit(&p, text.text(), bold(14.0), BG, 520.0, 3);
        let size = g.size() + vec2(40.0, 24.0);
        let r = Rect::from_center_size(pos2(full.center().x + 120.0, full.max.y - 74.0 - size.y / 2.0 + (1.0 - k) * 16.0), size);
        p.rect_filled(r, 20.0, Color32::WHITE);
        p.galley(r.min + vec2(20.0, 12.0), g, BG);
        let wait = if !sticky && (age < 0.3 || age > life - 0.4) { 16 } else { 200 };
        ui.ctx().request_repaint_after(Duration::from_millis(wait));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O título de uma janela pode ter qualquer letra, em qualquer escala de tela: desenhar nunca falha.
    #[test]
    fn desenha_qualquer_letra() {
        let chars: Vec<char> = (0x20..0x3100u32).chain(0xac00..0xac40).chain(0xff00..0xffff).chain(0x1f300..0x1fb00).filter_map(char::from_u32).collect();
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let ctx = Context::default();
            ctx.set_fonts(fonts());
            let input = RawInput { max_texture_side: Some(8192), ..Default::default() };
            ctx.set_pixels_per_point(scale);
            for _ in 0..2 {
                let mut out = ctx.run_ui(input.clone(), |ui| {
                    for font in [body(13.0), bold(14.5), head(24.0)] {
                        for part in chars.chunks(200) {
                            fit(ui.painter(), &part.iter().collect::<String>(), font.clone(), INK, 400.0, 1);
                            fit(ui.painter(), &part.iter().collect::<String>(), font.clone(), INK, 300.0, 40);
                        }
                    }
                });
                out.textures_delta.clear();
            }
        }
    }
}
