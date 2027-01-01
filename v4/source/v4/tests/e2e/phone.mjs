// Thử trang điều khiển trên iPhone và iPad giả lập, với một máy đích giả: hình là canvas gửi qua
// WebRTC thật ngay trong trình duyệt, thao tác nhận ở kênh dữ liệu rồi tác động lên hình đó.
// Chạy: NODE_PATH=$(npm root -g) node tests/e2e/phone.mjs [iphone|ipad] [thư mục ảnh chụp]
import { createRequire } from 'node:module';
import assert from 'node:assert/strict';
import http from 'node:http';
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
const { chromium, devices } = createRequire(import.meta.url)('playwright');

const web = process.env.WEB_DIR || fileURLToPath(new URL('../../web/', import.meta.url));
const which = process.argv[2] || 'iphone', shots = process.argv[3];
const kinds = { iphone: devices['iPhone 15 Pro'], ipad: { ...devices['iPad Pro 11 landscape'], viewport: { width: 1210, height: 834 } }, pc: {} };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/* ---- máy đích giả ---- */
const original = { w: 2560, h: 1080 };
const pc = {
  size: { ...original }, second: { x: 2560, y: 0, w: 1280, h: 1024 }, mon: 0, app: null, held: 0, front: null, gone: false, locked: false,
  cursor: [300, 300], caret: null, focus: 'other', scroll: 'yes', offset: 0, scrolls: true,
  events: [], calls: [], update: { current: '4.2.0', state: 'idle' }, refuse: '', view: 0, sessions: 0,
};
const display = () => ({ id: 'd1', name: 'LG', primary: true, x: 0, y: 0, width: pc.size.w, height: pc.size.h, pixelWidth: pc.size.w, pixelHeight: pc.size.h, refreshRate: 60, isVirtual: false });
const other = () => ({ ...display(), id: 'd2', name: 'Phụ', primary: false, x: pc.second.x, y: 0, width: 1280, height: 1024, pixelWidth: 1280, pixelHeight: 1024 });
const status = () => ({ remoteUnlock: pc.unlock || false, name: 'may-dich', platform: 'windows', codecs: ['H264', 'H265'], supportsQualityMode: true, update: pc.update, displays: [display(), other()] });
const screens = () => [[0, 0, pc.size.w, pc.size.h], [pc.second.x, 0, 1280, 1024]];
function view(q) {
  if (pc.locked) return { locked: true, lock: pc.lock || '' };
  const app = +q.get('app'), at = Math.min(+q.get('mon'), 1), screen = screens()[at], out = { monitors: 2, mon: at, screen, area: screen };
  if (app && pc.gone) out.gone = true;
  else if (app) Object.assign(out, { app, area: pc.app || [200, 100, 800, 600], held: pc.held === app, front: pc.front });
  const share = ([x, y]) => [(x - out.area[0]) / out.area[2], (y - out.area[1]) / out.area[3]];
  if (q.get('cursor') === '1') out.cursor = share(pc.cursor);
  if (q.get('caret') === '1') out.caret = pc.caret && share(pc.caret);
  return out;
}
let page;
const scene = () => page.evaluate((s) => { window.scene = s; }, { w: pc.size.w, h: pc.size.h, offset: pc.offset, mon: pc.mon }).catch(() => {});
function input(body) {
  const { mon, area, events } = JSON.parse(body), [x, y, w, h] = area.split(',').map(Number);
  for (const e of events) {
    if (e.t === 'move') pc.cursor = e.at = [Math.round(x + e.x * w), Math.round(y + e.y * h)];
    if (e.t === 'wheel' && pc.scrolls) { pc.offset -= e.dy; scene(); }
    pc.events.push({ ...e, mon });
  }
  return pc.refuse;
}
const json = (o, code = 200) => ({ status: code, contentType: 'application/json', body: JSON.stringify(o) });
async function answer(route) {
  const r = route.request(), u = new URL(r.url()), p = u.pathname, body = r.postData() || '';
  const give = (o) => route.fulfill(o).catch(() => {});
  if (p === '/api/view' && pc.dead) return give(json({ error: 'Phần công cụ trên máy đích chưa chạy.' }, 503));
  if (p === '/api/view') {
    for (const end = Date.now() + 2000; ;) {
      const v = view(u.searchParams), tag = JSON.stringify(v).split('').reduce((a, c) => (a * 31 + c.charCodeAt(0)) | 0, 7).toString(16);
      if (tag !== u.searchParams.get('tag') || Date.now() > end) { pc.view++; return give(json({ ...v, tag })); }
      await sleep(25);
    }
  }
  pc.calls.push(`${r.method()} ${p}${u.search} ${body.slice(0, 200)}`.trim());
  if (p === '/api/status') return give(json(status()));
  if (p === '/api/displays/d2/modes') return give(json([{ width: 1280, height: 1024 }]));
  if (p.endsWith('/modes')) return give(json([{ width: 1920, height: 1080 }, { width: 1600, height: 900 }, { width: 2560, height: 1080 }]));
  if (p.endsWith('/mode')) {
    const m = JSON.parse(body);
    pc.size = m.restore ? { ...original } : { w: m.width, h: m.height };
    scene();
    return give(json(display()));
  }
  if (/^\/api\/sessions\/[^/]+\/display$/.test(p)) { pc.mon = JSON.parse(body).displayId === 'd2' ? 1 : 0; scene(); return give({ status: 204 }); }
  if (p.startsWith('/api/sessions/')) return give(json({}));
  if (p === '/api/input') { const why = input(body); return give(why ? json({ error: why }, 409) : { status: 204 }); }
  if (p === '/api/focus') return give(json(pc.focus));
  if (p === '/api/scroll') return give(json(pc.scroll));
  if (p === '/api/shortcuts') return give(json([]));
  if (p === '/api/voice') return give(json({ ready: false }));
  if (p === '/api/display') {
    if (r.method() === 'GET') return give(json({ now: pc.size, list: [{ w: 2560, h: 1080, best: true }, { w: 1920, h: 1080 }, { w: 1600, h: 900 }, { w: 1280, h: 720 }] }));
    const b = JSON.parse(body);
    if (b.do === 'try') { pc.size = { w: b.w, h: b.h }; scene(); }
    return give({ status: 204 });
  }
  if (p === '/api/apps') {
    if (r.method() === 'GET') return give(json([{ id: 7, app: 'Chrome', exe: 'chrome', title: 'Trang mới' }, { id: 9, app: 'Claude', exe: 'claude', title: 'Phiên làm việc' }]));
    const b = JSON.parse(body);
    if (b.do === 'open') { pc.held = b.id; pc.app = [200, 100, Math.round(b.w * b.wide), Math.round(b.h * b.wide)]; } else if (b.do === 'close') pc.held = 0;
    return give({ status: 204 });
  }
  if (p === '/api/unlock') { pc.locked = false; return give({ status: 204 }); }
  if (p === '/api/photo') return give(pc.refuse ? json({ error: pc.refuse }, 409) : { status: 204 });
  if (p === '/api/update/install') { pc.update = { current: '4.2.0', state: 'downloading', available: '4.3.0', progress: 0.4 }; return give(json({ ok: true, update: pc.update })); }
  return give(json({ error: 'not found' }, 404));
}
function fakePeer() {
  const real = window.fetch.bind(window);
  window.scene = { w: 2560, h: 1080, offset: 0 };
  window.fetch = async (url, init) => {
    if (url !== '/api/offer') return real(url, init);
    window.offers = (window.offers || 0) + 1;
    window.offered = JSON.parse(init.body);
    window.peer?.close();
    const peer = window.peer = new RTCPeerConnection({ iceServers: [] }), c = document.createElement('canvas'), x = c.getContext('2d');
    let n = 0;
    const draw = () => {
      const s = window.scene;
      if (s.mon) { if (c.width !== 1280) { c.width = 1280; c.height = 1024; } x.fillStyle = '#245'; x.fillRect(0, 0, 1280, 1024); x.fillStyle = '#fff'; x.fillText(n++, 9, 20); return; }
      if (c.width !== s.w || c.height !== s.h) { c.width = s.w; c.height = s.h; }
      x.fillStyle = '#1e2a38'; x.fillRect(0, 0, c.width, c.height);
      x.fillStyle = '#f4f4f0'; x.fillRect(200, 100, c.width - 400, c.height - 200);
      x.fillStyle = '#222'; x.font = '26px sans-serif';
      for (let i = 0; i < 40; i++) { const y = ((i * 40 - s.offset) % 1600 + 1600) % 1600 + 100; if (y > 110 && y < c.height - 110) x.fillText('Dòng chữ số ' + i + ' trong tài liệu đang mở, '.repeat(1 + i % 3), 240, y); }
      x.fillStyle = '#4fd1a5'; x.fillRect(200, 100, c.width - 400, 10);
      x.fillStyle = n++ % 2 ? '#333' : '#343434'; x.fillRect(0, 0, 4, 4);
    };
    draw(); const timer = setInterval(draw, 33);
    peer.addEventListener('connectionstatechange', () => { if (peer.connectionState === 'closed') clearInterval(timer); });
    const stream = c.captureStream(30);
    peer.ondatachannel = ({ channel }) => {
      if (channel.label !== 'input') return;
      window.channel = channel;
      channel.onmessage = async ({ data }) => { if (typeof data !== 'string') (window.native ||= []).push(new Uint8Array(data)[0]); if (typeof data === 'string' && data.startsWith('hr:')) { const why = await window.pcInput(data.slice(3)); if (why) channel.send('hr-error:' + why); } };
    };
    await peer.setRemoteDescription({ type: 'offer', sdp: JSON.parse(init.body).sdp });
    peer.addTrack(stream.getVideoTracks()[0], stream);
    await peer.setLocalDescription(await peer.createAnswer());
    if (peer.iceGatheringState !== 'complete') await new Promise((done) => (setTimeout(done, 1500), peer.addEventListener('icegatheringstatechange', () => { if (peer.iceGatheringState === 'complete') done(); })));
    return new Response(JSON.stringify({ sessionID: 's' + window.offers, sdp: peer.localDescription.sdp }), { headers: { 'Content-Type': 'application/json' } });
  };
}

/* ---- trình duyệt ---- */
const files = http.createServer(async (req, res) => {
  const p = new URL(req.url, 'http://x').pathname, first = p.split('/')[1];
  const file = p === '/' || first === 'display' ? 'index.html' : first === 'viewer' ? 'viewer.html' : p.slice(1);
  try {
    res.setHeader('Content-Type', { '.js': 'text/javascript', '.html': 'text/html', '.css': 'text/css', '.png': 'image/png' }[path.extname(file)] || 'application/octet-stream');
    res.end(await readFile(path.join(web, file)));
  } catch { res.writeHead(404).end(); }
}).listen(0, '127.0.0.1');
await new Promise((r) => files.once('listening', r));
const origin = `http://127.0.0.1:${files.address().port}`;
const browser = await chromium.launch({ args: ['--disable-features=WebRtcHideLocalIpsWithMdns'] });
const context = await browser.newContext({ ...kinds[which], deviceScaleFactor: 1 });
await context.addInitScript(fakePeer);
await context.route('**/api/**', answer);
await context.exposeFunction('pcInput', input);
page = await context.newPage();
const faults = [];
page.on('pageerror', (e) => faults.push(String(e)));
page.on('console', (m) => { if (m.type() === 'error' && !/404|Failed to load/.test(m.text())) faults.push(m.text()); });
const cdp = await context.newCDPSession(page);
const touch = (type, ...points) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints: points.map(([x, y], id) => ({ x, y, id })) });
async function drag(from, to, { steps = 8, ms = 16, hold = 0, end = true } = {}) {
  const at = (k) => from.map(([x, y], i) => [x + (to[i][0] - x) * k, y + (to[i][1] - y) * k]);
  await touch('touchStart', ...from);
  await sleep(hold);
  for (let i = 1; i <= steps; i++) { await touch('touchMove', ...at(i / steps)); await sleep(ms); }
  if (end) { await sleep(90); await touch('touchEnd'); }
}
async function tap(x, y) { await touch('touchStart', [x, y]); await sleep(30); await touch('touchEnd'); }
const until = async (what, run, ms = 5000) => { for (const end = Date.now() + ms; ;) { const v = await run(); if (v) return v; if (Date.now() > end) { await shot('loi'); throw new Error('không thấy: ' + what + '\n' + JSON.stringify(pc.events.slice(-6)) + '\n' + pc.calls.slice(-6).join('\n') + '\n' + faults.join('\n') + '\n' + await page.evaluate(() => JSON.stringify([window.offers, window.peer?.connectionState, window.peer?.iceConnectionState, window.peer?.signalingState, window.peer?.iceGatheringState, document.getElementById('stateTitle')?.textContent, document.getElementById('stateText')?.textContent, document.getElementById('screen')?.readyState]))); } await sleep(30); } };
const take = () => pc.events.splice(0);
const shot = async (name) => { if (shots) await page.screenshot({ path: path.join(shots, `${which}-${name}.png`) }); };
const shown = (id) => page.evaluate((i) => { const e = document.getElementById(i); return !!e && e.getClientRects().length > 0; }, id);
const box = () => page.evaluate(() => { const v = document.getElementById('view').getBoundingClientRect(), s = document.getElementById('stage').getBoundingClientRect(), p = document.getElementById('screen').getBoundingClientRect(); return { x: v.x, y: v.y, w: v.width, h: v.height, stage: [s.x, s.y, s.width, s.height], video: [p.x, p.y, p.width, p.height] }; });
const message = () => page.evaluate(() => { const m = document.getElementById('msg'); return m.hidden ? '' : m.textContent; });
const button = (text, scope = 'body') => page.locator(`${scope} button:visible, ${scope} label.btn:visible`).filter({ hasText: text }).first();
const press = async (text, scope) => { await button(text, scope).tap(); };
const calls = (re) => pc.calls.filter((c) => re.test(c));
const step = async (name, run) => { if (process.env.ONLY && !new RegExp(process.env.ONLY + '|^Nối').test(name)) return; const from = Date.now(); await run(); console.log(`ok  ${name} (${Date.now() - from} ms)`); };
const live = () => until('hình', async () => !(await shown('state')) && page.evaluate(() => document.getElementById('screen').videoWidth > 0));

try {
  if (which === 'pc') {
    await page.goto(origin + '/display/d1?x=1');
    await until('trang cho máy tính', () => page.url().includes('/viewer/d1?x=1'));
    await until('hình', () => page.evaluate(() => document.getElementById('screen')?.videoWidth > 0));
    await page.goto(origin + '/?kieu=cu');
    await live();
    await shot('kieu-cu');
  } else {
    await step('Nối và về 1920 × 1080', async () => {
      await page.goto(origin + '/');
      await live();
      assert.equal(calls(/POST .*\/mode .*1920/).length, 1);
      await until('khung 1920 × 1080', async () => Math.abs((await box()).w / (await box()).h - 16 / 9) < 0.01);
      assert.equal(await page.evaluate(() => window.offers), 1, 'chỉ nối một lần');
      assert.equal(await page.evaluate(() => window.offered.showCursor), false);
      await shot('1-vao');
    });
    await step('Chạm để bấm', async () => {
      const b = await box();
      take();
      await tap(b.x + b.w / 4, b.y + b.h / 2);
      await until('bấm', () => pc.events.some((e) => e.t === 'up'));
      const ev = take();
      assert.deepEqual(ev.map((e) => e.t), ['move', 'down', 'up']);
      assert.ok(Math.abs(ev[0].at[0] - 480) < 8 && Math.abs(ev[0].at[1] - 540) < 8, String(ev[0].at));
    });
    await step('Giữ để bấm chuột phải', async () => {
      const b = await box();
      await sleep(450); take();
      await touch('touchStart', [b.x + b.w / 2, b.y + b.h / 2]); await sleep(620);
      assert.match(await message(), /chuột phải/);
      await touch('touchEnd');
      await until('chuột phải', () => pc.events.some((e) => e.t === 'up' && e.b === 2));
    });
    await step('Kéo một ngón để cuộn', async () => {
      const b = await box(), x = b.x + b.w / 2, y = b.y + b.h * 0.7;
      await sleep(450); take(); pc.offset = 0;
      await drag([[x, y]], [[x, y - b.h * 0.4]]);
      await until('cuộn', () => pc.events.some((e) => e.t === 'wheel'));
      await sleep(200);
      const ev = take();
      assert.equal(ev[0].t, 'move'); assert.ok(pc.offset > 100, 'cuộn xuống ' + pc.offset);
      assert.ok(ev.filter((e) => e.t === 'wheel').every((e) => e.ms >= 16 && e.ms <= 80));
    });
    await step('Bấm đúp, giữ rồi rê để phóng', async () => {
      const a = await box(), x = a.x + a.w / 2, y = a.y + a.h / 2;
      await sleep(450); take();
      await tap(x, y); await sleep(60);
      await drag([[x, y]], [[x, y - 160]]);
      const b = await box();
      if (which === 'iphone') assert.ok(b.w > a.w * 1.5, `${a.w} -> ${b.w}`);
      assert.equal(pc.events.filter((e) => e.t === 'wheel').length, 0);
      await shot('2-phong');
    });
    await step('Hai ngón: chụm và cuộn', async () => {
      const a = await box(), cx = a.stage[0] + a.stage[2] / 2, cy = a.stage[1] + a.stage[3] / 2;
      await sleep(300);
      await drag([[cx - 40, cy], [cx + 40, cy]], [[cx - 120, cy], [cx + 120, cy]]);
      const b = await box();
      assert.ok(b.w > a.w * 1.3, `${a.w} -> ${b.w}`);
      await sleep(300); take();
      await drag([[cx - 40, cy + 60], [cx + 40, cy + 60]], [[cx - 40, cy - 60], [cx + 40, cy - 60]]);
      await until('cuộn hai ngón', () => pc.events.some((e) => e.t === 'wheel' && e.dy < 0));
    });
    await step('Chưa biết có cuộn được không thì thử', async () => {
      const b = await box(), x = b.stage[0] + b.stage[2] / 2, y = b.stage[1] + b.stage[3] * 0.6;
      assert.ok(b.h > b.stage[3], 'hình đang cao hơn khung');
      pc.scroll = 'unknown'; pc.scrolls = true; await sleep(600); take();
      await drag([[x, y]], [[x, y - 150]], { steps: 40 }); await sleep(500);
      let n = await box();
      assert.ok(Math.abs(n.y - b.y) < 2, `cuộn được nên hình đứng yên: ${b.y} -> ${n.y}`);
      assert.ok(pc.events.filter((e) => e.t === 'wheel').length > 10);
      // Chỗ không cuộn được: sau một lúc thử thì dời hình. Kéo ngược chiều vì điều vừa học chỉ tính cho chiều kia.
      pc.scrolls = false; await sleep(600);
      const x2 = b.stage[0] + b.stage[2] * 0.15;
      await drag([[x2, y - 150]], [[x2, y]], { steps: 40 }); await sleep(500);
      n = await box();
      assert.ok(n.y > b.y + 40, `không cuộn được nên dời hình: ${b.y} -> ${n.y}`);
      pc.scroll = 'yes'; pc.scrolls = true;
    });
    await step('Bàn phím riêng tự hiện, gõ Telex', async () => {
      pc.focus = 'text'; await sleep(450); take();
      const b = await box();
      await tap(b.stage[0] + b.stage[2] / 2, b.stage[1] + b.stage[3] / 2);
      await until('bàn phím', () => shown('kb'));
      await sleep(300); take();
      pc.caret = [800, 900];
      for (const c of 'tieengs') await page.locator('#kb button').filter({ hasText: new RegExp(`^${c}$`) }).first().tap();
      await until('chữ', () => pc.events.length > 0); await sleep(300);
      let text = '';
      for (const e of take()) { if (e.t === 'text') text += e.s; else if (e.t === 'press' && e.keys[0] === 'backspace') text = text.slice(0, -(e.n || 1)); else throw new Error(JSON.stringify(e)); }
      assert.equal(text, 'tiếng');
      await shot('3-ban-phim');
      await page.locator('#hideMine').tap();
      await until('bàn phím đóng', async () => !(await shown('kb')));
      pc.focus = 'other'; pc.caret = null;
    });
    await step('Thanh nút, bảng Thêm', async () => {
      await page.locator('#more').tap();
      await until('bảng Thêm', () => shown('menu'));
      assert.match(await page.locator('#menuVer').textContent(), /4\.2\.0/);
      take(); await shot('4-them');
      await press('Windows', '#menu'); await until('phím Win', () => pc.events.some((e) => e.keys?.[0] === 'win'));
      await page.locator('#more').tap(); await press('Tùy chỉnh', '#menu'); await sleep(300); await shot('5-tuy-chinh');
      await press('Hình nhanh hơn', '#menu'); await until('đổi độ nét', () => calls(/\/stream .*"dataSaver":true/).length);
      await press('Hình nhanh hơn', '#menu');
      await press('Nghe tiếng', '#menu'); await until('nối lại có tiếng', () => page.evaluate(() => window.offered.audio === true));
      await press('Nghe tiếng', '#menu');
      await page.locator('#menu header button').tap(); await live();
    });
    await step('Chế độ chuột', async () => {
      await page.locator('#bar .mouse').tap(); await sleep(200); take();
      await until('con trỏ', () => page.evaluate(() => !document.getElementById('cursor').hasAttribute('hidden')));
      const from = [...pc.cursor], b = await box(), x = b.stage[0] + b.stage[2] / 2, y = b.stage[1] + b.stage[3] / 2;
      await drag([[x, y]], [[x + 60, y + 20]]); await sleep(200);
      await shot('6-chuot');
      assert.ok(pc.cursor[0] > from[0] + 15, `${from} -> ${pc.cursor} ${JSON.stringify([b, pc.events])}`);
      await shot('6-chuot');
      await page.locator('#bar .mouse').tap();
    });
    await step('Cỡ màn hình', async () => {
      if (which === 'ipad') await page.locator('#openSizes').tap(); else { await page.locator('#more').tap(); await press('Cỡ màn hình', '#menu'); }
      await until('các cỡ', () => page.locator('#sizes .fits button').count()); await shot('7-co');
      await press('1600 × 900', '#sizes');
      await until('đổi cỡ', () => pc.size.w === 1600);
      await until('báo đã đổi', () => shown('sized')); await shot('8-da-doi');
      assert.ok(calls(/\/mode .*1600.*sessionID/).length, 'nhân đổi cỡ để còn nhớ cỡ gốc');
      await page.locator('#sizedBack').tap(); await until('về cỡ cũ', () => pc.size.w === 1920); await sleep(600);
    });
    await step('Điều khiển riêng một ứng dụng', async () => {
      await page.locator('#openApps').tap();
      await until('danh sách', () => button('Claude', '#apps').count()); await sleep(200); await shot('9-ung-dung');
      await press('Claude', '#apps');
      await until('khung ứng dụng', async () => { const b = await box(); return pc.held === 9 && Math.abs(b.w - b.stage[2]) < 3; });
      await sleep(400);
      const b = await box(), k = b.w / pc.app[2];
      assert.ok(Math.abs(b.video[0] - (b.x - 200 * k)) < 2 && Math.abs(b.video[2] - 1920 * k) < 2, JSON.stringify(b));
      assert.match(await page.locator('#appActs').textContent(), /Phiên mới/);
      await shot('10-claude'); take();
      await tap(b.x + b.w / 2, b.y + b.h / 2); await until('bấm', () => pc.events.some((e) => e.t === 'up'));
      const at = take()[0].at;
      assert.ok(Math.abs(at[0] - (200 + pc.app[2] / 2)) < 4 && Math.abs(at[1] - (100 + pc.app[3] / 2)) < 4, String(at));
      pc.front = { id: 7, app: 'Chrome', exe: 'chrome', title: '' }; await until('ứng dụng khác lên trước', () => shown('front')); pc.front = null;
      pc.gone = true; await until('ứng dụng đóng', async () => /đã đóng/.test(await message())); pc.gone = false;
      await until('về cả màn hình', async () => Math.abs((await box()).w / (await box()).h - 16 / 9) < 0.01);
    });
    await step('Màn hình thứ hai', async () => {
      await page.locator('#more').tap(); await press('Màn khác', '#menu');
      await until('sang màn hai', () => pc.mon === 1); await until('khung', async () => Math.abs((await box()).w / (await box()).h - 1.25) < 0.01);
      const b = await box(); await sleep(450); take();
      await tap(b.x + b.w / 2, b.y + b.h / 2); await until('bấm', () => pc.events.some((e) => e.t === 'up'));
      assert.ok(Math.abs(take()[0].at[0] - 3200) < 8);
      await page.locator('#more').tap(); await press('Màn khác', '#menu'); await until('về màn một', () => pc.mon === 0); await sleep(1200);
      pc.size.w = 1920;
    });
    await step('Gửi ảnh, lỗi của máy đích', async () => {
      const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==', 'base64');
      const pick = page.locator('#bar .pick');
      await pick.setInputFiles({ name: 'a.png', mimeType: 'image/png', buffer: png });
      await until('đã dán', async () => /Đã dán ảnh/.test(await message()));
      pc.refuse = 'Ứng dụng đang mở không nhận ảnh';
      await pick.setInputFiles({ name: 'a.png', mimeType: 'image/png', buffer: png });
      await until('lý do', async () => (await message()) === pc.refuse);
      pc.refuse = 'Thao tác bị chặn'; const b = await box(); await tap(b.x + b.w / 2, b.y + b.h / 2);
      await until('lý do thao tác', async () => (await message()) === 'Thao tác bị chặn'); pc.refuse = '';
    });
    await step('Mất kết nối rồi tự nối lại', async () => {
      const n = await page.evaluate(() => window.offers);
      await page.evaluate(() => window.peer.close());
      await until('nối lại', () => page.evaluate((k) => window.offers > k, n), 15000); await live();
    });
    await step('Rời trang rồi quay lại', async () => {
      const hide = (on) => page.evaluate((h) => { Object.defineProperty(document, 'hidden', { configurable: true, get: () => h }); Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => (h ? 'hidden' : 'visible') }); document.dispatchEvent(new Event('visibilitychange')); }, on);
      pc.calls.length = 0; const n = await page.evaluate(() => window.offers);
      await hide(true); await until('đóng phiên', () => calls(/^DELETE \/api\/sessions/).length, 2500);
      pc.size = { ...original }; await scene();
      await hide(false); await live();
      assert.equal(await page.evaluate(() => window.offers), n + 1, 'nối lại đúng một lần');
      assert.equal(pc.size.w, 1920);
      await until('khung', async () => Math.abs((await box()).w / (await box()).h - 16 / 9) < 0.01);
    });
    await step('Máy khóa rồi mở', async () => {
      pc.locked = true; await page.evaluate(() => window.channel.send('session-locked'));
      await until('báo khóa', async () => /khóa/.test(await page.locator('#stateText').textContent()) && shown('state')); await shot('11-khoa');
      pc.locked = false; await live();
    });
    await step('Mở khóa bằng mật khẩu đã lưu', async () => {
      pc.locked = true; pc.lock = 'saved'; await page.evaluate(() => window.channel.send('session-locked'));
      await until('nút mở khóa', () => page.locator('#stateRetry:text-is("Mở khóa máy đích")').isVisible()); await shot('11-mo-khoa');
      await page.locator('#stateRetry').tap(); await live(); assert.equal(pc.locked, false); pc.lock = '';
    });
    await step('Màn hình khóa có phần Mở khóa', async () => {
      pc.unlock = true; await page.reload(); await live();
      pc.locked = true; await until('báo đang khóa', async () => /đang khóa/.test(await page.locator('#msg').textContent()));
      assert.equal(await shown('state'), false, 'vẫn xem được hình');
      await page.evaluate(() => { window.native = []; });
      await page.locator('#stage').tap();
      await until('nút chuột tới nhân', () => page.evaluate(() => window.native.includes(2) && window.native.includes(3)));
      await shot('13-go-o-man-khoa');
      pc.locked = false; await until('hết khóa', async () => !/đang khóa/.test(await page.locator('#msg').textContent())); pc.unlock = false;
    });
    await step('Phần công cụ từ chối hoặc không chạy thì bấm qua nhân', async () => {
      pc.unlock = true; await page.reload(); await live();
      await page.evaluate(() => { window.native = []; });
      pc.refuse = 'Task Manager đang chạy bằng quyền quản trị nên Windows chặn thao tác từ xa vào nó.';
      await page.locator('#stage').tap();
      await until('gửi lại qua nhân', () => page.evaluate(() => window.native.includes(2) && window.native.includes(3)));
      pc.unlock = false; await page.reload(); await live(); await page.evaluate(() => { window.native = []; });
      await page.locator('#stage').tap(); // máy không có phần Mở khóa thì chỉ báo lý do
      await until('báo cửa sổ quản trị', async () => /quyền quản trị/.test(await page.locator('#msg').textContent()));
      if (await page.evaluate(() => window.native.length)) throw new Error('đã gửi vào cửa sổ quản trị');
      pc.refuse = '';
      await page.evaluate(() => { window.native = []; }); pc.dead = true;
      await until('báo phần công cụ', async () => /Phần công cụ/.test(await page.locator('#msg').textContent()));
      await page.locator('#stage').tap();
      await until('vẫn bấm được', () => page.evaluate(() => window.native.includes(2)));
      pc.dead = false; await until('trở lại', async () => !/Phần công cụ/.test(await page.locator('#msg').textContent()));
    });
    await step('Báo bản mới', async () => {
      pc.update = { current: '4.2.0', state: 'available', available: '4.3.0' };
      await page.evaluate(() => window.channel.send('display-configuration-changed'));
      await until('thẻ bản mới', () => shown('up')); await shot('12-ban-moi');
      await page.locator('#upNow').tap(); await until('đang tải', async () => /40%/.test(await page.locator('#upText').textContent()));
    });
  }
  assert.deepEqual(faults, []);
  console.log('xong', which);
} finally {
  await browser.close();
  files.close();
}
