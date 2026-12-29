<p align="center"><img src="docs/icone.png" width="112" alt="Logo do BlayLive"></p>

<h1 align="center">BlayLive</h1>

<p align="center"><img src="docs/brasil.svg" height="14" alt=""> <b>Português</b> &nbsp;·&nbsp; <a href="README.en.md"><img src="docs/eua.svg" height="14" alt=""> English</a></p>

<p align="center">Transmita sua tela, um aplicativo ou um jogo por um link curto.<br>Quem assiste só abre o link, no PC ou no celular. E salve clipes do que acabou de acontecer.</p>

<p align="center"><a href="../../releases/latest/download/BlayLive.exe"><b>Baixar para PC</b></a> · Windows 10 e 11 · 27 MB<br><a href="../../releases/download/android-v1.9.1/BlayLive.apk"><b>Baixar para Android</b></a> · Android 10 ou mais novo · 10 MB<br>Grátis · <a href="https://blaiddss.github.io/BlayLive/">Site</a></p>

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
- O link curto guarda apenas o código e o endereço da transmissão, e some em 24 horas.
- O endereço do túnel fica salvo no seu aparelho e volta se você abrir de novo em poucos minutos. O código muda a cada transmissão, e o antigo deixa de funcionar.
- Para remover, apague o `BlayLive.exe` e a pasta `%LOCALAPPDATA%\BlayLive`. No Android, desinstale como qualquer aplicativo.

Com quem o programa fala pela internet:

| Quando | Com quem | O que vai |
|---|---|---|
| Ao abrir e a cada 6 horas (só no PC) | GitHub | Uma consulta para saber se há versão nova. O download só começa se você clicar em atualizar |
| Ao abrir, no máximo uma vez por hora (só Android) | Site do BlayLive (GitHub Pages) | Consulta se há versão nova. O download só começa se você tocar em atualizar, e vem do GitHub |
| Ao abrir | Cloudflare | O pedido de um endereço para o link e o teste para ver se ele responde |
| Ao criar o link curto | Encurtador do BlayLive, hospedado na Cloudflare | O código e o endereço da transmissão |
| Durante a transmissão | Quem abrir o link, pela rede da Cloudflare | A imagem e o som que você escolheu |
| Durante a transmissão, só se você ligar a opção do Discord | Discord | O link, quantas pessoas assistem e uma prévia por minuto |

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
- **No perfil do Discord (só no PC):** ligue em Configurações e, durante a transmissão, seu perfil mostra uma prévia, que muda a cada minuto, e o botão **Assistir Live**. O Discord não mostra o botão no seu próprio perfil: para você, a linha **▶ Assistir Live** faz o mesmo. Vem desligado. Com ele ligado, quem vê seu perfil pode ver a prévia e assistir.
- **Windows 10 e 11:** funciona do mesmo jeito nos dois. No Windows 10, precisa da versão 2004 ou mais nova.
- **Do seu jeito:** inicia com o computador e continua na setinha da barra de tarefas ao fechar, se você quiser.
- **Português ou inglês,** trocado na hora.
- **Cinco temas:** Preto, Vermelho, Azul escuro, Roxo e Verde Floresta.
- **Atualiza sozinho:** quando sai versão nova, aparece um botão que baixa e troca o programa.
- **Qualidade:** 720p30, 1080p60, 1440p120 ou personalizada, até 4K e 120 fps.
- **GPU ou processador,** você escolhe quem faz o trabalho.
- **Troca no ar:** mude de janela, qualidade ou GPU/CPU sem parar. O link continua o mesmo.
- **Link novo a cada transmissão:** ao parar, o antigo deixa de funcionar.
- **Tempo real:** cada quadro aparece assim que chega, sem gravar nem guardar o vídeo. Se a internet de alguém falhar, ele pula para o agora em vez de ficar atrasado.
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
| Player | `web/player.html`, `src/server.rs`, `src/mp4.rs` | Vídeo por WebSocket, aberto quadro a quadro (WebCodecs) e com player comum de reserva |
| Clipes | `src/clip.rs`, `src/tape.rs`, `src/keys.rs`, `src/popup.rs` | Guarda os últimos segundos já comprimidos, vigia o atalho e salva em MP4 |
| Atualização | `src/update.rs` | Vê se há versão nova no GitHub, baixa, confere o SHA-256 e troca o `.exe` |
| Link | `src/tunnel.rs` | Cloudflare Tunnel (embutido) + encurtador próprio (`servidor/`) |
| Perfil do Discord | `src/discord.rs` | Mostra a prévia e o botão de assistir, falando com o Discord aberto no PC |
| Interface | `src/ui.rs`, `src/ui/clips.rs`, `src/tray.rs`, `src/lang.rs` | egui, em português e inglês |
| Android | `android/` | O mesmo servidor, MP4 e fita de clipes em Rust; tela, som e codificador do Android em Java |

O link abre junto com o programa (uns 10 segundos) e é testado pela internet antes de aparecer. Ele fica assim: `live.blay.workers.dev/29KG9F` (encurtador próprio, veja `servidor/LEIA-ME.md`). Se o encurtador falhar, aparece o completo: `palavras.trycloudflare.com/29KG9F`.

O código do link muda a cada transmissão. Trocar de tela, qualidade ou GPU/CPU no ar **não** muda o link.

## Compilar

Precisa do Rust (`stable-x86_64-pc-windows-gnu`) e do cloudflared, que não está no repositório: baixe o `cloudflared-windows-amd64.exe` da [versão 2026.12.2](https://github.com/cloudflare/cloudflared/releases/tag/2026.12.2) e salve como `assets/cloudflared.exe`.

Se for distribuir a sua própria versão, use o seu encurtador: troque o endereço em `servidor/endereco.txt` (ou deixe vazio para usar o link completo).

```powershell
.\build.ps1            # gera BlayLive.exe na pasta do projeto
.\build.ps1 test       # testes
.\build.ps1 test '--' --ignored --test-threads=1   # testes com som e internet de verdade
```

Para montar o APK, veja [`android/LEIA-ME.md`](android/LEIA-ME.md).

`tools/dlltool` substitui o `dlltool` que vem no Rust "gnu", que depende de um assembler não incluído.

## Limites conhecidos

- O link aparece na hora, mas a Cloudflare pode levar alguns minutos para liberar o endereço. Quem abrir antes espera em uma página que entra sozinha. Com o BlayLive aberto, o endereço continua pronto; fechado por mais de uns 10 minutos, a Cloudflare apaga e a espera volta. No PC, ligue **Iniciar com o computador** e **Continuar aberto ao fechar** para evitar isso.
- O túnel gratuito da Cloudflare (sem conta) é feito para testes: não tem garantia de funcionamento e tem limite de uso. Para distribuir o programa a muita gente, use domínio e servidor próprios: só `src/tunnel.rs` precisa mudar.
- Quem transmite envia o vídeo para cada espectador: a internet de envio limita quantas pessoas assistem (1080p60 usa uns 8 Mbps por pessoa).
- O atraso nunca é zero: a imagem precisa ser comprimida e viajar pela internet até quem assiste. Quanto mais longe e pior a conexão, maior ele fica.
- Com o Discord aberto **dentro do navegador**, a chamada dele vai na transmissão junto com o som do navegador.
- Duas janelas do mesmo navegador compartilham o som.
- Clipar e transmitir juntos comprime dois vídeos ao mesmo tempo. Em uma placa fraca, use uma qualidade menor em um deles.
- iPhone precisa de iOS 17.1 ou mais novo.

## Licença

Código aberto, licença [MIT](LICENSE). Partes de terceiros em `licenses/`: cloudflared (Apache 2.0) e fonte Archivo (OFL).
