//! Atalho dos clipes: uma tecla ou duas juntas, funcionando por cima de qualquer jogo. O BlayLive
//! só olha se as teclas escolhidas estão apertadas; elas continuam chegando ao jogo.
use std::time::{Duration, Instant};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Security::TOKEN_QUERY;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Códigos do Windows para as teclas; 0 = só uma.
pub type Combo = [u16; 2];

pub const ESC: u16 = 0x1B;
const SHIFT: u16 = 0x10;
const CTRL: u16 = 0x11;
const ALT: u16 = 0x12;

pub fn down(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0 }
}

fn modifier(vk: u16) -> bool {
    matches!(vk, SHIFT | CTRL | ALT)
}

/// Pode fazer parte de um atalho? Ficam de fora o clique comum, a tecla do Windows e as que o
/// Windows repete com outro código (Ctrl esquerdo e direito).
fn usable(vk: u16) -> bool {
    name(vk).is_some()
}

/// Teclas apertadas agora que servem para um atalho.
pub fn held() -> Vec<u16> {
    (5..0xFF).filter(|vk| down(*vk) && usable(*vk)).collect()
}

pub fn name(vk: u16) -> Option<String> {
    use crate::lang::tr;
    let fixed = match vk {
        5 => tr("Mouse 4 (voltar)", "Mouse 4 (back)"),
        6 => tr("Mouse 5 (avançar)", "Mouse 5 (forward)"),
        8 => "Backspace",
        9 => "Tab",
        0x0D => "Enter",
        SHIFT => "Shift",
        CTRL => "Ctrl",
        ALT => "Alt",
        0x13 => "Pause",
        0x14 => "Caps Lock",
        0x20 => tr("Espaço", "Space"),
        0x21 => "Page Up",
        0x22 => "Page Down",
        0x23 => "End",
        0x24 => "Home",
        0x25 => tr("Seta esquerda", "Left arrow"),
        0x26 => tr("Seta para cima", "Up arrow"),
        0x27 => tr("Seta direita", "Right arrow"),
        0x28 => tr("Seta para baixo", "Down arrow"),
        0x2C => "Print Screen",
        0x2D => "Insert",
        0x2E => "Delete",
        0x6A => "Num *",
        0x6B => "Num +",
        0x6D => "Num -",
        0x6E => "Num ,",
        0x6F => "Num /",
        0x91 => "Scroll Lock",
        0x30..=0x39 | 0x41..=0x5A => return Some((vk as u8 as char).to_string()),
        0x60..=0x69 => return Some(format!("Num {}", vk - 0x60)),
        0x70..=0x87 => return Some(format!("F{}", vk - 0x6F)),
        // Pontuação: o sinal depende do teclado.
        0xBA..=0xC1 | 0xDB..=0xDF | 0xE2 => {
            let c = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_CHAR) } & 0xFFFF;
            return char::from_u32(c).filter(|c| !c.is_control() && *c != ' ').map(|c| c.to_uppercase().collect());
        }
        _ => return None,
    };
    Some(fixed.into())
}

/// "Alt + F10", com Ctrl, Alt e Shift sempre na frente.
pub fn label(c: Combo) -> String {
    let names: Vec<String> = c.iter().filter_map(|k| name(*k)).collect();
    names.join(" + ")
}

/// Arruma a ordem e tira o que não serve.
pub fn combo(keys: &[u16]) -> Option<Combo> {
    let mut k: Vec<u16> = keys.iter().copied().filter(|k| *k != 0 && usable(*k)).collect();
    k.dedup();
    k.truncate(2);
    k.sort_by_key(|k| !modifier(*k));
    let first = *k.first()?;
    Some([first, k.get(1).copied().unwrap_or(0)])
}

/// Teclas que a pessoa usa para escrever: sozinhas, disparariam a cada palavra.
pub fn common(c: Combo) -> bool {
    let types = |k: u16| matches!(k, 8 | 9 | 0x0D | 0x20 | 0x30..=0x39 | 0x41..=0x5A | 0xBA..=0xE2) || modifier(k);
    types(c[0]) && c[1] == 0 || c[0] == SHIFT && types(c[1])
}

/// Vigia o atalho. Chamado muitas vezes por segundo, enquanto os clipes estão ligados.
pub struct Watch {
    combo: Combo,
    was: bool,
    checked: Instant,
    /// Registrado no Windows, porque a janela da frente não deixa ver o teclado.
    registered: bool,
}

const ID: i32 = 0xB1A;

impl Watch {
    pub fn new() -> Self {
        Self { combo: [0; 2], was: true, checked: Instant::now(), registered: false }
    }

    /// `true` uma vez a cada aperto.
    pub fn pressed(&mut self, combo: Combo) -> bool {
        if combo != self.combo {
            // Trocou: só vale depois de soltar as teclas.
            self.release();
            (self.combo, self.was) = (combo, true);
        }
        let now = combo[0] != 0 && combo.iter().all(|k| *k == 0 || down(*k));
        let hit = now && !self.was;
        self.was = now;
        if self.checked.elapsed() > Duration::from_millis(400) {
            self.checked = Instant::now();
            // Um jogo aberto como administrador esconde o teclado dos outros programas. Só
            // enquanto ele está na frente, pede ao Windows para avisar.
            match (hidden(), self.registered) {
                (true, false) => self.register(),
                (false, true) => self.release(),
                _ => {}
            }
        }
        hit || self.registered && told()
    }

    fn register(&mut self) {
        let [a, b] = self.combo;
        let mods = |k| match k {
            SHIFT => MOD_SHIFT,
            CTRL => MOD_CONTROL,
            _ => MOD_ALT,
        };
        let (mods, key) = match (modifier(a), b) {
            (false, 0) => (HOT_KEY_MODIFIERS(0), a),
            (true, k) if k != 0 && !modifier(k) => (mods(a), k),
            _ => return,
        };
        self.registered = unsafe { RegisterHotKey(None, ID, mods | MOD_NOREPEAT, key as u32).is_ok() };
    }

    fn release(&mut self) {
        if std::mem::take(&mut self.registered) {
            unsafe {
                let _ = UnregisterHotKey(None, ID);
            }
            told();
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.release();
    }
}

fn told() -> bool {
    let (mut m, mut hit) = (MSG::default(), false);
    while unsafe { PeekMessageW(&mut m, None, WM_HOTKEY, WM_HOTKEY, PM_REMOVE).as_bool() } {
        hit = true;
    }
    hit
}

/// A janela da frente é de um programa aberto como administrador (e o BlayLive não)?
fn hidden() -> bool {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut token = Default::default();
        let r = OpenProcessToken(p, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(p);
        if r.is_ok() {
            let _ = CloseHandle(token);
        }
        r.is_err()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atalho_de_uma_ou_duas_teclas() {
        assert_eq!(combo(&[0x77]), Some([0x77, 0]));
        assert_eq!(label([0x77, 0]), "F8");
        // Ctrl, Alt e Shift ficam na frente, seja qual for a ordem.
        assert_eq!(combo(&[0x79, ALT]), Some([ALT, 0x79]));
        assert_eq!(label([ALT, 0x79]), "Alt + F10");
        assert_eq!(combo(&[0x47, 0x48, 0x49]), Some([0x47, 0x48]));
        // Clique comum, tecla do Windows e Esc não servem.
        assert_eq!(combo(&[1, 0x5B, ESC, 0]), None);
        assert!(common([0x41, 0]) && common([CTRL, 0]) && common([SHIFT, 0x41]));
        assert!(!common([0x77, 0]) && !common([ALT, 0x43]) && !common([5, 0]));
    }
}
