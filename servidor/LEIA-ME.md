# Servidor do link

Já está ativo: `https://live.blay.workers.dev/29KG9F`. Quem baixa o BlayLive não configura nada.

O programa manda a transmissão uma vez só, e daqui ela vai para quem abriu o link. O endereço é sempre o mesmo e já existe, por isso o link abre na hora. Nada é gravado, e sem ninguém assistindo nada é enviado.

Há dois caminhos para o vídeo:

- **MoQ** (desde a 3.0.0): a rede de vídeo ao vivo da Cloudflare, quase sem atraso. O Worker cria um canal só para cada transmissão, entrega a entrada de envio ao programa e a de assistir ao player, e apaga o canal no fim. O vídeo não passa pelo Worker.
- **WebSocket** (reserva): pelo próprio Worker, com mais atraso. Serve às versões até a 2.0.1 e a quem não consegue usar o MoQ.

- **Na conta da Cloudflare:** Worker `live`, com um Durable Object (`Link`) por código. O código some quando a transmissão acaba, ou 2 minutos depois de quem transmite sumir.
- **No programa:** o endereço fica em `servidor/endereco.txt` e é gravado no `.exe` e no APK ao compilar.

**Não apague o Worker `live` nem mude o nome `blay` da conta:** os programas já distribuídos usam esse endereço.

Até a 1.9.2, cada computador abria um túnel grátis com endereço próprio, e a Cloudflare passou a demorar minutos para publicar esses endereços. Os links dessas versões ainda funcionam quando o endereço já existe; quando não, a página pede para quem transmite atualizar.

## Publicar

1. Publique `worker.js` com o binding de Durable Object `LINK` → classe `Link` (em uma conta nova, com a migração `new_sqlite_classes: ["Link"]`) e os segredos `CONTA` (o número da conta), `MOQ` (uma chave de API da conta só com a permissão **MoQ Write**) e, só durante a publicação, `PUBLICAR`. Sem `MOQ`, tudo vai pelo WebSocket: é assim que se desliga o MoQ se um dia ele deixar de ser grátis.
2. Envie o player: `PUT /pagina` com o conteúdo de `web/player.html` e o cabeçalho `x-blay-publish` igual ao segredo. Troque antes `{{MARCA}}` pelo logo, como faz `src/server.rs`.
3. Tire o segredo `PUBLICAR`. Sem ele, ninguém troca a página.

Mudou o `web/player.html` ou o formato em `src/relay.rs` ou `src/moq.rs`? Repita os passos: o player que as pessoas abrem é o que está aqui.

## Sem travar

- Imagem e som tocam no mesmo relógio, um pouco atrás do que chega: pelo MoQ, de 0,3 a 4 segundos, conforme a internet de quem assiste; pelo WebSocket, 1,5 segundo ou mais. A folga cresce com as falhas e volta a diminuir devagar.
- No MoQ, cada pedaço vai no próprio fluxo, então um que se perde não segura os outros. Dois segundos sem chegar nada, o player volta ao WebSocket e tenta o MoQ de novo depois.
- Quem assiste confirma até onde recebeu, mesmo quando nada novo chega. Passou de 4 segundos de vídeo a caminho, o servidor espera chegar tudo e recomeça de um quadro completo. Dez segundos sem confirmação, fecha a conexão e o player abre outra.
- O servidor avisa o programa (`l<quantos>` ou, no MoQ, `v<quanto passa, em %>`) quando a internet de alguém sofre, e o programa deixa o vídeo mais leve (`Hub::tune`, em `src/server.rs`).

## Limites do plano grátis (dezembro de 2026)

**MoQ:** em fase de testes, grátis e sem limite de vídeo publicado; a Cloudflare já anunciou que um dia vai cobrar por GB. Cada transmissão gasta poucos pedidos do Worker.

**WebSocket:** somando todos os usuários, por dia: 100 mil pedidos aos Durable Objects, em que cada 20 mensagens recebidas contam como 1. Uma transmissão com alguém assistindo gasta uns 3.500 por hora, mais uns 360 por hora para cada espectador. Sem ninguém assistindo, quase nada. A documentação não deixa claro se esse "20 por 1" também vale para o bloqueio do plano grátis; se não valer, o limite é bem menor (perto de 1 hora e meia por dia). Passou do limite, os links param até as 21h de Brasília. Confira os valores atuais no site da Cloudflare.

## Mudar para um domínio próprio

1. Adicione o domínio à conta da Cloudflare.
2. No Worker `live`: **Settings → Domains & Routes → Add → Custom Domain**.
3. Troque o endereço em `servidor/endereco.txt` (sem `https://`) e compile de novo.
