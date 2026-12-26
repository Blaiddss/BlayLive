//! O que mudou nesta versão em relação à anterior, mostrado uma vez logo depois de atualizar.
//! Trocar a cada versão: o teste abaixo não deixa publicar com o texto da versão passada.

#[cfg(test)]
const FOR: &str = "1.4.6";

/// Cada novidade em português e em inglês.
pub const NEWS: &[(&str, &str)] = &[
    (
        "Corrigido: a memória da placa de vídeo enchia aos poucos e podia fechar o programa no meio da transmissão.",
        "Fixed: the graphics card memory slowly filled up and could close the app in the middle of a stream.",
    ),
    (
        "Se a captura, o som ou a janela falhar, o BlayLive recomeça essa parte sozinho e o link continua o mesmo.",
        "If the capture, the sound or the window fails, BlayLive restarts that part by itself and the link stays the same.",
    ),
    (
        "Novo: ao atualizar, esta janela conta o que mudou.",
        "New: after an update, this window tells you what changed.",
    ),
];

#[cfg(test)]
mod tests {
    #[test]
    fn novidades_sao_desta_versao() {
        assert_eq!(super::FOR, crate::update::VERSION, "atualize src/news.rs");
        assert!(super::NEWS.iter().all(|(pt, en)| !pt.is_empty() && !en.is_empty()));
    }
}
