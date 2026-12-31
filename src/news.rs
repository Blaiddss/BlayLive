//! O que mudou em cada versão, mostrado uma vez logo depois de atualizar: quem pulou várias vê
//! tudo o que perdeu. A cada versão nova, acrescentar no começo (o teste abaixo cobra).

pub type Version = [u32; 3];

/// Ponto de partida de quem usa o programa pela primeira vez: vê a lista inteira.
pub const START: Version = [0, 0, 0];

/// Uma versão e as novidades dela, em português e em inglês.
pub struct Release {
    pub version: Version,
    pub news: &'static [(&'static str, &'static str)],
}

/// Da mais nova para a mais antiga. O botão de atualizar existe desde a 1.1.0.
const ALL: &[Release] = &[
    Release {
        version: [3, 0, 0],
        news: &[
            (
                "Quase sem atraso: com internet boa, quem assiste vê menos de 1 segundo depois. Antes eram uns 2 segundos.",
                "Almost no delay: with good internet, viewers see things less than 1 second later. It used to be about 2 seconds.",
            ),
            (
                "A folga contra travamentos agora se ajusta à internet de cada um: cresce se ela falha e diminui quando melhora.",
                "The margin against freezing now adapts to each viewer's internet: it grows when it fails and shrinks when it improves.",
            ),
            (
                "Muito mais gente pode transmitir no mesmo dia: o vídeo quase não gasta mais o limite do servidor.",
                "Many more people can stream on the same day: video barely uses the server's daily limit anymore.",
            ),
            (
                "Se o caminho novo não funcionar na rede de alguém, o vídeo passa sozinho para o antigo.",
                "If the new route does not work on someone's network, the video switches to the old one by itself.",
            ),
        ],
    },
    Release {
        version: [2, 0, 1],
        news: &[
            (
                "Corrigido: a transmissão congelava depois de um tempo, e a imagem e o som travavam ou pulavam.",
                "Fixed: the stream froze after a while, and picture and sound stuttered or skipped.",
            ),
            (
                "Quem assiste agora vê uns 2 segundos depois. É essa folga que segura as falhas da internet.",
                "Viewers now see things about 2 seconds later. That margin is what absorbs internet hiccups.",
            ),
            (
                "Se a sua internet não aguentar, o vídeo fica mais leve sozinho em vez de travar.",
                "If your internet cannot keep up, the video gets lighter by itself instead of freezing.",
            ),
            (
                "A aba Clipar foi para baixo, separada da transmissão, e o aviso de servidores saiu.",
                "The Clip tab moved to the bottom, apart from the stream, and the servers badge is gone.",
            ),
        ],
    },
    Release {
        version: [2, 0, 0],
        news: &[
            (
                "O link abre na hora. Acabou a espera: quem clica já vê a tela.",
                "The link opens right away. No more waiting: whoever clicks sees the screen.",
            ),
            (
                "Transmitir ficou mais leve: o seu upload é o mesmo com 1 ou com 10 pessoas assistindo.",
                "Streaming got lighter: your upload is the same with 1 or 10 people watching.",
            ),
            (
                "Na transmissão, um aviso mostra se os servidores estão disponíveis.",
                "In the stream area, a badge shows whether the servers are available.",
            ),
            (
                "Mostrar a transmissão no perfil do Discord agora vem ligado. Quem vê o seu perfil pode ver a prévia e assistir. Para desligar, vá em Configurações.",
                "Showing the stream on your Discord profile is now on by default. Whoever sees your profile can see the preview and watch. To turn it off, go to Settings.",
            ),
        ],
    },
    Release {
        version: [1, 9, 2],
        news: &[(
            "O BlayLive na setinha já vai preparando o link antes de você transmitir. Em Configurações, ligue Iniciar com o computador e Continuar aberto ao fechar.",
            "BlayLive in the taskbar arrow now prepares the link before you stream. In Settings, turn on Start with the computer and Keep running when closed.",
        )],
    },
    Release {
        version: [1, 9, 1],
        news: &[
            (
                "Corrigido: o link voltou a aparecer. Ele não aparecia porque o serviço que cria os endereços está demorando.",
                "Fixed: the link shows up again. It was missing because the service that creates the addresses is slow.",
            ),
            (
                "Agora você recebe o link na hora. Quem abrir antes de ele ficar pronto espera em uma página que entra sozinha.",
                "You now get the link right away. Whoever opens it before it is ready waits on a page that joins by itself.",
            ),
        ],
    },
    Release {
        version: [1, 9, 0],
        news: &[
            (
                "Nos clipes, agora dá para gravar a sua voz: escolha o microfone na aba Clipar. Vem desligado.",
                "Clips can now record your voice: pick the microphone in the Clip tab. Off by default.",
            ),
            (
                "Escolha também de qual alto-falante ou fone gravar o som, e ajuste o volume do PC e o do microfone, cada um no seu.",
                "Also pick which speaker or headphones to record, and set the PC volume and the microphone volume separately.",
            ),
            (
                "A aba Clipar ficou mais simples: atalho, qualidade, pasta e avisos agora ficam em Mais opções.",
                "The Clip tab is simpler: shortcut, quality, folder and alerts are now under More options.",
            ),
            (
                "Isso vale só para os clipes. Na transmissão pelo link, o som continua como antes, sem microfone.",
                "This is only for clips. In the stream link, the sound stays as before, with no microphone.",
            ),
        ],
    },
    Release {
        version: [1, 8, 1],
        news: &[(
            "Novo em Configurações: mostrar a transmissão no perfil do Discord, com uma prévia e um botão para assistir. Vem desligado.",
            "New in Settings: show the stream on your Discord profile, with a preview and a button to watch. Off by default.",
        )],
    },
    Release {
        version: [1, 8, 0],
        news: &[
            (
                "Nova aba Clipar: aconteceu algo legal? Aperte o atalho e os últimos segundos viram um vídeo no seu PC.",
                "New Clip tab: something cool happened? Press the shortcut and the last seconds become a video on your PC.",
            ),
            (
                "Escolha a tela inteira ou uma janela, a duração (30 segundos, 1 minuto, 5 minutos ou a sua), a qualidade, a pasta e um atalho de uma ou duas teclas.",
                "Pick the entire screen or one window, the length (30 seconds, 1 minute, 5 minutes or your own), the quality, the folder and a shortcut of one or two keys.",
            ),
            (
                "Dá para clipar e transmitir ao mesmo tempo. O menu agora separa o que é da transmissão e o que é dos clipes.",
                "You can clip and stream at the same time. The menu now separates what belongs to the stream and to the clips.",
            ),
            (
                "Nos clipes, o som do Discord vai junto. Na transmissão pelo link, o programa do Discord continua de fora.",
                "Clips include Discord sound. In the stream link, the Discord app still stays out.",
            ),
            (
                "Correção do som: alguns aplicativos podiam sair mudos, e alguns Discords alternativos podiam ser ouvidos na transmissão.",
                "Sound fix: some apps could come out muted, and some alternative Discord apps could be heard in the stream.",
            ),
        ],
    },
    Release {
        version: [1, 7, 0],
        news: &[
            (
                "Nova aba Configurações, logo abaixo de Desempenho. A troca de idioma agora fica nela.",
                "New Settings tab, right below Performance. The language switch now lives there.",
            ),
            (
                "O BlayLive pode iniciar com o computador e continuar aberto na setinha da barra de tarefas ao fechar.",
                "BlayLive can start with the computer and keep running in the taskbar arrow when closed.",
            ),
            (
                "Dá para mostrar o próprio BlayLive em Tela e apps, para transmitir ele também.",
                "You can show BlayLive itself in Screen and apps, to stream it too.",
            ),
        ],
    },
    Release {
        version: [1, 6, 1],
        news: &[(
            "Transmitir de uma tela com HDR não deixa mais a imagem estourada: as cores são convertidas para o normal.",
            "Streaming from an HDR screen no longer blows out the picture: colors are converted to the normal range.",
        )],
    },
    Release {
        version: [1, 6, 0],
        news: &[
            (
                "O BlayLive agora funciona no Windows 10 (versão 2004 ou mais nova), com tudo o que tem no Windows 11.",
                "BlayLive now runs on Windows 10 (version 2004 or newer), with everything it has on Windows 11.",
            ),
            (
                "No Windows 10, transmitir não deixa a borda amarela do Windows em volta da tela ou do aplicativo.",
                "On Windows 10, streaming does not leave the yellow Windows border around the screen or the app.",
            ),
        ],
    },
    Release {
        version: [1, 5, 0],
        news: &[
            (
                "Transmitir usa menos a placa de vídeo: imagem repetida não é mais processada. Com um vídeo ou jogo de 30 quadros na tela, o trabalho cai para cerca da metade.",
                "Streaming uses less of the graphics card: repeated images are no longer processed. With a 30 fps video or game on screen, the work drops to about half.",
            ),
            (
                "A internet que ia para as imagens repetidas agora vai para as de verdade, que ficam mais nítidas.",
                "The bandwidth spent on repeated images now goes to the real ones, which look sharper.",
            ),
            (
                "Sem ninguém assistindo, a captura da tela descansa e volta sozinha quando alguém entra.",
                "With nobody watching, the screen capture rests and comes back by itself when someone joins.",
            ),
        ],
    },
    Release {
        version: [1, 4, 8],
        news: &[
            (
                "Quem assiste pode aumentar o volume até 300%, só para si. O normal continua sendo 100%.",
                "Viewers can turn the volume up to 300%, just for themselves. The normal level is still 100%.",
            ),
            (
                "No celular, o player agora também tem controle de volume.",
                "On phones, the player now has a volume control too.",
            ),
        ],
    },
    Release {
        version: [1, 4, 7],
        news: &[(
            "Quem pula várias versões agora vê aqui tudo o que mudou desde a que tinha.",
            "If you skip several versions, you now see here everything that changed since the one you had.",
        )],
    },
    Release {
        version: [1, 4, 6],
        news: &[
            (
                "Corrigido: a memória da placa de vídeo enchia aos poucos e podia fechar o programa no meio da transmissão.",
                "Fixed: the graphics card memory slowly filled up and could close the app in the middle of a stream.",
            ),
            (
                "Se a captura, o som ou a janela falhar, o BlayLive recomeça essa parte sozinho e o link continua o mesmo.",
                "If the capture, the sound or the window fails, BlayLive restarts that part by itself and the link stays the same.",
            ),
            ("Depois de atualizar, esta janela conta o que mudou.", "After an update, this window tells you what changed."),
        ],
    },
    Release {
        version: [1, 4, 5],
        news: &[(
            "A tela do celular de quem assiste fica acesa durante a transmissão.",
            "The viewer's phone screen stays on during the stream.",
        )],
    },
    Release {
        version: [1, 4, 4],
        news: &[
            (
                "No celular, os controles do player aparecem com um toque na tela e somem com outro.",
                "On phones, the player controls show up with a single tap and hide with another.",
            ),
            (
                "Um botão só para transmitir e parar, embaixo no canto esquerdo.",
                "One button to go live and stop, in the bottom left corner.",
            ),
        ],
    },
    Release {
        version: [1, 4, 3],
        news: &[(
            "Luz do fundo mais fluida: 30 quadros por segundo (antes eram 12).",
            "Smoother background light: 30 frames per second (it was 12).",
        )],
    },
    Release {
        version: [1, 4, 2],
        news: &[(
            "A luz do fundo se move em todos os computadores, mesmo com os efeitos de animação do Windows desligados.",
            "The background light moves on every computer, even with Windows animation effects turned off.",
        )],
    },
    Release {
        version: [1, 4, 1],
        news: &[(
            "Corrigido o miniplayer (a telinha): o som sumia e a imagem travava no celular com outro aplicativo aberto.",
            "Fixed the mini player: sound went missing and the picture froze on phones while another app was open.",
        )],
    },
    Release {
        version: [1, 4, 0],
        news: &[
            (
                "Botões de vidro, com um brilho suave e na cor do tema que você escolher.",
                "Glass buttons, with a soft glow, in the color of the theme you pick.",
            ),
            (
                "Sobre a imagem da transmissão, os botões têm o fundo embaçado, para o texto ficar fácil de ler.",
                "Over the stream picture, buttons have a blurred background, so the text is easy to read.",
            ),
            ("O site acompanha o novo visual.", "The website follows the new look."),
        ],
    },
    Release {
        version: [1, 3, 0],
        news: &[
            (
                "Português e inglês: escolha na caixinha do canto inferior direito, e a troca é na hora.",
                "Portuguese and English: choose in the bottom right corner, and it switches on the spot.",
            ),
            (
                "A página de quem assiste aparece no idioma do navegador de cada pessoa.",
                "The viewer page follows each person's browser language.",
            ),
            ("Site novo: blaiddss.github.io/BlayLive", "New website: blaiddss.github.io/BlayLive"),
        ],
    },
    Release {
        version: [1, 2, 0],
        news: &[
            (
                "Janela nova, com cantos arredondados e sem a barra preta em cima.",
                "New window, with rounded corners and no black bar at the top.",
            ),
            (
                "Cinco temas: Preto, Vermelho, Azul escuro, Roxo e Verde Floresta. Troque na lateral.",
                "Five themes: Black, Red, Dark blue, Purple and Forest green. Switch on the side.",
            ),
            ("Fundo mais vivo: a luz se move 5 vezes mais rápido.", "Livelier background: the light moves 5 times faster."),
            (
                "Aviso mais claro quando o serviço de link está com limite de uso.",
                "Clearer message when the link service is over its usage limit.",
            ),
        ],
    },
    // Daqui para baixo, só quem usa o programa pela primeira vez vê.
    Release {
        version: [1, 1, 0],
        news: &[
            (
                "Tempo real: cada quadro aparece assim que chega, sem gravar nada e sem voltar no tempo.",
                "Real time: each frame shows up as soon as it arrives, with no recording and no rewinding.",
            ),
            (
                "Na tela inteira, só o programa do Discord fica mudo. Navegadores, jogos e músicas saem normalmente.",
                "On the entire screen, only the Discord app is muted. Browsers, games and music are heard as usual.",
            ),
            (
                "Botão de atualizar: o próprio programa avisa, baixa e troca sozinho.",
                "Update button: the app itself tells you, downloads and swaps to the new version.",
            ),
            ("Som sem engasgos a cada segundo.", "Sound no longer stutters every second."),
        ],
    },
    Release {
        version: [1, 0, 1],
        news: &[(
            "O programa se identifica com nome, versão e autor, e é compilado pelo próprio GitHub.",
            "The app identifies itself with name, version and author, and is built by GitHub itself.",
        )],
    },
    Release {
        version: [1, 0, 0],
        news: &[
            (
                "Transmite a tela inteira ou só um aplicativo ou jogo, por um link curto.",
                "Streams the entire screen or just one app or game, through a short link.",
            ),
            (
                "Qualidade em 720p, 1080p, 1440p ou personalizada, até 4K e 120 fps.",
                "Quality in 720p, 1080p, 1440p or custom, up to 4K and 120 fps.",
            ),
            (
                "Troca de tela, de qualidade e de processamento durante a transmissão, com o mesmo link.",
                "Switch the screen, the quality and the processing during the stream, with the same link.",
            ),
        ],
    },
];

/// Tudo o que mudou depois de `from`. Sem saber de onde a pessoa veio, só a versão atual.
pub fn since(from: Option<Version>) -> &'static [Release] {
    let n = from.map_or(1, |f| ALL.iter().take_while(|r| r.version > f).count());
    &ALL[..n.max(1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn novidades_estao_em_dia_e_em_ordem() {
        assert_eq!(Some(ALL[0].version), crate::update::parse(crate::update::VERSION), "atualize src/news.rs");
        assert!(ALL.windows(2).all(|w| w[0].version > w[1].version));
        assert!(ALL.iter().all(|r| !r.news.is_empty() && r.news.iter().all(|(pt, en)| !pt.is_empty() && !en.is_empty())));
    }

    #[test]
    fn mostra_so_o_que_a_pessoa_perdeu() {
        let seen = |v| since(v).iter().map(|r| r.version).collect::<Vec<_>>();
        assert_eq!(seen(Some([1, 1, 0])).len(), ALL.len() - 3);
        assert_eq!(seen(Some([1, 1, 0])).last(), Some(&[1, 2, 0]));
        assert_eq!(seen(Some(START)).len(), ALL.len());
        assert_eq!(seen(Some([1, 3, 0])).last(), Some(&[1, 4, 0]));
        assert_eq!(seen(Some(ALL[1].version)), [ALL[0].version]);
        assert_eq!(seen(None), [ALL[0].version]);
        assert_eq!(seen(Some([9, 0, 0])), [ALL[0].version]);
    }
}
