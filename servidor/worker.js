// O ponto de encontro do BlayLive (Cloudflare Workers, plano grátis).
//
//   quem transmite  ->  wss://live.blay.workers.dev/29KG9F/up  ->  quem assiste
//
// O vídeo passa por aqui: não existe endereço novo para criar, então o link abre na hora, e quem
// transmite envia uma vez só, não importa quantos assistam. Nada é gravado. Cada código mora em
// um Durable Object próprio, que dorme quando não há ninguém. Instalação: servidor/LEIA-ME.md
import { DurableObject } from 'cloudflare:workers';

const CODE = '[2-9A-HJKMNP-Z]{6}';
const PATH = new RegExp('^/(' + CODE + ')(?:/(UP|WS|PREVIA\\.JPG))?$');
const OLD = new RegExp('^https://[a-z0-9-]{8,80}\\.trycloudflare\\.com/(' + CODE + ')$');
const DAY = 86400000;
/** Quanto a transmissão pode ficar sem internet antes de o link acabar. */
const AWAY = 120000;
/** Vídeo a caminho de um espectador (1/90000 s). Passou disso, pula para o agora. O player guarda
 *  uma folga, então uma falha curta da internet passa sem ninguém perceber. */
const MAX_LAG = 90000 * 4;
/** Daqui para cima a internet dele está sofrendo: pede ao programa um vídeo um pouco mais leve. */
const SLOW = 90000 * 1.2;
/** Parado este tempo sem confirmar nada, a conexão morreu: fecha, e o player abre outra. */
const DEAD = 10000;
/** O MoQ leva o vídeo quase sem atraso. Cada transmissão tem um canal só dela: com um canal para
 *  todos, quem assiste a uma conseguiria descobrir as outras. */
const MOQ = 'https://api.cloudflare.com/client/v4/accounts/';
const HTML = { 'content-type': 'text/html; charset=utf-8', 'cache-control': 'no-store', 'x-robots-tag': 'noindex', 'referrer-policy': 'no-referrer', 'x-content-type-options': 'nosniff' };

// Português para navegador em português; inglês para os outros.
const note = (request, pt, en) => {
  const isPt = /^\s*pt/i.test(request.headers.get('accept-language') ?? '');
  const [title, text] = isPt ? pt : en;
  return new Response(
  '<!DOCTYPE html><html lang="' + (isPt ? 'pt-BR' : 'en') + '"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>BlayLive</title><style>body{margin:0;min-height:100vh;display:grid;place-content:center;text-align:center;padding:24px;background:#050505;color:#f4f4f5;font-family:"Segoe UI",system-ui,sans-serif}h1{margin:0 0 10px}p{color:#a1a1a8;margin:0}</style><h1>' + title + '</h1><p>' + text + '</p>',
  { status: 404, headers: HTML });
};

export class Link extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.head = {};   // formato do vídeo e do som, para quem chega no meio
    this.state = new Map();
    for (const ws of ctx.getWebSockets('v')) this.state.set(ws, { ...fresh(), moq: !!ws.deserializeAttachment()?.moq });
    // "p" é só para o player saber que a conexão está viva; a resposta sai sem acordar o objeto.
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair('p', 'p'));
    // Sem vídeo passando por aqui, o objeto dorme e acorda sem memória.
    ctx.blockConcurrencyWhile(async () => { this.moq = await ctx.storage.get('moq'); });
  }

  // ---------- canal do MoQ

  /** Devolve o canal desta transmissão, criando na primeira vez. Sem ele, o vídeo vai por aqui. */
  channel() { return this.making ??= this.create().finally(() => { this.making = undefined; }); }

  async create() {
    if (this.moq || !this.env.MOQ) return this.moq;
    try {
      const r = await fetch(MOQ + this.env.CONTA + '/moq/relays', {
        method: 'POST', body: JSON.stringify({ name: 'live' }), signal: AbortSignal.timeout(8000),
        headers: { authorization: 'Bearer ' + this.env.MOQ, 'content-type': 'application/json' } });
      const { result } = await r.json(), keys = result.issuers[0].cloudflare_tokens;
      const pub = keys.find(k => k.operations.includes('publish')).secret, sub = keys.find(k => !k.operations.includes('publish')).secret;
      this.moq = { id: result.uid, pub, sub, on: false };
      await this.ctx.storage.put('moq', this.moq);
      if (this.ended) await this.forget();   // acabou enquanto o canal era criado
    } catch (e) { console.warn('moq', e); }
    return this.moq;
  }

  /** Apaga tudo o que é desta transmissão. O canal que não puder ser apagado agora fica para depois. */
  async forget() {
    const id = this.moq?.id ?? await this.ctx.storage.get('sobra');
    this.moq = undefined;
    await this.ctx.storage.deleteAll();
    await this.ctx.storage.deleteAlarm();
    if (!id) return;
    try {
      const r = await fetch(MOQ + this.env.CONTA + '/moq/relays/' + id, { method: 'DELETE', signal: AbortSignal.timeout(8000), headers: { authorization: 'Bearer ' + this.env.MOQ } });
      if (r.ok || r.status === 404) return;
    } catch {}
    await this.ctx.storage.put('sobra', id);
    await this.ctx.storage.setAlarm(Date.now() + 600000);
  }

  /** O que o player precisa para receber pelo MoQ. 'k' = a entrada do canal; 'v' = 1 se o vídeo
   *  dele não vai por aqui. */
  offer(ws) {
    try { ws.send(JSON.stringify({ t: 'moq', k: this.moq?.on ? this.moq.sub : undefined, v: this.state.get(ws)?.moq ? 1 : 0 })); } catch {}
  }

  /** Muda por onde o vídeo chega a este espectador. */
  route(ws, moq) {
    if (!!this.state.get(ws)?.moq === moq) return;
    this.state.set(ws, { ...fresh(), moq });
    ws.serializeAttachment({ moq });
    this.count();
    if (!moq) this.begin(ws);
  }

  // ---------- o que o Worker pergunta

  async info() {
    if (this.up()) return { live: true };
    const all = await this.ctx.storage.get(['key', 'url']);
    return { live: all.has('key'), url: all.get('url') };
  }

  photo() { return this.ctx.storage.get('photo'); }
  alive() { return true; }

  /** Versões antigas (até a 1.9.2) registram aqui o endereço do túnel delas. */
  async save(url) {
    const { live, url: current } = await this.info();
    if (live || current) return current === url;
    await this.ctx.storage.put('url', url);
    await this.ctx.storage.setAlarm(Date.now() + DAY);
    return true;
  }

  /** A página do player (objeto PAGINA), publicada junto com o Worker. */
  page() { return this.ctx.storage.get('page'); }
  setPage(html) { return this.ctx.storage.put('page', html); }

  // ---------- conexões

  up() { return this.ctx.getWebSockets('up').find(w => w.readyState === 1); }
  viewers() { return this.ctx.getWebSockets('v').filter(w => w.readyState === 1); }

  async fetch(request) {
    const [client, server] = Object.values(new WebSocketPair());
    if (request.headers.get('x-blay-key')) {
      // Só quem criou o código volta para ele; outro aparelho recebe "em uso" e sorteia outro.
      const key = request.headers.get('x-blay-key');
      const all = await this.ctx.storage.get(['key', 'url']);
      if (all.has('url') || all.has('key') && all.get('key') !== key) return new Response('em uso', { status: 409 });
      if (!all.has('key')) await this.ctx.storage.put('key', key);
      await this.ctx.storage.setAlarm(Date.now() + DAY);
      for (const old of this.ctx.getWebSockets('up')) try { old.close(1012, 'outra conexao'); } catch {}
      this.head = {};
      this.ctx.acceptWebSocket(server, ['up']);
      this.count(server);
      // Versões até a 2.0.1 não pedem: para elas, tudo continua por aqui.
      if (request.headers.get('x-blay-moq')) {
        if (this.moq) this.moq.on = false;
        this.ctx.waitUntil(this.channel().then(m => { if (m) try { server.send('m' + m.pub); } catch {} }));
      } else if (this.moq) this.moq.on = false;
    } else {
      if (!this.up()) return new Response(null, { status: 503 });
      this.ctx.acceptWebSocket(server, ['v']);
      const s = fresh();
      this.state.set(server, s);
      // Quem entende MoQ tenta primeiro por lá e avisa se precisar deste caminho.
      s.moq = !!this.moq?.on && new URL(request.url).searchParams.has('moq');
      server.serializeAttachment({ moq: s.moq });
      this.offer(server);
      this.count();
      if (!s.moq) this.begin(server);
    }
    return new Response(null, { status: 101, webSocket: client });
  }

  /** Começa a mandar o vídeo por aqui a este espectador. */
  begin(ws) {
    for (const part of [this.head.cfg, this.head[1], this.head[2]]) if (part) ws.send(part);
    this.ask(this.head.cfg ? 'k' : 'h');
  }

  tell(text) { try { this.up()?.send(text); } catch {} }

  /** "k" = manda um quadro completo; "h" = manda também o formato. No máximo dois por segundo. */
  ask(what) {
    const now = Date.now();
    if (what === this.asked && now - this.askedAt < 500) return;
    this.asked = what;
    this.askedAt = now;
    this.tell(what);
  }

  count(up = this.up()) {
    const all = this.viewers(), text = '{"t":"n","n":' + all.length + '}';
    try {
      // Quantos precisam do vídeo por aqui: com zero, o programa nem manda.
      if (this.moq) up?.send('w' + all.filter(ws => !this.state.get(ws)?.moq).length);
      up?.send('n' + all.length);
    } catch {}
    for (const ws of all) try { ws.send(text); } catch {}
  }

  webSocketMessage(ws, m) {
    if (this.ctx.getTags(ws)[0] === 'up') return this.fromStreamer(ws, m);
    const s = this.state.get(ws);
    if (!s || typeof m !== 'string') return;
    if (m[0] === 'a') s.acked = +m.slice(1) || 0;
    else if (m === 'k') this.ask('k');
    else if (m === 'm0' || m === 'm1' && this.moq) this.route(ws, m === 'm1');
    // A internet dele não acompanha o MoQ: quanto do vídeo consegue passar, em %.
    else if (/^s\d{1,3}$/.test(m)) this.tell('v' + m.slice(1));
  }

  async fromStreamer(up, m) {
    if (typeof m === 'string') {
      if (m === '{"t":"end"}') {
        for (const ws of this.viewers()) try { ws.send(m); ws.close(1000); } catch {}
        this.ended = true;
        up.close(1000);
        await this.forget();
        return;
      }
      if (m === 'M1' || m === 'M0') {   // o programa entrou no canal, ou saiu
        if (!this.moq) return;
        this.moq.on = m === 'M1';
        await this.ctx.storage.put('moq', this.moq);
        for (const ws of this.viewers()) { if (!this.moq.on) this.route(ws, false); this.offer(ws); }
        return;
      }
      // Formato novo: todos recomeçam de um quadro completo.
      this.head = { cfg: m, 2: this.head[2] };
      for (const s of this.state.values()) { if (s.moq) continue; s.wait = true; s.asked = true; s.sent = s.acked = 0; }
      return this.video(m);
    }
    const d = new DataView(m), kind = d.getUint8(0);
    if (kind === 1 || kind === 2) { this.head[kind] = m; return this.video(m); }
    if (kind === 9) return m.byteLength > 1 ? this.ctx.storage.put('photo', m.slice(1)) : this.ctx.storage.delete('photo');
    if (kind !== 5) return;

    // Pacote: 5, sinais (1 = começa em um quadro completo, 2 = tem vídeo), instante do último quadro.
    const flags = d.getUint8(1), key = flags & 1, time = Number(d.getBigUint64(2));
    if (flags & 2) up.send('a' + time);
    if (!this.head.cfg) return this.ask('h');
    const now = Date.now();
    let slow = 0;
    for (const [ws, s] of this.state) {
      if (ws.readyState !== 1) { this.state.delete(ws); continue; }
      if (s.moq) continue;
      if (s.sent - s.acked > SLOW) slow++;
      if (!s.wait && s.sent - s.acked > MAX_LAG) { s.wait = true; s.since = now; s.asked = false; this.tell('d'); }
      if (s.wait) {
        if (s.sent > s.acked) {   // espera chegar o que estava a caminho
          if (now - (s.since ??= now) > DEAD) { this.state.delete(ws); try { ws.close(1013); } catch {} this.count(); }
          continue;
        }
        if (!key) { if (!s.asked) { s.asked = true; this.ask('k'); } continue; }
        s.wait = s.asked = false;
        s.since = undefined;
        s.acked = time;   // conta a partir daqui; quem nunca confirmar nada também fica atrasado
      }
      if (flags & 2) s.sent = time;
      try { ws.send(m); } catch { this.state.delete(ws); }
    }
    if (slow && now - (this.slowAt ?? 0) > 1000) { this.slowAt = now; this.tell('l' + slow); }
  }

  /** Só para quem recebe o vídeo por aqui. */
  video(m) { for (const ws of this.viewers()) if (!this.state.get(ws)?.moq) try { ws.send(m); } catch {} }

  webSocketClose(ws) { return this.left(ws); }
  webSocketError(ws) { return this.left(ws); }

  async left(ws) {
    try { ws.close(); } catch {}
    if (this.ctx.getTags(ws)[0] === 'v') { this.state.delete(ws); return this.count(); }
    if (this.ended || this.up()) return;
    // Quem transmite perdeu a internet: os espectadores tentam de novo, e o código espera um pouco.
    for (const v of this.viewers()) try { v.close(1012); } catch {}
    this.state.clear();
    await this.ctx.storage.setAlarm(Date.now() + AWAY);
  }

  async alarm() {
    if (this.up()) return this.ctx.storage.setAlarm(Date.now() + DAY);
    await this.forget();
  }
}

const fresh = () => ({ wait: true, asked: true, sent: 0, acked: 0 });

let player, playerAt = 0;
async function playerPage(env) {
  if (!player || Date.now() - playerAt > 300000) {
    player = await env.LINK.get(env.LINK.idFromName('PAGINA')).page() ?? player;
    playerAt = Date.now();
  }
  return player;
}

/** O endereço de uma versão antiga já existe? Na dúvida, sim. */
async function exists(host) {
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
    const { method } = request;
    // O programa pergunta aqui se os servidores estão disponíveis; passa pelo mesmo caminho do vídeo.
    if (path === '/ESTADO') return new Response(await env.LINK.get(env.LINK.idFromName('ESTADO')).alive() ? 'blaylive' : '', { headers: { 'cache-control': 'no-store' } });
    // Só existe durante a publicação de um player novo: fora dela, PUBLICAR não está configurado.
    if (path === '/PAGINA' && method === 'PUT' && env.PUBLICAR && request.headers.get('x-blay-publish') === env.PUBLICAR) {
      await env.LINK.get(env.LINK.idFromName('PAGINA')).setPage(await request.text());
      return new Response('ok');
    }
    const [, code, part] = path.match(PATH) ?? [];
    if (!code) return note(request, ['BlayLive', 'Abra o link completo que você recebeu.'], ['BlayLive', 'Open the full link you received.']);
    const link = env.LINK.get(env.LINK.idFromName(code));

    if (part === 'UP' || part === 'WS') {
      if (request.headers.get('upgrade')?.toLowerCase() !== 'websocket') return new Response(null, { status: 426 });
      if ((part === 'UP') !== /^[0-9a-f]{32}$/.test(request.headers.get('x-blay-key') ?? '')) return new Response(null, { status: 400 });
      return link.fetch(request);
    }
    if (method === 'PUT' && !part) {
      const url = (await request.text()).trim();
      // Só aceita transmissões do BlayLive: não serve para encurtar qualquer site.
      if (url.match(OLD)?.[1] !== code) return new Response('endereço inválido', { status: 400 });
      return await link.save(url) ? new Response('ok') : new Response('código em uso', { status: 409 });
    }
    if (method !== 'GET' && method !== 'HEAD') return new Response(null, { status: 405 });
    if (part) {
      const photo = await link.photo();
      return photo ? new Response(photo, { headers: { 'content-type': 'image/jpeg', 'cache-control': 'no-store' } }) : new Response(null, { status: 404 });
    }

    const { live, url } = await link.info();
    if (live) return new Response(await playerPage(env), { headers: HTML });
    if (!url) return note(request, ['Nada no ar por aqui', 'Este link não existe ou a transmissão já acabou.'], ['Nothing live here', 'This link does not exist or the stream has ended.']);
    if (await exists(new URL(url).hostname)) return new Response(null, { status: 302, headers: { location: url, 'cache-control': 'no-store' } });
    return note(request, ['O BlayLive de quem transmite está desatualizado', 'Peça para atualizar o programa e mandar um link novo.'], ['The streamer is using an old BlayLive', 'Ask them to update the app and send a new link.']);
  },
};
