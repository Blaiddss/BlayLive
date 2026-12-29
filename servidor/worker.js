// Encurtador do BlayLive (Cloudflare Workers, plano grátis).
//
//   https://live.blay.workers.dev/29KG9F  ->  leva quem clicar até a transmissão
//
// Cada código mora em um Durable Object próprio: vale no mundo todo assim que é criado
// (o KV pode levar 1 minuto para enxergar um código novo). Instalação: servidor/LEIA-ME.md
import { DurableObject } from 'cloudflare:workers';

const CODE = /^\/([2-9A-HJKMNP-Z]{6})$/;
const TARGET = /^https:\/\/[a-z0-9-]{8,80}\.trycloudflare\.com\/([2-9A-HJKMNP-Z]{6})$/;
const HOURS_24 = 86400000;

// Português para navegador em português; inglês para os outros.
const page = (request, pt, en) => {
  const isPt = /^\s*pt/i.test(request.headers.get('accept-language') ?? '');
  const [title, text] = isPt ? pt : en;
  return new Response(
  '<!DOCTYPE html><html lang="' + (isPt ? 'pt-BR' : 'en') + '"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>BlayLive</title><style>body{margin:0;min-height:100vh;display:grid;place-content:center;text-align:center;padding:24px;background:#050505;color:#f4f4f5;font-family:"Segoe UI",system-ui,sans-serif}h1{margin:0 0 10px}p{color:#8b8b92;margin:0}</style><h1>' + title + '</h1><p>' + text + '</p>',
  { status: 404, headers: { 'content-type': 'text/html; charset=utf-8', 'cache-control': 'no-store' } });
};

// O endereço do túnel pode levar minutos para existir no DNS da Cloudflare. Até lá, quem abre o
// link vê esta página: mandar direto daria erro, e o aparelho ainda guardaria o "não existe".
const waiting = (request) => {
  const isPt = /^\s*pt/i.test(request.headers.get('accept-language') ?? '');
  const [title, text] = isPt
    ? ['A transmissão já vai abrir', 'Deixe esta página aberta: ela entra sozinha. Pode levar alguns minutos.']
    : ['The stream is about to open', 'Keep this page open: it joins by itself. It can take a few minutes.'];
  return new Response(
  '<!DOCTYPE html><html lang="' + (isPt ? 'pt-BR' : 'en') + '"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>BlayLive</title><noscript><meta http-equiv="refresh" content="8"></noscript><style>body{margin:0;min-height:100vh;display:grid;place-content:center;justify-items:center;text-align:center;padding:24px;background:#050505;color:#f4f4f5;font-family:"Segoe UI",system-ui,sans-serif}i{width:34px;height:34px;margin-bottom:22px;border-radius:50%;border:3px solid #2c2c31;border-top-color:#f4f4f5;animation:g 1s linear infinite}@keyframes g{to{transform:rotate(1turn)}}h1{margin:0 0 10px}p{color:#a1a1a8;margin:0;max-width:30em}</style><i></i><h1>' + title + '</h1><p>' + text + '</p>'
  // Pergunta de novo sem recarregar; quando o endereço existe (ou a transmissão acaba), abre.
  + '<script>setInterval(async()=>{try{const r=await fetch(location.href,{redirect:"manual",cache:"no-store"});if(r.type=="opaqueredirect"||r.status==404)location.reload()}catch{}},5000)</script>',
  { headers: { 'content-type': 'text/html; charset=utf-8', 'cache-control': 'no-store' } });
};

export class Link extends DurableObject {
  read() {
    return this.ctx.storage.get('url');
  }

  // O endereço do túnel já existe? Todos os que esperam dividem uma consulta a cada 3 segundos.
  // Na dúvida responde que sim, e o link segue direto como sempre.
  async exists(url) {
    if (this.found) return true;
    if (!this.asked || Date.now() - this.askedAt > 3000) {
      this.askedAt = Date.now();
      this.asked = lookup(new URL(url).hostname);
    }
    return this.found = await this.asked;
  }

  // Devolve falso se o código já é de outra transmissão.
  async save(url) {
    const current = await this.read();
    if (current) return current === url;
    await this.ctx.storage.put('url', url);
    await this.ctx.storage.setAlarm(Date.now() + HOURS_24);
    return true;
  }

  // Um dia depois, o código é apagado sozinho.
  async alarm() {
    await this.ctx.storage.deleteAll();
  }
}

async function lookup(host) {
  try {
    const r = await fetch('https://cloudflare-dns.com/dns-query?type=A&name=' + host, { headers: { accept: 'application/dns-json' }, signal: AbortSignal.timeout(4000) });
    const { Status, Answer } = await r.json();
    return !(Status === 3 || (Status === 0 && !Answer));
  } catch {
    return true;
  }
}

export default {
  async fetch(request, env) {
    const path = new URL(request.url).pathname.toUpperCase().replace(/\/+$/, '');
    const code = path.match(CODE)?.[1];
    if (!code) return page(request, ['BlayLive', 'Abra o link completo que você recebeu.'], ['BlayLive', 'Open the full link you received.']);
    const link = env.LINK.get(env.LINK.idFromName(code));

    if (request.method === 'PUT') {
      const url = (await request.text()).trim();
      // Só aceita transmissões do BlayLive: não serve para encurtar qualquer site.
      if (url.match(TARGET)?.[1] !== code) return new Response('endereço inválido', { status: 400 });
      return await link.save(url) ? new Response('ok') : new Response('código em uso', { status: 409 });
    }
    if (request.method !== 'GET' && request.method !== 'HEAD') return new Response(null, { status: 405 });

    const url = await link.read();
    if (!url) return page(request, ['Nada no ar por aqui', 'Este link não existe ou a transmissão já acabou.'], ['Nothing live here', 'This link does not exist or the stream has ended.']);
    if (!await link.exists(url)) return waiting(request);
    return new Response(null, { status: 302, headers: { location: url, 'cache-control': 'no-store' } });
  },
};
