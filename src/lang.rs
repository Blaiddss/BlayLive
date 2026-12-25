//! Idioma da interface: português ou inglês, trocado na hora.
use std::cell::Cell;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static ENGLISH: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Enquanto uma mensagem é montada nas duas línguas, vale esta.
    static FORCED: Cell<Option<bool>> = const { Cell::new(None) };
}

pub fn english() -> bool {
    FORCED.get().unwrap_or_else(|| ENGLISH.load(Relaxed))
}

pub fn set(english: bool) {
    ENGLISH.store(english, Relaxed);
}

/// Primeira abertura: português se o Windows estiver em português; senão, inglês.
pub fn from_windows() {
    let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    set(id & 0x3ff != 0x16);
}

/// Texto fixo da tela, no idioma de agora.
pub fn tr<'a>(pt: &'a str, en: &'a str) -> &'a str {
    if english() { en } else { pt }
}

/// Aviso que fica guardado: tem as duas versões, para mudar junto com o idioma.
#[derive(Clone, Default, PartialEq)]
pub struct Msg {
    pt: String,
    en: String,
}

impl Msg {
    pub fn both(pt: impl FnOnce() -> String, en: impl FnOnce() -> String) -> Self {
        let before = FORCED.replace(Some(false));
        let pt = pt();
        FORCED.set(Some(true));
        let en = en();
        FORCED.set(before);
        Self { pt, en }
    }

    pub fn text(&self) -> &str {
        tr(&self.pt, &self.en)
    }
}

impl fmt::Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.text())
    }
}

impl fmt::Debug for Msg {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Debug::fmt(self.text(), f)
    }
}

/// Texto técnico (erro do Windows ou da rede), igual nos dois idiomas.
impl From<String> for Msg {
    fn from(s: String) -> Self {
        Self { pt: s.clone(), en: s }
    }
}

/// `msg!("Falhou: {e}", "Failed: {e}")`; `e` também pode ser um `Msg`.
#[macro_export]
macro_rules! msg {
    ($pt:literal, $en:literal) => {
        $crate::lang::Msg::both(|| format!($pt), || format!($en))
    };
}

#[cfg(test)]
mod tests {
    #[test]
    fn aviso_guardado_muda_com_o_idioma() {
        let why = msg!("sem internet", "no internet");
        let m = msg!("Falhou: {why}", "Failed: {why}");
        super::set(false);
        assert_eq!((m.text(), super::tr("Sim", "Yes")), ("Falhou: sem internet", "Sim"));
        super::set(true);
        assert_eq!((m.to_string().as_str(), super::tr("Sim", "Yes")), ("Failed: no internet", "Yes"));
        super::set(false);
    }
}
