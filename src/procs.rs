//! Árvore de processos e as regras de "de quem é o som".
use std::collections::HashMap;
use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;

/// Programa do Discord (todas as versões) e clientes alternativos conhecidos.
/// O Discord aberto no navegador não entra aqui: o som do navegador sai normalmente.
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
    HELPER,
];

/// Serviço do Discord que nunca toca som e fica fora da árvore dele.
const HELPER: &str = "discordsystemhelper.exe";

/// Peças do Windows que tocam o som em nome de quem as abriu.
const PART_OF: &[&str] = &["msedgewebview2.exe", "update.exe"];

pub fn is_discord(name: &str) -> bool {
    DISCORD.contains(&name.to_ascii_lowercase().as_str())
}

#[derive(Clone, Default)]
pub struct Tree(pub HashMap<u32, (u32, String)>);

/// Momento em que o processo nasceu.
fn born(pid: u32) -> Option<u64> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut c, mut e, mut k, mut u) = <(FILETIME, FILETIME, FILETIME, FILETIME)>::default();
        let r = GetProcessTimes(p, &mut c, &mut e, &mut k, &mut u);
        let _ = CloseHandle(p);
        r.ok()?;
        Some((c.dwHighDateTime as u64) << 32 | c.dwLowDateTime as u64)
    }
}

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
        let mut tree = Self(map);
        // O Windows reaproveita números de processo: um "pai" mais novo que o filho não é pai.
        let fake: Vec<u32> = tree
            .0
            .iter()
            .filter(|(_, (parent, name))| is_discord(tree.name(*parent)) && !is_discord(name))
            .filter(|(pid, (parent, _))| matches!((born(**pid), born(*parent)), (Some(c), Some(p)) if p > c))
            .map(|(pid, _)| *pid)
            .collect();
        for pid in fake {
            tree.0.get_mut(&pid).unwrap().0 = 0;
        }
        tree
    }

    fn name(&self, pid: u32) -> &str {
        self.0.get(&pid).map_or("", |p| p.1.as_str())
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

    /// O som deste processo é do Discord? Um jogo ou navegador que o Discord abriu não é.
    fn is_discord_sound(&self, pid: u32) -> bool {
        for p in self.lineage(pid) {
            let name = self.name(p);
            if is_discord(name) {
                return true;
            }
            if !PART_OF.contains(&name.to_ascii_lowercase().as_str()) {
                return false;
            }
        }
        false
    }

    /// Processos do Discord que podem tocar som.
    fn discords(&self) -> impl Iterator<Item = u32> + '_ {
        self.0
            .iter()
            .filter(|(_, (_, name))| is_discord(name) && !name.eq_ignore_ascii_case(HELPER))
            .map(|(pid, _)| *pid)
    }

    fn discord_roots(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self
            .discords()
            .filter(|pid| !self.lineage(*pid)[1..].iter().any(|p| is_discord(self.name(*p))))
            .collect();
        v.sort_unstable();
        v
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
/// `exclude` = este Windows sabe gravar "tudo menos um programa".
///
/// Garantia: nenhum `Tap` devolvido inclui um processo do programa Discord.
pub fn plan(tree: &Tree, app: Option<u32>, sessions: &[u32], me: u32, exclude: bool) -> Vec<Tap> {
    let above_discord = |pid: u32| tree.discords().any(|d| tree.lineage(d).contains(&pid));

    // Junta os processos com som, um a um, pulando o Discord e quem é "pai" dele.
    let one_by_one = |keep: &dyn Fn(u32) -> bool| -> Vec<Tap> {
        let ok: Vec<u32> = sessions
            .iter()
            .copied()
            .filter(|p| *p != 0 && *p != me && keep(*p) && !tree.is_discord_sound(*p) && !above_discord(*p))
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
            if !tree.0.contains_key(&pid) || tree.is_discord_sound(pid) {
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
        None if !exclude => one_by_one(&|_| true),
        None => match tree.discord_roots().as_slice() {
            [] => vec![Tap::AllExcept(me)],
            [one] => {
                // Excluir o Discord também tira o que ele abriu (um jogo, o navegador de um
                // link clicado). Esses programas voltam, um a um.
                let mut v = vec![Tap::AllExcept(*one)];
                v.extend(one_by_one(&|p| tree.lineage(p).contains(one)));
                v
            }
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
        Tree(list.iter().map(|(p, pp, n)| (*p, (*pp, n.to_string()))).collect())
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
    fn pc_inteiro_tira_so_o_programa_discord() {
        let p = plan(&tree(&base()), None, &[21, 31, 41], 99, true);
        assert_eq!(p, vec![Tap::AllExcept(20)]);
    }

    #[test]
    fn sem_discord_grava_tudo() {
        let mut b = base();
        b.retain(|x| x.2 != "Discord.exe");
        assert_eq!(plan(&tree(&b), None, &[], 99, true), vec![Tap::AllExcept(99)]);
    }

    #[test]
    fn servico_do_discord_nao_conta_como_segundo_discord() {
        let mut b = base();
        b.push((60, 5, "DiscordSystemHelper.exe"));
        assert_eq!(plan(&tree(&b), None, &[21, 31], 99, true), vec![Tap::AllExcept(20)]);
    }

    #[test]
    fn programa_aberto_pelo_discord_continua_com_som() {
        let mut b = base();
        b.extend([(70, 21, "firefox.exe"), (71, 70, "firefox.exe"), (80, 20, "valorant.exe")]);
        let t = tree(&b);
        let p = plan(&t, None, &[21, 71, 80, 31], 99, true);
        assert_eq!(p, vec![Tap::AllExcept(20), Tap::Only(71), Tap::Only(80)]);
        assert_eq!(plan(&t, Some(71), &[], 99, true), vec![Tap::Only(70)]);
    }

    #[test]
    fn discord_feito_com_webview_fica_mudo() {
        let t = tree(&[(10, 0, "explorer.exe"), (20, 10, "Dorion.exe"), (22, 20, "msedgewebview2.exe"), (23, 22, "msedgewebview2.exe")]);
        assert_eq!(plan(&t, None, &[23], 99, true), vec![Tap::AllExcept(20)]);
        assert!(plan(&t, Some(23), &[23], 99, true).is_empty());
    }

    #[test]
    fn dois_discords_grava_um_por_um() {
        let mut b = base();
        b.push((50, 10, "DiscordCanary.exe"));
        let p = plan(&tree(&b), None, &[21, 50, 31, 41, 10, 0, 99], 99, true);
        assert_eq!(p, vec![Tap::Only(31), Tap::Only(41)]);
    }

    #[test]
    fn aplicativo_so_o_proprio_som() {
        assert_eq!(plan(&tree(&base()), Some(41), &[], 99, true), vec![Tap::Only(41)]);
        assert_eq!(plan(&tree(&base()), Some(31), &[], 99, true), vec![Tap::Only(30)]);
    }

    #[test]
    fn discord_nunca_tem_som() {
        assert!(plan(&tree(&base()), Some(20), &[21], 99, true).is_empty());
        assert!(plan(&tree(&base()), Some(21), &[21], 99, true).is_empty());
    }

    #[test]
    fn explorador_nao_vaza_o_resto_do_pc() {
        assert!(plan(&tree(&base()), Some(10), &[21, 31], 99, true).is_empty());
    }

    #[test]
    fn programa_que_abriu_o_discord() {
        let mut b = base();
        b.retain(|x| x.0 != 20);
        b.push((20, 40, "Discord.exe"));
        let p = plan(&tree(&b), Some(40), &[21, 41, 40, 31], 99, true);
        assert_eq!(p, vec![Tap::Only(41)]);
    }
}
