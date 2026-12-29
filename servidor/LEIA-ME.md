# Link curto próprio

Já está ativo: `https://live.blay.workers.dev/29KG9F`. Quem baixa o BlayLive não configura nada.

Os encurtadores públicos (is.gd, TinyURL, da.gd) bloqueiam endereços de túneis gratuitos, por isso o BlayLive tem o seu.

- **Na conta da Cloudflare:** Worker `live`, com um Durable Object (`Link`) por código. Cada código se apaga sozinho depois de 24 horas.
- **No programa:** o endereço fica em `servidor/endereco.txt` e é gravado no `.exe` ao compilar.

Um endereço de túnel novo pode levar minutos para existir na internet. Enquanto isso, o Worker mostra uma página de espera que entra sozinha na transmissão.

**Não apague o Worker `live` nem mude o nome `blay` da conta:** os programas já distribuídos usam esse endereço. Se ele falhar, o BlayLive mostra o link completo no lugar.

## Mudar para um domínio próprio

1. Compre o domínio (ou adicione-o à conta da Cloudflare).
2. No Worker `live`: **Settings → Domains & Routes → Add → Custom Domain**.
3. Troque o endereço em `servidor/endereco.txt` (sem `https://`) e rode `.\build.ps1`.

O endereço antigo continua funcionando para quem ainda não atualizou.

## Refazer do zero em outra conta

Publique `worker.js` com o binding de Durable Object `LINK` → classe `Link` e a migração `new_sqlite_classes: ["Link"]`.

## Limites do plano grátis (dezembro de 2026)

Somando todos os usuários: 100 mil acessos por dia ao Worker e 100 mil gravações por dia. Cada transmissão nova usa umas 4 gravações, o que dá por volta de 20 mil transmissões por dia. Os limites zeram às 21h de Brasília. Confira os valores atuais no site da Cloudflare.
