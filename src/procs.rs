//! Árvore de processos e as regras de "de quem é o som".
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::*;

/// Discord oficial (todas as versões) e clientes alternativos conhecidos.
const DISCORD: &[&str] = &[
    "discord.exe",
    "discordptb.exe",
    "discordcanary.exe",
    "discorddevelopment.exe",
    "vesktop.exe",
    "equibop.exe",
    "webcord.exe",
    "legcord.exe",
    "armcord.exe",
    "dorion.exe",
    "discordsystemhelper.exe",
];

pub fn is_discord(name: &str) -> bool {
    DISCORD.contains(&name.to_ascii_lowercase().as_str())
}

const BROWSERS: &[&str] = &[
    "brave.exe", "chrome.exe", "msedge.exe", "firefox.exe", "opera.exe", "opera_gx.exe",
    "vivaldi.exe", "chromium.exe", "arc.exe", "zen.exe", "librewolf.exe", "thorium.exe",
];

/// Navegadores em que o Discord foi visto aberto. Trocar de aba esconde o título, mas a
/// chamada continua tocando; por isso a marca vale até o navegador fechar.
static WEB: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// "(3) Discord | @fulano - Brave", "• Discord | #geral | Servidor - Google Chrome"...
fn is_discord_page(title: &str) -> bool {
    let t = title.trim_start_matches(|c: char| c == '(' || c == ')' || c == '•' || c == '+' || c.is_ascii_digit() || c.is_whitespace());
    t.starts_with("Discord | ") || t.starts_with("Discord - ") || t.starts_with("Discord — ") || t == "Discord"
}

/// Este navegador está com o Discord aberto?
pub fn has_discord_tab(pid: u32) -> bool {
    WEB.lock().unwrap().contains(&pid)
}

/// Chamado para cada janela listada.
pub fn note_window(exe: &str, title: &str, pid: u32) {
    if BROWSERS.contains(&exe.to_ascii_lowercase().as_str()) && is_discord_page(title) {
        let mut w = WEB.lock().unwrap();
        if !w.contains(&pid) {
            w.push(pid);
        }
    }
}

#[derive(Clone, Default)]
pub struct Tree(pub HashMap<u32, (u32, String)>, pub HashSet<u32>);

impl Tree {
    pub fn snapshot() -> Self {
        let mut map = HashMap::new();
        unsafe {
            if let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
                let mut e = PROCESSENTRY32W {
                    dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                    ..Default::default()
                };
                let mut ok = Process32FirstW(s, &mut e).is_ok();
                while ok {
                    let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
                    let name = String::from_utf16_lossy(&e.szExeFile[..n]);
                    map.insert(e.th32ProcessID, (e.th32ParentProcessID, name));
                    ok = Process32NextW(s, &mut e).is_ok();
                }
                let _ = CloseHandle(s);
            }
        }
        let mut tree = Self(map, HashSet::new());
        let mut web = WEB.lock().unwrap();
        web.retain(|p| BROWSERS.contains(&tree.name(*p).to_ascii_lowercase().as_str()));
        tree.1 = web.iter().map(|p| tree.app_root(*p)).collect();
        tree
    }

    fn name(&self, pid: u32) -> &str {
        self.0.get(&pid).map_or("", |p| p.1.as_str())
    }

    /// Programa do Discord ou navegador com o Discord aberto.
    fn blocked(&self, pid: u32) -> bool {
        self.1.contains(&pid) || is_discord(self.name(pid))
    }

    /// O próprio processo e todos os pais dele.
    fn lineage(&self, pid: u32) -> Vec<u32> {
        let mut out = vec![pid];
        let mut cur = pid;
        while let Some((parent, _)) = self.0.get(&cur) {
            if *parent == 0 || out.contains(parent) || !self.0.contains_key(parent) {
                break;
            }
            out.push(*parent);
            cur = *parent;
        }
        out
    }

    /// Processo principal do programa (o mais alto com o mesmo executável).
    fn app_root(&self, pid: u32) -> u32 {
        let name = self.name(pid).to_ascii_lowercase();
        let mut root = pid;
        for p in self.lineage(pid) {
            if self.name(p).to_ascii_lowercase() != name {
                break;
            }
            root = p;
        }
        root
    }

    fn discord_roots(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self
            .0
            .iter()
            .filter(|(pid, (parent, _))| self.blocked(**pid) && !self.blocked(*parent))
            .map(|(pid, _)| *pid)
            .collect();
        v.sort_unstable();
        v
    }

    pub fn touches_discord(&self, pid: u32) -> bool {
        self.lineage(pid).iter().any(|p| self.blocked(*p))
    }
}

pub fn name_of(pid: u32) -> Option<String> {
    Tree::snapshot().0.remove(&pid).map(|p| p.1)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Tap {
    /// Só o som deste processo e dos filhos dele.
    Only(u32),
    /// O som do PC inteiro, menos o deste processo e dos filhos dele.
    AllExcept(u32),
}

/// Decide o que gravar. `app` = PID do aplicativo, ou `None` para o PC inteiro.
/// `sessions` = processos que têm áudio aberto agora. `me` = o BlayLive.
///
/// Garantia: nenhum `Tap` devolvido inclui um processo do Discord.
pub fn plan(tree: &Tree, app: Option<u32>, sessions: &[u32], me: u32) -> Vec<Tap> {
    let roots = tree.discord_roots();
    let inside_discord = |pid: u32| tree.touches_discord(pid);
    let above_discord = |pid: u32| roots.iter().any(|r| tree.lineage(*r).contains(&pid));

    // Junta os processos com som, um a um, pulando o Discord e quem é "pai" dele.
    let one_by_one = |keep: &dyn Fn(u32) -> bool| -> Vec<Tap> {
        let ok: Vec<u32> = sessions
            .iter()
            .copied()
            .filter(|p| {
                *p != 0 && *p != me && keep(*p) && !inside_discord(*p) && !above_discord(*p)
            })
            .collect();
        let mut v: Vec<Tap> = ok
            .iter()
            .filter(|p| !tree.lineage(**p)[1..].iter().any(|a| ok.contains(a)))
            .map(|p| Tap::Only(*p))
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    };

    match app {
        Some(pid) => {
            // Um processo já encerrado (ou desconhecido) não tem som para gravar.
            if !tree.0.contains_key(&pid) || inside_discord(pid) {
                return vec![];
            }
            let root = tree.app_root(pid);
            // O Explorador é "pai" de quase tudo que o usuário abre: gravar a árvore dele
            // seria gravar o PC inteiro.
            if tree.name(root).eq_ignore_ascii_case("explorer.exe") {
                return vec![];
            }
            if above_discord(root) {
                return one_by_one(&|p| tree.lineage(p).contains(&root));
            }
            vec![Tap::Only(root)]
        }
        None => match roots.as_slice() {
            [] => vec![Tap::AllExcept(me)],
            [one] => vec![Tap::AllExcept(*one)],
            // O Windows só deixa excluir uma árvore por vez; com dois Discords abertos,
            // grava cada programa separadamente.
            _ => one_by_one(&|_| true),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(list: &[(u32, u32, &str)]) -> Tree {
        Tree(
            list.iter()
                .map(|(p, pp, n)| (*p, (*pp, n.to_string())))
                .collect(),
            HashSet::new(),
        )
    }

    fn base() -> Vec<(u32, u32, &'static str)> {
        vec![
            (10, 0, "explorer.exe"),
            (20, 10, "Discord.exe"),
            (21, 20, "Discord.exe"),
            (30, 10, "brave.exe"),
            (31, 30, "brave.exe"),
            (40, 10, "steam.exe"),
            (41, 40, "jogo.exe"),
            (99, 10, "BlayLive.exe"),
        ]
    }

    #[test]
    fn pc_inteiro_exclui_a_raiz_do_discord() {
        let p = plan(&tree(&base()), None, &[21, 31], 99);
        assert_eq!(p, vec![Tap::AllExcept(20)]);
    }

    #[test]
    fn sem_discord_grava_tudo() {
        let mut b = base();
        b.retain(|x| x.2 != "Discord.exe");
        assert_eq!(plan(&tree(&b), None, &[], 99), vec![Tap::AllExcept(99)]);
    }

    #[test]
    fn dois_discords_grava_um_por_um() {
        let mut b = base();
        b.push((50, 10, "DiscordCanary.exe"));
        let p = plan(&tree(&b), None, &[21, 50, 31, 41, 10, 0, 99], 99);
        assert_eq!(p, vec![Tap::Only(31), Tap::Only(41)]);
    }

    #[test]
    fn aplicativo_so_o_proprio_som() {
        assert_eq!(plan(&tree(&base()), Some(41), &[], 99), vec![Tap::Only(41)]);
        assert_eq!(plan(&tree(&base()), Some(31), &[], 99), vec![Tap::Only(30)]);
    }

    #[test]
    fn discord_nunca_tem_som() {
        assert!(plan(&tree(&base()), Some(20), &[21], 99).is_empty());
        assert!(plan(&tree(&base()), Some(21), &[21], 99).is_empty());
    }

    #[test]
    fn explorador_nao_vaza_o_resto_do_pc() {
        assert!(plan(&tree(&base()), Some(10), &[21, 31], 99).is_empty());
    }

    #[test]
    fn programa_que_abriu_o_discord() {
        let mut b = base();
        b.retain(|x| x.0 != 20);
        b.push((20, 40, "Discord.exe"));
        let p = plan(&tree(&b), Some(40), &[21, 41, 40, 31], 99);
        assert_eq!(p, vec![Tap::Only(41)]);
    }

    #[test]
    fn discord_no_navegador_tambem_fica_mudo() {
        let mut t = tree(&base());
        t.1.insert(30);
        // Brave e Discord bloqueados ao mesmo tempo: grava só o jogo.
        assert_eq!(plan(&t, None, &[21, 31, 41], 99), vec![Tap::Only(41)]);
        assert!(plan(&t, Some(30), &[31], 99).is_empty());
        t.0.retain(|_, p| p.1 != "Discord.exe");
        assert_eq!(plan(&t, None, &[31, 41], 99), vec![Tap::AllExcept(30)]);
    }

    #[test]
    fn reconhece_a_pagina_do_discord() {
        assert!(is_discord_page("Discord | @Fulano - Brave"));
        assert!(is_discord_page("(12) Discord | #geral | Servidor - Google Chrome"));
        assert!(is_discord_page("• Discord - Brave"));
        assert!(!is_discord_page("Como usar o Discord - YouTube - Brave"));
        assert!(!is_discord_page("Netflix - Brave"));
    }
}