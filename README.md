<p align="center"><img src="docs/icone.png" width="112" alt="Logo do BlayLive"></p>

<h1 align="center">BlayLive</h1>

<p align="center"><img src="docs/brasil.svg" height="14" alt=""> <b>Português</b> &nbsp;·&nbsp; <a href="README.en.md"><img src="docs/eua.svg" height="14" alt=""> English</a></p>

<p align="center">Transmita sua tela, um aplicativo ou um jogo por um link curto.<br>Quem assiste só abre o link, no PC ou no celular. E salve clipes do que acabou de acontecer.</p>

<p align="center"><a href="../../releases/latest/download/BlayLive.exe"><b>Baixar para PC</b></a> · Windows 10 e 11 · 11 MB<br><a href="../../releases/download/android-v2.0.1/BlayLive.apk"><b>Baixar para Android</b></a> · Android 10 ou mais novo · 1 MB<br>Grátis · <a href="https://blaiddss.github.io/BlayLive/">Site</a></p>

![Tela do BlayLive](docs/tela.png)

<sub>Imagem ilustrativa. Minecraft é marca da Microsoft; o BlayLive não tem ligação com ela.</sub>

## Como usar

1. Baixe e abra o `BlayLive.exe`. É um arquivo só: não instala nada nem pede conta.
2. Escolha **Tela inteira** ou **Aplicativo / jogo**.
3. Clique em **Transmitir**, copie o link e mande para quem vai assistir.

### Clipes

Na aba **Clipar**, clique em **Ligar clipes** e aperte **F8** quando acontecer algo legal: os últimos 30 segundos viram um vídeo no seu PC. A duração, o atalho, a qualidade e a pasta são você quem escolhe. Funciona sem transmitir ou junto com a transmissão.

O som do clipe também: grave todo o som do PC ou só o de um alto-falante, junte a sua voz com um microfone e ajuste o volume de cada um. O microfone vem desligado e nunca entra na transmissão.

![Aba Clipar do BlayLive](docs/clipar.png)

O programa está em português e inglês. Troque na aba Configurações, sem reiniciar.

<a id="android"></a>

## No celular (Android)

![BlayLive no celular: Transmitir, Clipar e Ajustes](docs/celular.png)

1. Baixe o `BlayLive.apk` e toque nele. O Android pede para permitir **instalar apps desconhecidos**, porque ele não vem da loja.
2. Toque em **Transmitir** para gerar o link, ou em **Ligar clipes**.
3. Para salvar um clipe dentro do jogo, use o aviso do BlayLive, o botão Clipar das configurações rápidas ou o botão flutuante.

O link, os clipes, a qualidade, os cinco temas e os dois idiomas são como no PC. O que muda no celular:

- **Som do Discord:** nunca vai na transmissão, como no PC. Nos clipes, a voz das ligações também não entra, porque o Android não deixa nenhum aplicativo gravar.
- **Só um aplicativo:** precisa do Android 14 ou mais novo. Antes disso, vai a tela inteira.
- **Som dos clipes:** dá para gravar a sua voz com o microfone do celular, de um fone com fio ou USB, e ajustar o volume dela e o do celular. O Android não deixa escolher o alto-falante: vai tudo o que toca. O microfone de fone Bluetooth fica de fora, porque só grava em modo de ligação.
- **Volume no zero:** o clipe sai sem o som do celular, porque o Android entregaria até o que ninguém está ouvindo. Para gravar mesmo assim, ligue **Gravar som com o volume no zero**, em Mais opções da aba Clipar.
- **Atualizar:** quando sai versão nova, aparece um botão dentro do aplicativo.
- **Qualidade:** até 1440p, sem passar do tamanho da tela do celular.
- **Girar o celular** recomeça a contagem do clipe.

## O aviso azul do Windows

Na primeira vez, o Windows pode mostrar "O Windows protegeu o computador". Isso acontece com programas novos e sem certificado pago. Para abrir: **Mais informações → Executar assim mesmo**.

Você não precisa confiar só na nossa palavra. A partir da versão 1.0.1, o `BlayLive.exe` é compilado pelo próprio GitHub, a partir do código desta página, e recebe um selo de origem. Para conferir com o [GitHub CLI](https://cli.github.com):

```powershell
gh attestation verify BlayLive.exe --repo Blaiddss/BlayLive
```

Baixe sempre por esta página.

<a id="privacy-and-removal"></a>

## Privacidade e remoção

- O BlayLive não tem conta, anúncios nem coleta de dados de uso.
- Só o que você escolhe é transmitido, e só enquanto a transmissão está no ar. O vídeo passa pela rede da Cloudflare até quem abriu o link.
- Os clipes ficam só no seu PC. Com eles ligados, os últimos segundos ficam na memória (os clipes longos usam também arquivos temporários) e vão sendo apagados. Só vira vídeo quando você aperta o atalho.
- O microfone só abre com os clipes ligados e depois que você escolhe um. A sua voz fica só nos clipes.
- O vídeo passa pelo servidor do BlayLive, na Cloudflare, e não é gravado. O servidor guarda só o código do link e, com a opção do Discord ligada, a prévia do momento. Tudo é apagado quando a transmissão acaba.
- O código do link muda a cada transmissão, e o antigo deixa de funcionar.
- Para remover, apague o `BlayLive.exe` e a pasta `%LOCALAPPDATA%\BlayLive`. No Android, desinstale como qualquer aplicativo.

Com quem o programa fala pela internet:

| Quando | Com quem | O que vai |
|---|---|---|
| Ao abrir e a cada 6 horas (só no PC) | GitHub | Uma consulta para saber se há versão nova. O download só começa se você clicar em atualizar |
| Ao abrir, no máximo uma vez por hora (só Android) | Site do BlayLive (GitHub Pages) | Consulta se há versão nova. O download só começa se você tocar em atualizar, e vem do GitHub |
| Com o programa aberto | Servidor do BlayLive, na Cloudflare | Uma pergunta para saber se os servidores estão disponíveis |
| Durante a transmissão | Servidor do BlayLive, na Cloudflare | O código do link, e a imagem e o som quando alguém está assistindo |
| Durante a transmissão | Quem abrir o link, pelo servidor | A imagem e o som que você escolheu |
| Durante a transmissão, com a opção do Discord ligada | Discord | O link, quantas pessoas assistem e uma prévia por minuto |

Como em qualquer acesso à internet, esses serviços recebem o seu endereço IP. Veja a política de privacidade do [GitHub](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement) e da [Cloudflare](https://www.cloudflare.com/privacypolicy/).

<a id="code-signing-policy"></a>

## Política de assinatura digital

**Situação:** o BlayLive ainda **não** é assinado digitalmente. Enviamos o pedido de assinatura gratuita para projetos de código aberto à [SignPath Foundation](https://signpath.org), que ainda não foi aprovado. Se for, o certificado será emitido em nome da SignPath Foundation.

- **Quem envia, revisa e aprova o código:** [Blaiddss](https://github.com/Blaiddss)
- **Compilação:** cada versão para PC é compilada pelo [GitHub Actions](.github/workflows/release.yml) a partir do código desta página. O APK do Android é compilado e assinado por Blaiddss, com o mesmo código (`android/`).
- **Política de privacidade:** [Privacidade e remoção](#privacidade-e-remoção)

## O que ele faz

- **Um app ou a tela toda.** No modo aplicativo, só vai o som dele. Na tela inteira, vai o som do PC.
- **Clipes:** guarda os últimos 30 segundos, 1 minuto, 5 minutos ou o tempo que você quiser (até 20 minutos), da tela inteira ou de uma janela. Um atalho de uma ou duas teclas salva em MP4, mesmo dentro de um jogo. Dá para gravar a sua voz junto, com volumes separados. Já vem desligado.
- **O programa Discord nunca vai no som da transmissão.** Só ele fica mudo: jogos, músicas e navegadores saem normalmente, inclusive o Discord aberto no navegador. Nos clipes, que ficam só no seu PC, o som do Discord vai junto.
- **No perfil do Discord (só no PC):** durante a transmissão, seu perfil mostra uma prévia, que muda a cada minuto, e o botão **Assistir Live**. O Discord não mostra o botão no seu próprio perfil: para você, a linha **▶ Assistir Live** faz o mesmo. Vem ligado: quem vê seu perfil pode ver a prévia e assistir. Para desligar, vá em Configurações.
- **Windows 10 e 11:** funciona do mesmo jeito nos dois. No Windows 10, precisa da versão 2004 ou mais nova.
- **Do seu jeito:** inicia com o computador e continua na setinha da barra de tarefas ao fechar, se você quiser.
- **Português ou inglês,** trocado na hora.
- **Cinco temas:** Preto, Vermelho, Azul escuro, Roxo e Verde Floresta.
- **Atualiza sozinho:** quando sai versão nova, aparece um botão que baixa e troca o programa.
- **Qualidade:** 720p30, 1080p60, 1440p120 ou personalizada, até 4K e 120 fps.
- **GPU ou processador,** você escolhe quem faz o trabalho.
- **Troca no ar:** mude de janela, qualidade ou GPU/CPU sem parar. O link continua o mesmo.
- **O link abre na hora,** e muda a cada transmissão: ao parar, o antigo deixa de funcionar.
- **Quase sem atraso:** transmitindo pelo PC com internet boa, quem assiste vê menos de 1 segundo depois, com imagem e som sempre juntos. Se a internet de alguém falha, a folga dele aumenta sozinha para não travar. O vídeo não é gravado.
- **Player simples,** em português ou inglês conforme o navegador de quem assiste: volume até 300%, tela cheia e miniplayer.
- **Leve na placa de vídeo:** só processa imagem nova. O que se repete na tela não gasta de novo.
- **Leve:** com outra janela na frente e sem transmitir, quase não usa processador.

O 4K a 120 fps depende da placa: em uma AMD Radeon integrada (Ryzen 5 5500U) chegou a 65 fps.

## Temas

O Preto é o da imagem lá em cima. Troque quando quiser, nas bolinhas da barra lateral.

<table>
  <tr>
    <td align="center"><img src="docs/tema-vermelho.jpg" alt="Tema Vermelho"><br><b>Vermelho</b></td>
    <td align="center"><img src="docs/tema-azul.jpg" alt="Tema Azul escuro"><br><b>Azul escuro</b></td>
  </tr>
  <tr>
    <td align="center"><img src="docs/tema-roxo.jpg" alt="Tema Roxo"><br><b>Roxo</b></td>
    <td align="center"><img src="docs/tema-verde.jpg" alt="Tema Verde Floresta"><br><b>Verde Floresta</b></td>
  </tr>
</table>

## Como funciona

| Parte | Arquivo | O que faz |
|---|---|---|
| Captura | `src/capture.rs`, `src/win10.rs`, `src/gfx.rs`, `src/hdr.rs` | Windows Graphics Capture; redimensiona e converte na GPU, inclusive telas em HDR |
| Vídeo | `src/encoder.rs` | H.264 pelo chip da GPU ou pelo processador (Media Foundation) |
| Som | `src/audio.rs`, `src/procs.rs` | Aplicativo: só o som dele. Tela inteira: som do PC sem o programa Discord. Clipes: com o Discord e, se você quiser, o microfone |
| Player | `web/player.html`, `src/server.rs`, `src/mp4.rs` | Vídeo por MoQ ou WebSocket, aberto quadro a quadro (WebCodecs) e com player comum de reserva |
| Clipes | `src/clip.rs`, `src/tape.rs`, `src/keys.rs`, `src/popup.rs` | Guarda os últimos segundos já comprimidos, vigia o atalho e salva em MP4 |
| Atualização | `src/update.rs` | Vê se há versão nova no GitHub, baixa, confere o SHA-256 e troca o `.exe` |
| Link | `src/moq.rs`, `src/relay.rs`, `src/net.rs`, `servidor/worker.js` | Manda o vídeo uma vez só ao servidor, que entrega a quem assiste. Usa o MoQ da Cloudflare, quase sem atraso, e o WebSocket como reserva |
| Perfil do Discord | `src/discord.rs` | Mostra a prévia e o botão de assistir, falando com o Discord aberto no PC |
| Interface | `src/ui.rs`, `src/ui/clips.rs`, `src/tray.rs`, `src/lang.rs` | egui, em português e inglês |
| Android | `android/` | O mesmo caminho do link, MP4 e fita de clipes em Rust; tela, som e codificador do Android em Java |

O link fica assim: `live.blay.workers.dev/29KG9F`. O endereço é sempre o mesmo e já existe, então não há nada para esperar: quem clica já entra. Se a internet de quem transmite cair, a transmissão volta sozinha no mesmo link (veja `servidor/LEIA-ME.md`).

O código do link muda a cada transmissão. Trocar de tela, qualidade ou GPU/CPU no ar **não** muda o link.

## Compilar

Precisa do Rust (`stable-x86_64-pc-windows-gnu`).

Se for distribuir a sua própria versão, use o seu servidor: publique o de `servidor/` na sua conta e troque o endereço em `servidor/endereco.txt`.

```powershell
.\build.ps1            # gera BlayLive.exe na pasta do projeto
.\build.ps1 test       # testes
.\build.ps1 test '--' --ignored --test-threads=1   # testes com som e internet de verdade
```

Para montar o APK, veja [`android/LEIA-ME.md`](android/LEIA-ME.md).

`tools/dlltool` substitui o `dlltool` que vem no Rust "gnu", que depende de um assembler não incluído.

## Limites conhecidos

- O vídeo vai pelo MoQ da Cloudflare, que está em fase de testes: hoje é grátis e sem limite de vídeo publicado, mas isso pode mudar. Se ele parar, tudo volta sozinho para o caminho antigo, com uns 2 segundos de atraso e um limite por dia dividido entre todos que usam o BlayLive.
- Quem assiste por um navegador antigo ou por uma rede que bloqueia o MoQ (algumas de empresa, e iPhone antes do iOS 26.4) usa o caminho antigo, com uns 2 segundos de atraso.
- Quem transmite envia o vídeo uma vez só: 1080p60 usa uns 8 Mbps de upload, não importa quantas pessoas assistam.
- O aplicativo de Android ainda usa o caminho antigo, com uns 2 segundos de atraso.
- A folga do player começa em pouco mais de meio segundo e diminui se tudo vai bem. Quando a internet de alguém falha, ela cresce, até uns 4 segundos, e depois diminui sozinha. As primeiras falhas ainda podem causar uma pausa curta.
- Se a internet de quem transmite não aguentar a qualidade escolhida, o vídeo fica mais leve sozinho (menos nitidez ou menos quadros por segundo) e melhora de novo quando der. Uma internet que para por vários segundos ainda causa uma pausa.
- Com o Discord aberto **dentro do navegador**, a chamada dele vai na transmissão junto com o som do navegador.
- Duas janelas do mesmo navegador compartilham o som.
- Clipar e transmitir juntos comprime dois vídeos ao mesmo tempo. Em uma placa fraca, use uma qualidade menor em um deles.
- iPhone precisa de iOS 17.1 ou mais novo.

## Licença

Código aberto, licença [MIT](LICENSE). Partes de terceiros em `licenses/`: fonte Archivo (OFL).
