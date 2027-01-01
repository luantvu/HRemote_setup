// Trang điều khiển trên điện thoại và iPad: giao diện và cách thao tác của HRemote 2 và 3, chạy
// trên nhân mới. Cùng gốc với remote.html ở thư mục ngoài; hình và đường gửi thao tác ở link.js.
import { openLink, said, saidIn } from './link.js';

const $ = id => document.getElementById(id);
const stage = $('stage'), view = $('view'), video = $('screen');
const canvas = { width: 16, height: 9 }; // cỡ khung đang xem, theo điểm ảnh của máy đích
const touch = matchMedia('(pointer: coarse)').matches;
let area = '', app = null;
let mon = 0, monitors = 1, fast = localStorage.getItem('fast4') === '1', dragMode = false, mouseMode = localStorage.getItem('mouse') === '1';
let cx = 0, cy = 0;

/* ---- thông báo ---- */
let noteTimer;
function note(text, bad, keep) {
  clearTimeout(noteTimer);
  $('msg').textContent = text; $('msg').hidden = !text; $('msg').className = bad ? 'bad' : '';
  if (text && !keep) noteTimer = setTimeout(() => { $('msg').hidden = true; }, bad ? 6000 : 2500);
}

/* ---- phóng to, dời hình ---- */
let zoom = 1, panX = 0, panY = 0, scale = 1;
// Phần khung nằm ngoài thanh nút nổi. Hình vẫn vẽ tràn xuống dưới thanh, nhưng
// luôn dời được để không có chỗ nào bị thanh che mất.
let single = 0; // số hiệu cửa sổ khi hình chỉ gồm một ứng dụng
let coverW = 0, coverH = 0;
const stageW = () => stage.clientWidth - coverW, stageH = () => stage.clientHeight - coverH;
function measureDock() {
  const bar = $('bar').getBoundingClientRect(), s = stage.getBoundingClientRect(), side = bar.height > bar.width;
  coverW = bar.width && side ? Math.max(0, s.right - bar.left + 6) : 0;
  coverH = bar.width && !side ? Math.max(0, s.bottom - bar.top + 6) : 0;
}
function layout() {
  const W = stageW(), H = stageH();
  // Một ứng dụng thì luôn đầy bề ngang; cửa sổ không chịu thấp hơn thì kéo dọc để xem.
  const fit = single ? W / canvas.width : Math.min(W / canvas.width, H / canvas.height);
  scale = fit * zoom;
  const w = canvas.width * scale, h = canvas.height * scale;
  panX = w <= W ? (W - w) / 2 : Math.min(0, Math.max(W - w, panX));
  panY = h <= H ? (single ? 0 : (H - h) / 2) : Math.min(0, Math.max(H - h, panY));
  view.style.transform = `translate(${panX}px,${panY}px) scale(${scale})`;
  if ($('viewBtn')) $('viewBtn').lastChild.textContent = roomy() ? 'Vừa màn hình' : 'Phóng to';
  $('cursor').style.transform = `translate(${cx * canvas.width}px,${cy * canvas.height}px) scale(${.6 / scale})`;
  $('cursor').style.transformOrigin = '0 0';
  // Chỉ vẽ con trỏ trong chế độ chuột. SVG không có thuộc tính .hidden.
  $('cursor').toggleAttribute('hidden', !mouseMode || cx < 0 || cy < 0 || cx > 1 || cy > 1);
}
function zoomAt(x, y, z) {
  z = Math.min(8, Math.max(1, z));
  const k = z / zoom;
  panX = x - (x - panX) * k; panY = y - (y - panY) * k; zoom = z;
  layout();
}
const roomy = () => canvas.width * scale > stageW() + 1 || canvas.height * scale > stageH() + 1;
function pan(dx, dy) { const x = panX, y = panY; panX += dx; panY += dy; layout(); return panX !== x || panY !== y; }
let coasting = 0;
function coast(vx, vy) { // thả tay khi đang vuốt nhanh thì hình trôi thêm một đoạn
  let at = performance.now();
  const step = now => {
    const ms = Math.min(40, now - at); at = now;
    const moved = pan(vx * ms, vy * ms), k = Math.exp(-ms / 220); vx *= k; vy *= k;
    coasting = moved && Math.hypot(vx, vy) > .03 ? requestAnimationFrame(step) : 0;
  };
  cancelAnimationFrame(coasting); coasting = requestAnimationFrame(step);
}
// Kéo dọc chỉ phóng tới khi hình cao bằng khung, vì cao hơn nữa là bị khuất.
const fullZoom = () => Math.max(1, stageH() * zoom / (canvas.height * scale));
const taller = () => canvas.height * scale > stageH() + 1;

/* ---- cuộn: gộp theo khung hình, thả tay thì trôi tiếp ---- */
const wheel = { dx: 0, dy: 0, raf: 0, coast: 0 };
function scrollFinger(dx, dy) { // dx, dy là quãng ngón tay đi trên điện thoại
  // Nội dung đi gần bằng ngón tay dù hình đang phóng to hay thu nhỏ.
  const k = Math.min(6, Math.max(2, 1.2 / scale));
  wheel.dx -= dx * k; wheel.dy += dy * k;
  wheel.raf ||= requestAnimationFrame(flushWheel);
}
function flushWheel() {
  wheel.raf = 0;
  const dx = Math.trunc(wheel.dx), dy = Math.trunc(wheel.dy);
  wheel.dx -= dx; wheel.dy -= dy; // phần lẻ để dành, cuộn chậm không bị giật
  if (dx || dy) { sawRoll(); act({ t: 'wheel', dx, dy }); }
}
function coastWheel(vx, vy) {
  let at = performance.now();
  const step = now => {
    const ms = Math.min(40, now - at); at = now;
    scrollFinger(vx * ms, vy * ms);
    const k = Math.exp(-ms / 325); vx *= k; vy *= k;
    wheel.coast = Math.hypot(vx, vy) > .04 ? requestAnimationFrame(step) : 0;
  };
  wheel.coast = requestAnimationFrame(step);
}
function stopCoast() { // trả về true nếu đang trôi, để lần chạm chặn trôi không thành bấm
  const moving = !!(coasting || wheel.coast);
  cancelAnimationFrame(coasting); cancelAnimationFrame(wheel.coast); coasting = wheel.coast = 0;
  return moving;
}
// Vận tốc ngón tay, làm mượt qua khoảng 40 ms.
function track(o, x, y, at) {
  const ms = Math.max(1, at - o.at), k = Math.min(1, ms / 40), dx = x - o.lx, dy = y - o.ly;
  o.vx += (dx / ms - o.vx) * k; o.vy += (dy / ms - o.vy) * k;
  o.lx = x; o.ly = y; o.at = at;
  return [dx, dy];
}
const flung = (o, at) => at - o.at < 60 && Math.hypot(o.vx, o.vy) > .25;
new ResizeObserver(() => { measureDock(); layout(); if (typing) { readable(); reveal(true); } else if (fill && zoom === filled) { fillStage(); layout(); } refit(); }).observe(stage);

// Khi đang gõ, giữ chỗ nhập liệu nằm trong phần hình còn thấy.
let typing = false, follow = false, spot = null, before = null, glideTimer;
let quiet = false; // vừa di chuột: đừng kéo hình về chỗ nhập cho tới khi gõ tiếp
const chase = () => { follow = true; quiet = false; };
function glide() {
  view.classList.add('glide'); clearTimeout(glideTimer);
  glideTimer = setTimeout(() => view.classList.remove('glide'), 260);
}
function readable() { // phóng tới khi chữ trên máy đích đủ lớn để đọc
  if (single) return; // cửa sổ đã được thu theo khổ này
  const need = 864 / (canvas.width * scale / zoom);
  if (follow && zoom < need) { zoom = Math.min(8, need); layout(); }
}
function reveal(center) {
  if (!spot || !follow) return;
  const W = stageW(), H = stageH(), w = canvas.width * scale, h = canvas.height * scale;
  const x = panX + spot.x * w, y = panY + spot.y * h;
  const okX = x > W * .1 && x < W * .88, okY = y > H * .15 && y < H * .85;
  if (okX && okY && !center) return;
  if (center || !okX) panX = W * .4 - spot.x * w;
  if (center || !okY) panY = H * .6 - spot.y * h;
  glide(); layout();
}
function setTyping(on) {
  if (on === typing) return;
  typing = on;
  if (on) {
    before = { zoom, panX, panY }; chase();
    spot ||= inside({ x: cx, y: cy }) ? { x: cx, y: cy } : { x: .5, y: .5 };
    layout(); readable(); reveal(true); restart();
  } else {
    if (follow && before) ({ zoom, panX, panY } = before); // người dùng tự phóng thì giữ nguyên
    glide(); layout(); scrollTo(0, 0);
  }
}
// Bàn phím iPhone che mất nửa dưới; co ứng dụng theo phần còn nhìn thấy.
if (window.visualViewport) {
  const fitKeyboard = () => {
    const v = visualViewport;
    $('app').style.height = v.height + 'px'; $('app').style.top = v.offsetTop + 'px';
    $('app').style.setProperty('--app-h', v.height + 'px');
    $('app').classList.toggle('typing', innerHeight - v.height > 120);
  };
  visualViewport.addEventListener('resize', fitKeyboard); visualViewport.addEventListener('scroll', fitKeyboard); fitKeyboard();
}

/* ---- nhận hình ---- */
let tag = '', wake = () => {};
const sleep = ms => new Promise(r => { const t = setTimeout(r, ms); wake = () => { clearTimeout(t); r(); }; });
/* Khung đang xem là cả màn hình hoặc cửa sổ của một ứng dụng. Video luôn là cả màn hình, đặt lệch
   đi để chỉ phần trong khung hiện ra. */
function frame(at, [sx, sy, sw, sh]) {
  const [x, y, w, h] = at;
  canvas.width = w; canvas.height = h;
  Object.assign(view.style, { width: w + 'px', height: h + 'px' });
  Object.assign(video.style, { left: sx - x + 'px', top: sy - y + 'px', width: sw + 'px', height: sh + 'px' });
}
let screenNow = '';
function see(head) {
  if (head.app && head.app !== app?.id) return; // câu trả lời về ứng dụng vừa bỏ chọn
  monitors = head.monitors; mon = head.mon;
  if ((head.app || 0) !== single) { single = head.app || 0; zoom = 1; spot = null; before = null; }
  $('monBtn').hidden = monitors < 2;
  const grown = canvas.width !== head.area[2] || canvas.height !== head.area[3];
  if (area !== head.area.join() || screenNow !== head.screen.join()) { frame(head.area, head.screen); area = head.area.join(); screenNow = head.screen.join(); }
  // Trong chế độ chuột, con trỏ vẽ theo ngón tay ngay; vị trí từ máy đích về trễ hơn.
  if (head.cursor && performance.now() > steering) [cx, cy] = head.cursor;
  if (grown && !single && !typing) { zoom = 1; fillStage(); }
  layout();
  sawApp(head);
  if (typing && head.caret) { spot = { x: head.caret[0], y: head.caret[1] }; if (!quiet) reveal(false); }
}
let state = '';
/* Máy đích đang cập nhật tới đâu. */
let up = {}, upHidden = '', myVersion = '';
function showUpdate(u) {
  myVersion = u.current || myVersion;
  $('menuVer').textContent = 'HRemote ' + myVersion; updateBtn.show(myVersion);
  const s = { available: 'offer', downloading: 'download', verifying: 'install', installing: 'install', error: 'fail' }[u.state];
  up = { stage: s, version: u.available, percent: Math.round((u.progress || 0) * 100), note: u.error };
  const v = up.version || '', busy = s === 'download' || s === 'install';
  const text = { offer: `Máy đích có bản HRemote ${v}`, download: `Đang tải bản ${v}: ${up.percent}%`,
    install: `Đang cài bản ${v}. Hình tự hiện lại sau vài giây.`, fail: up.note || 'Chưa cập nhật được. Hãy thử lại sau.' }[s];
  $('up').hidden = !text || !busy && upHidden === s + v;
  if ($('upText').textContent !== (text || '')) $('upText').textContent = text || '';
  $('upBar').hidden = s !== 'download'; $('upBar').value = up.percent;
  $('upActs').hidden = busy; $('upNow').hidden = s === 'fail'; $('upLater').textContent = s === 'fail' ? 'Đóng' : 'Để sau';
}
async function updateNow() {
  note('Đang hỏi bản mới', false, true);
  try {
    await link.status();
    if (up.stage !== 'offer' && up.stage !== 'fail') { note(up.stage ? 'Máy đích đang cập nhật' : `Chưa có bản nào mới hơn ${myVersion}`); return; }
    upHidden = ''; note(''); await link.install();
  } catch (e) { note(e.detail || e.message || 'Chưa hỏi được máy đích. Hãy thử lại.', true); }
}
$('upNow').onclick = updateNow;
$('upLater').onclick = () => { upHidden = up.stage + (up.version || ''); $('up').hidden = true; };
// Hình bên dưới chặn touchstart, nên không để lần chạm vào nút lọt xuống đó.
for (const id of ['send', 'up', 'unlock', 'state', 'front', 'sized']) for (const t of ['touchstart', 'pointerdown', 'pointerup']) $(id).addEventListener(t, e => e.stopPropagation());
/* Khi chưa có hình để xem thì cả khung nói rõ đang chờ gì. Chỉ hụt một lần thì
   giữ hình cũ và báo nhỏ, để mạng chớp tắt không làm màn hình nhảy. */
const host = /^[a-z][a-z0-9-]*\./i.test(location.hostname) ? location.hostname.split('.')[0] : 'máy đích';
const stateIcons = { tap: 'M8 5v14l11-7z', load: 'M3 4h18v12H3zM8 20h8M12 16v4', lost: 'M2 2l20 20M8.5 16.4a5 5 0 0 1 7 0M5 12.9a10 10 0 0 1 5.2-2.7M12 20h.01M19 12.9a10 10 0 0 0-2-1.5M2 8.8a15 15 0 0 1 4.2-2.6M22 8.8A15 15 0 0 0 10.7 5', locked: 'M6 11h12v9H6zM8.5 11V7.5a3.5 3.5 0 0 1 7 0V11' };
let misses = 0;
function showState(kind, title, text) {
  $('state').hidden = !kind; $('app').classList.toggle('away', kind === 'load' || kind === 'lost' || kind === 'tap');
  if (!kind) return;
  $('stateIcon').setAttribute('d', stateIcons[kind]); $('stateTitle').textContent = title; $('stateText').textContent = text.charAt(0).toUpperCase() + text.slice(1);
  $('stateRetry').hidden = kind !== 'lost' && kind !== 'tap'; $('stateRetry').textContent = kind === 'tap' ? 'Xem hình' : 'Thử lại ngay';
  if (kind !== 'locked') openMenu(false);
}
$('stateRetry').onclick = () => { if (state === 'locked') return unlock(); link.tap(); restart(); };
/* Mật khẩu Windows đã lưu trên máy đích: lúc vừa vào thì máy đích tự gõ, còn đây là nút để gõ lại. */
let lock = '';
function showLock(now = '') {
  lock = now;
  const saved = now === 'saved' || now === 'failed', name = now === 'failed' ? 'Thử nhập lại mật khẩu đã lưu' : 'Mở khóa máy đích';
  $('unlock').hidden = !saved || state === 'locked'; $('unlock').textContent = name;
  if (state !== 'locked') return;
  $('stateRetry').hidden = !saved; $('stateRetry').textContent = name;
  const text = saved ? 'Máy đích đang khóa màn hình' : lockedText;
  if ($('stateText').textContent !== text) $('stateText').textContent = text;
}
async function unlock() {
  const all = [$('unlock'), $('stateRetry')];
  for (const b of all) b.disabled = true;
  note('Đang mở khóa máy đích', false, true);
  try {
    const r = await fetch('/api/unlock', { method: 'POST', signal: AbortSignal.timeout(55000) });
    note(r.ok ? 'Đã mở khóa' : await said(r), !r.ok, !r.ok);
  } catch { note('Chưa mở khóa được. Hãy thử lại.', true); }
  for (const b of all) b.disabled = false;
  restart();
}
$('unlock').onclick = unlock;
function setState(s, text) {
  if (s === 'lost') {
    if (++misses < 2 && state === 'ok') { note('Mất kết nối, đang thử lại', true, true); return; }
    note(''); showState('lost', 'Mất kết nối với ' + host, text);
  } else {
    if (misses) note('');
    misses = 0;
    if (s !== state) showState(s === 'locked' ? 'locked' : '', 'Chưa xem được ' + host, text);
  }
  state = s;
}
const lockedText = 'Máy đích đang khóa màn hình hoặc hiện hộp thoại quản trị. Cần mở trực tiếp trên máy đó, hoặc lưu sẵn mật khẩu trong phần Mở khóa của HRemote trên máy đó.';
function sawState(kind, text) {
  if (kind === 'ok') return setState('ok', '');
  if (kind === 'load') { state = ''; misses = 0; return showState('load', 'Đang vào ' + host, 'Thường mất một đến hai giây'); }
  if (kind === 'tap') { state = ''; return showState('tap', 'Chạm để xem hình', 'Trình duyệt đang chờ bạn chạm một lần, thường do chế độ nguồn điện thấp'); }
  if (kind === 'locked') return setState('locked', lockedText);
  if (kind === 'lost') misses = Math.max(misses, 1); // đã thôi tự thử, nên báo hẳn ra
  setState('lost', text || 'Kiểm tra Tailscale đang bật trên cả hai máy. HRemote vẫn đang tự thử lại.');
}
let cut = new AbortController();
function restart() { tag = ''; cut.abort(); cut = new AbortController(); wake(); } // hỏi lại ngay, không đợi câu đang chờ
const handheld = touch && guess() !== 'Máy tính'; // iPhone, iPad
let autoSize = localStorage.getItem('autosize') !== '0'; // máy đích về 1920 × 1080 khi đang điều khiển từ đây (borrow.go)
const wanted = () => `mon=${mon}&app=${app?.id || 0}&caret=${typing ? 1 : 0}&cursor=${mouseMode ? 1 : 0}`;
/* Màn hình khóa: có phần Mở khóa trên máy đích thì vẫn xem, chạm và gõ được. Tạm tắt gõ dấu, kẻo
   mật khẩu bị đổi chữ. */
let lockedViet = null;
function sawLock(text = 'Máy đích đang khóa. Chạm vào hình, mở Bàn phím rồi gõ mật khẩu.') {
  if (lockedViet !== null || !link.ready || !link.screen) return;
  lockedViet = viet; viet = false;
  link.lockScreen(true);
  frame(link.screen, link.screen); area = screenNow = ''; single = 0; zoom = 1; layout();
  dropMods(); resetLive(); endWord(); drawKeys(); showLang();
  note(text, false, true);
}
function leaveLock() {
  showLock();
  if (lockedViet === null) return;
  viet = lockedViet; lockedViet = null;
  link.lockScreen(false);
  resetLive(); endWord(); drawKeys(); showLang(); note('');
}
/* Hỏi máy đích đang xem khung nào, con trỏ và chỗ nhập ở đâu. Máy đích giữ câu hỏi tới khi có gì
   khác với lần trước (tag). Hình thì tự tới, xem link.js. */
async function loop() {
  for (;;) {
    if (document.hidden) { await sleep(1000); continue; }
    const mine = cut, want = wanted(), late = setTimeout(() => mine.abort(), 12000);
    try {
      const r = await fetch(`/api/view?${want}&tag=${tag}`, { signal: mine.signal, cache: 'no-store' });
      // Phần công cụ không chạy, vì nó vừa bị tắt hoặc chưa ai đăng nhập: nhân vẫn nhận chạm và gõ được.
      if (r.status === 503) sawLock('Phần công cụ trên máy đích chưa chạy. Vẫn chạm và gõ được, tạm thời không gõ dấu.');
      if (!r.ok) throw new Error(await said(r));
      const head = await r.json();
      if (want !== wanted()) { tag = ''; continue; } // vừa đổi màn, đổi ứng dụng
      tag = head.tag;
      if (head.locked) { showLock(head.lock); if (link.unlocks) sawLock(); await sleep(500); continue; }
      leaveLock();
      see(head); link.follow(head.screen);
      if (state === 'locked') { await sleep(300); if (state === 'locked') link.start(); } // vừa được mở khóa
    } catch {
      if (mine !== cut) continue;
      if (mine.signal.aborted) cut = new AbortController();
      tag = ''; await sleep(1000);
    } finally { clearTimeout(late); }
  }
}
document.addEventListener('visibilitychange', () => { if (!document.hidden) restart(); });

/* ---- gửi thao tác ----
   Đi trên một kênh giữ đúng thứ tự nên gửi liền nhau, không đợi lần trước về xong. */
let rolledAt = 0, lostAt = 0;
function push(...events) {
  for (const e of events) if (e.t === 'wheel') {
    // Máy đích rải đều quãng cuộn trong đúng chừng thời gian ngón tay đã đi.
    const now = performance.now(), since = now - rolledAt; rolledAt = now;
    e.ms = since > 200 ? 16 : Math.round(Math.min(80, Math.max(16, since)));
  }
  return link.send({ mon, area, events }).catch(e => {
    if (performance.now() - lostAt > 2000) { lostAt = performance.now(); refused(e.message); }
    throw e;
  });
}
const refused = why => { note(why, true); resetLive(); };
/* ---- đo độ mượt của từng cú vuốt, ngay trên máy thật ---- */
let meter = null, metering = localStorage.getItem('meter') === '1';
const middle = a => a.length ? [...a].sort((x, y) => x - y)[a.length >> 1] : 0;
function sawRoll() {
  if (!metering) return;
  const now = performance.now();
  if (!meter) { meter = { from: now, first: 0, at: [], work: [] }; setTimeout(endMeter, 500); }
  meter.last = now;
}
// Trình duyệt gọi hàm này mỗi lần một hình mới lên màn.
function sawPicture(now, info) {
  if (meter) { meter.first ||= now - meter.from; meter.at.push(now); if (info.processingDuration) meter.work.push(info.processingDuration * 1000); }
  sawChange();
  video.requestVideoFrameCallback(sawPicture);
}
video.requestVideoFrameCallback?.(sawPicture);
async function endMeter() {
  if (performance.now() - meter.last < 400) { setTimeout(endMeter, 200); return; }
  const m = meter, at = m.at.filter(t => t <= m.last + 100), n = x => Math.round(middle(x));
  meter = null;
  if (m.last - m.from < 250) return; // chạm nhẹ, không đủ để đo
  const gaps = at.slice(1).map((t, i) => t - at[i]), secs = (m.last - m.from) / 1000, trip = Math.round(await link.trip());
  note(`Bản ${myVersion} · ${video.videoWidth}×${video.videoHeight} · ${Math.round(at.length / secs)} hình/giây, khựng lâu nhất ${Math.round(Math.max(0, ...gaps))} ms, hình đầu sau ${Math.round(m.first)} ms, ` +
    `giải nén ${n(m.work)} ms, đi về ${trip} ms.`, false, true);
}
const act = (...ev) => push(...ev).catch(() => resetLive());
const press = (...keys) => act({ t: 'press', keys });

/* ---- Ctrl, Shift, Alt, Win: bấm một lần cho phím kế tiếp, hai lần để giữ ---- */
const mods = new Map();
function setMod(k, v) {
  if (v) mods.set(k, v); else mods.delete(k);
  for (const b of document.querySelectorAll(`[data-mod="${k}"]`)) { b.setAttribute('aria-pressed', !!v); b.classList.toggle('lock', v === 2); }
}
function takeMods() {
  const list = [...mods.keys()];
  for (const [k, v] of [...mods]) if (v === 1) setMod(k, 0);
  return list;
}
const pressWith = (...keys) => { const m = takeMods(); press(...m.filter(k => !keys.includes(k)), ...keys); };

/* ---- chạm và chuột ---- */
function pos(e) {
  const r = stage.getBoundingClientRect();
  return { x: (e.clientX - r.left - panX) / (canvas.width * scale), y: (e.clientY - r.top - panY) / (canvas.height * scale) };
}
const inside = p => p.x >= 0 && p.y >= 0 && p.x <= 1 && p.y <= 1;
const fingers = new Map();
let steering = 0, speed = +(localStorage.getItem('speed') ?? 1);
const speeds = [['chậm', .65], ['vừa', 1], ['nhanh', 1.6]];
function steer(dx, dy, ms) {
  // Vuốt nhanh thì con trỏ đi xa hơn, vuốt chậm thì chính xác.
  const k = speeds[speed][1] * (.7 + Math.min(.7, Math.hypot(dx, dy) / Math.max(ms, 4) * .5));
  cx = Math.min(1, Math.max(0, cx + dx * k / (canvas.width * scale)));
  cy = Math.min(1, Math.max(0, cy + dy * k / (canvas.height * scale)));
  steering = performance.now() + 500; quiet = true;
  const x = panX + cx * canvas.width * scale, y = panY + cy * canvas.height * scale;
  const mx = stageW() * .22, my = stageH() * .22;
  panX += Math.max(0, mx - x) - Math.max(0, x - stageW() + mx);
  panY += Math.max(0, my - y) - Math.max(0, y - stageH() + my);
  view.classList.remove('glide'); layout();
  act({ t: 'move', x: cx, y: cy });
}
/* ---- kiểu thao tác do người dùng chọn, nhớ trên từng thiết bị ---- */
const styles = {
  one: ['Kéo một ngón', { auto: 'Cuộn nếu chỗ đó cuộn được, không thì dời hình', pan: 'Luôn dời hình', scroll: 'Kéo dọc cuộn, kéo ngang dời hình', zoom: 'Kéo dọc phóng to, kéo ngang dời hình' }],
  tap: ['Bấm đúp, giữ rồi rê', { zoom: 'Phóng to, thu nhỏ', scroll: 'Cuộn dọc hoặc ngang' }],
  two: ['Kéo hai ngón', { scroll: 'Cuộn', pan: 'Dời hình' }],
};
const style = {};
for (const k in styles) { const v = localStorage.getItem('style-' + k); style[k] = v in styles[k][1] ? v : Object.keys(styles[k][1])[0]; }
let g = null, lastTap = { time: 0 }, pinch = null;
// Bấm đúp mà lần thứ hai giữ rồi rê là một thao tác riêng, chọn trong Kiểu thao tác.
const secondTap = e => e.timeStamp - lastTap.time < 400 && Math.hypot(e.clientX - lastTap.x, e.clientY - lastTap.y) < 40;
function twoFingers() {
  const r = stage.getBoundingClientRect(), [a, b] = [...fingers.values()];
  return { x: (a.clientX + b.clientX) / 2 - r.left, y: (a.clientY + b.clientY) / 2 - r.top, d: Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY) || 1 };
}
// Chạm vào hình không được làm bàn phím iPhone tự đóng.
stage.addEventListener('touchstart', e => e.preventDefault(), { passive: false });
stage.addEventListener('pointerdown', e => {
  e.preventDefault();
  if (document.activeElement !== live && document.activeElement !== $('text')) stage.focus({ preventScroll: true });
  $('app').classList.remove('open');
  try { stage.setPointerCapture(e.pointerId); } catch {}
  if (e.pointerType !== 'touch') {
    const p = pos(e);
    resetLive(); if (e.shiftKey) lendShift();
    if (inside(p)) act({ t: 'move', ...p }, { t: 'down', b: e.button });
    return;
  }
  const stopped = stopCoast();
  if (trying) { trying.dead = true; trying = null; }
  fingers.set(e.pointerId, e);
  if (fingers.size === 2) {
    if (g) { g.dead = true; clearTimeout(g.timer); if (g.kind === 'drag') act({ t: 'up', b: 0 }); g = null; }
    // Ngón kia nhấc lên rồi đặt lại giữa lúc cuộn thì vẫn là lần cuộn đó.
    if (pinch?.kind !== 'scroll' && pinch?.kind !== 'pan') pinch = { kind: '', at: e.timeStamp, begun: e.timeStamp, vx: 0, vy: 0, lx: 0, ly: 0, last: new Map() };
    pinch.start = new Map([...fingers].map(([id, f]) => [id, [f.clientX, f.clientY]]));
    view.classList.remove('glide');
    return;
  }
  if (fingers.size > 2) return;
  if (mouseMode && !inside({ x: cx, y: cy })) { cx = cy = .5; }
  const p = mouseMode ? { x: cx, y: cy } : pos(e);
  g = { p, out: !inside(p), x: e.clientX, y: e.clientY, lx: e.clientX, ly: e.clientY, at: e.timeStamp, vx: 0, vy: 0, stopped, kind: '', roll: secondTap(e) };
  if (style.one === 'auto' && !mouseMode && !g.roll && !g.out && taller()) g.ask = askScroll(p);
  if (g.roll) { askTurn++; return; } // đang giữ để cuộn: không thành chuột phải, bàn phím đừng bật lên giữa chừng
  g.timer = setTimeout(() => {
    if (g && !g.kind && !g.out && !g.stopped) { g.kind = 'hold'; note('Nhấc tay để bấm chuột phải, di tay để kéo'); }
  }, 500);
});
stage.addEventListener('pointermove', e => {
  if (e.pointerType !== 'touch') { const p = pos(e); if (inside(p) || e.buttons) act({ t: 'move', ...p }); return; }
  const was = fingers.get(e.pointerId);
  if (!was) return;
  fingers.set(e.pointerId, e);
  if (pinch) { moveTwo(e, was); return; }
  if (!g) return;
  if ((!g.kind || g.kind === 'hold') && Math.hypot(e.clientX - g.x, e.clientY - g.y) > (mouseMode && !g.kind ? 5 : 10)) {
    clearTimeout(g.timer);
    const roll = g.roll && !g.kind && !g.out;
    const drag = g.kind === 'hold' || (!roll && dragMode && !mouseMode && !g.out);
    const mx = e.clientX - g.x, my = e.clientY - g.y, upright = Math.abs(my) > Math.abs(mx);
    g.kind = drag ? 'drag' : roll ? style.tap : mouseMode ? 'steer' : oneFinger(g, upright, my);
    Object.assign(g, { lx: e.clientX, ly: e.clientY, at: e.timeStamp, axis: upright ? 'y' : 'x', ox: 0, oy: 0 });
    if (roll) lastTap = { time: 0 };
    if (g.kind === 'pan' || g.kind === 'zoom') { quiet = true; before = null; view.classList.remove('glide'); }
    if (g.kind === 'zoom') {
      follow = false; g.most = Math.max(zoom, fullZoom());
      // Lên hoặc sang phải là to, ngược lại là nhỏ. Bấm đúp rồi rê khi hình đang
      // vừa màn thì chưa nhỏ hơn được, nên rê hướng nào cũng là phóng to.
      g.up = roll && zoom < 1.02 && (upright ? -my : mx) < 0 ? -1 : 1;
      if (g.most < 1.02) note('Hình đã cao bằng màn hình');
    }
    if (g.kind === 'wait') { const o = g; o.ask.then(can => settle(o, can)); }
    if (g.kind === 'drag' || g.kind === 'scroll') act({ t: 'move', ...g.p }, ...(drag ? [{ t: 'down', b: 0 }] : []));
  }
  if (mouseMode && (g.kind === 'steer' || g.kind === 'drag')) {
    steer(e.clientX - g.lx, e.clientY - g.ly, e.timeStamp - g.at);
    g.lx = e.clientX; g.ly = e.clientY; g.at = e.timeStamp;
    return;
  }
  if (g.kind === 'pan') {
    pan(...track(g, e.clientX, e.clientY, e.timeStamp));
    return;
  }
  if (g.kind === 'zoom') { // giữ nguyên chỗ dưới ngón tay
    const way = g.axis === 'y' ? g.ly - e.clientY : e.clientX - g.lx, r = stage.getBoundingClientRect();
    zoomAt(g.x - r.left, g.y - r.top, Math.min(g.most, zoom * Math.exp(way * g.up / 200)));
    g.lx = e.clientX; g.ly = e.clientY;
    return;
  }
  if (g.kind === 'wait' || g.kind === 'try') {
    const [dx, dy] = track(g, e.clientX, e.clientY, e.timeStamp);
    g.ox += dx; g.oy += dy;
    if (g.kind === 'try') scrollFinger(0, dy);
    return;
  }
  if (g.kind === 'drag') act({ t: 'move', ...pos(e) });
  if (g.kind === 'scroll') {
    const [dx, dy] = track(g, e.clientX, e.clientY, e.timeStamp);
    scrollFinger(g.axis === 'x' ? dx : 0, g.axis === 'y' ? dy : 0);
  }
});
/* ---- hai ngón ----
   Chỉ cần có hai điểm chạm là tính. Hai ngón không phải đặt xuống, di chuyển hay
   nhấc lên cùng lúc; chỉ khi chúng đi ngược chiều nhau mới là chụm hoặc tách. */
function moveTwo(e, was) {
  if (pinch.kind !== 'zoom' && fingers.size >= 2 && e.timeStamp - pinch.begun < (pinch.kind ? 350 : 1e9) && spreading()) {
    pinch.kind = 'zoom'; pinch.at2 = twoFingers(); follow = false; quiet = true; before = null;
  }
  if (pinch.kind === 'zoom') {
    if (fingers.size !== 2) return;
    const n = twoFingers(), o = pinch.at2;
    panX += n.x - o.x; panY += n.y - o.y;
    zoomAt(n.x, n.y, zoom * n.d / o.d);
    pinch.at2 = n;
    return;
  }
  pinch.last.set(e.pointerId, e.timeStamp);
  let dx = e.clientX - was.clientX, dy = e.clientY - was.clientY;
  if (!pinch.kind) {
    // Một ngón đứng yên thì chờ ngón đang đi xa hơn một chút, vì có thể sắp chụm.
    const [far, near, mx, my] = travel();
    if (far < (near > 5 || fingers.size < 2 ? 6 : 16)) return;
    pinch.kind = style.two; pinch.axis = Math.abs(my) > Math.abs(mx) ? 'y' : '';
    pinch.last = new Map([[e.pointerId, e.timeStamp]]); pinch.at = e.timeStamp;
    if (pinch.kind === 'pan') { quiet = true; before = null; }
    else if (!mouseMode) { // cuộn đúng vùng nằm dưới hai ngón
      const all = [...pinch.start.values()], p = pos({ clientX: (all[0][0] + (all[1] || all[0])[0]) / 2, clientY: (all[0][1] + (all[1] || all[0])[1]) / 2 });
      if (inside(p)) act({ t: 'move', ...p });
    }
  }
  // Hai ngón cùng đi thì mỗi ngón góp một nửa; một ngón đi thì tính trọn ngón đó.
  const moving = [...pinch.last.values()].filter(t => e.timeStamp - t < 60).length;
  [dx, dy] = track(pinch, pinch.lx + dx / moving, pinch.ly + dy / moving, e.timeStamp);
  if (pinch.kind === 'pan') pan(dx, dy); else scrollFinger(pinch.axis ? 0 : dx, dy);
}
const paths = () => [...fingers].flatMap(([id, f]) => { const s = pinch.start.get(id); return s ? [[f.clientX - s[0], f.clientY - s[1]]] : []; });
function travel() { // quãng đi của ngón xa nhất, ngón gần nhất, và hướng của ngón xa nhất
  const all = paths().sort((a, b) => Math.hypot(...b) - Math.hypot(...a));
  return all.length ? [Math.hypot(...all[0]), Math.hypot(...all.at(-1)), ...all[0]] : [0, 0, 0, 0];
}
function spreading() {
  const [a, b] = paths();
  return !!b && Math.hypot(...a) > 5 && Math.hypot(...b) > 5 && a[0] * b[0] + a[1] * b[1] < 0;
}

/* ---- một ngón: cuộn hay dời hình ---- */
function oneFinger(o, upright, my) {
  if (!upright) return roomy() ? 'pan' : o.out ? 'none' : 'scroll';
  const tall = taller();
  // Hình đang cao hơn khung thì kéo dọc dời hình; kéo xuống ở mép trên thì thu nhỏ.
  if (style.one === 'zoom' && (tall ? my > 0 && panY > -1 : fullZoom() > 1.02)) return 'zoom';
  if (style.one === 'scroll' && !o.out) return 'scroll';
  if (style.one === 'auto' && !o.out) return tall ? 'wait' : 'scroll'; // không dời dọc được thì khỏi hỏi
  return roomy() ? 'pan' : 'none';
}
// Hỏi máy đích ngay khi chạm, để lúc ngón tay bắt đầu kéo là đã có câu trả lời.
async function askScroll(p) {
  try { return await (await fetch(`/api/scroll?mon=${mon}&area=${area}&x=${p.x}&y=${p.y}`, { signal: AbortSignal.timeout(450) })).json(); }
  catch { return 'unknown'; }
}
let trying = null, learned = null;
const learn = (o, can) => { learned = { can, p: o.p, up: o.oy > 0, time: performance.now() }; };
function settle(o, can) {
  if (o.kind !== 'wait' || o.dead) return;
  const l = learned;
  if (can === 'unknown' && l && l.up === o.oy > 0 && performance.now() - l.time < 15000 && Math.hypot(l.p.x - o.p.x, l.p.y - o.p.y) < .08) can = l.can;
  if (can === 'no') { o.kind = 'pan'; quiet = true; before = null; view.classList.remove('glide'); pan(o.ox, o.oy); }
  else {
    // Ứng dụng không cho biết thì cứ thử cuộn; hình không đổi thì là không cuộn được.
    o.kind = can === 'yes' ? 'scroll' : 'try';
    act({ t: 'move', ...o.p }); scrollFinger(0, o.oy);
    if (o.kind === 'try') { trying = o; o.rows = rowsAt(o.p); setTimeout(giveUp, 400, o); }
  }
  if (o.lifted) fling(o);
}
/* Ứng dụng không cho biết có cuộn được không thì nhìn hình: lấy một dải dọc đi qua chỗ ngón tay,
   thu nhỏ rồi so với lúc bắt đầu kéo. */
const peek = document.createElement('canvas'), peeks = [12, 90]; let peeked = 0; [peek.width, peek.height] = peeks;
const pen = peek.getContext('2d', { willReadFrequently: true });
function rowsAt(p) {
  if (!video.videoWidth || !screenNow) return null;
  const [sx, sy, sw, sh] = screenNow.split(',').map(Number), [x, y, w, h] = area.split(',').map(Number), kx = video.videoWidth / sw, ky = video.videoHeight / sh, wide = w * .12;
  const from = Math.min(Math.max(x - sx + p.x * w - wide / 2, 0), sw - wide);
  try { pen.drawImage(video, from * kx, Math.max(0, y - sy) * ky, wide * kx, h * ky, 0, 0, ...peeks); return pen.getImageData(0, 0, ...peeks).data; } catch { return null; }
}
function sawChange() { // phần thay đổi phải đủ cao, không phải chỉ một nút sáng lên
  if (!trying?.rows || performance.now() - peeked < 50) return;
  peeked = performance.now();
  const now = rowsAt(trying.p), was = trying.rows, line = peeks[0] * 4;
  if (!now) return;
  let rows = 0;
  for (let y = 0; y < peeks[1]; y++) {
    let most = 0;
    for (let i = y * line; i < (y + 1) * line; i++) most = Math.max(most, Math.abs(now[i] - was[i]));
    if (most > 24) rows++;
  }
  if (rows < peeks[1] * .12) return;
  trying.kind = 'scroll'; learn(trying, 'yes'); trying = null;
}
function giveUp(o) {
  if (o.kind !== 'try') return;
  if (trying === o) trying = null;
  learn(o, 'no'); o.kind = 'pan';
  if (o.dead) return;
  cancelAnimationFrame(wheel.coast); wheel.coast = 0;
  quiet = true; before = null; glide(); pan(o.ox, o.oy);
}
function fling(o) {
  if (!o.flung) return;
  if (o.kind === 'pan') coast(o.vx, o.vy);
  if (o.kind === 'scroll') coastWheel(o.axis === 'x' ? o.vx : 0, o.axis === 'y' ? o.vy : 0);
  if (o.kind === 'try') coastWheel(0, o.vy);
}
// Sau khi bấm, hỏi máy đích xem chỗ vừa chọn có nhập chữ được không rồi tự
// hiện hoặc ẩn bàn phím. Ứng dụng không trả lời rõ thì để nguyên.
let autoKeys = localStorage.getItem('autokeys') !== '0', askTurn = 0;
async function checkFocus() {
  if (!touch || !autoKeys || composing || hard) return;
  const turn = ++askTurn, wait = ms => new Promise(r => setTimeout(r, ms));
  try {
    let kind;
    // Lần hai cho ứng dụng phản ứng chậm. Claude và vài ứng dụng khác lần đầu được hỏi phải
    // mất chừng hai giây mới trả lời được, nên chưa rõ thì hỏi thêm vài lần.
    for (const [i, ms] of [220, 450, 600, 800, 1000, 1000].entries()) {
      if (i > 1 && kind !== 'unknown') return;
      await wait(ms);
      kind = await (await fetch('/api/focus')).json();
      if (turn !== askTurn || composing || !autoKeys) return;
      const open = own || document.activeElement === live;
      if (kind === 'text' && !open && localStorage.getItem('keyboard') !== 'ios') useKeyboard(true);
      if (kind === 'other' && open) { if (own) $('hideKeys').click(); else live.blur(); }
    }
  } catch {}
}
function lift(e) {
  if (e.pointerType !== 'touch') { act({ t: 'move', ...pos(e) }, { t: 'up', b: e.button < 0 ? 0 : e.button }); return; }
  if (!fingers.delete(e.pointerId)) return;
  if (pinch) {
    if (!fingers.size && e.type === 'pointerup' && flung(pinch, e.timeStamp)) {
      if (pinch.kind === 'scroll') coastWheel(pinch.axis ? 0 : pinch.vx, pinch.vy);
      if (pinch.kind === 'pan') coast(pinch.vx, pinch.vy);
    }
    if (!fingers.size) pinch = null;
    return;
  }
  if (!g) return;
  clearTimeout(g.timer);
  if (g.kind === 'drag') act({ t: 'up', b: 0 });
  if (g.kind === 'hold' && e.type === 'pointerup') { note(''); act({ t: 'move', ...g.p }, { t: 'down', b: 2 }, { t: 'up', b: 2 }); }
  g.lifted = true; g.flung = e.type === 'pointerup' && flung(g, e.timeStamp);
  fling(g);
  if (!g.kind && !g.out && !g.stopped && e.type === 'pointerup') {
    // Hai lần chạm nhanh thường lệch nhau vài điểm; dùng chung một vị trí để
    // Windows nhận ra bấm đúp.
    const again = !mouseMode && e.timeStamp - lastTap.time < 400 && Math.hypot(g.x - lastTap.x, g.y - lastTap.y) < 30;
    const p = again ? lastTap.p : g.p;
    const m = takeMods();
    act({ t: 'move', ...p }, ...m.map(k => ({ t: 'keydown', k })), { t: 'down', b: 0 }, { t: 'up', b: 0 }, ...m.map(k => ({ t: 'keyup', k })));
    spot = p; resetLive();
    if (!m.length) checkFocus();
    lastTap = again ? { time: 0 } : { time: e.timeStamp, x: g.x, y: g.y, p };
  }
  g = null;
}
stage.addEventListener('pointerup', lift);
stage.addEventListener('pointercancel', lift);
stage.addEventListener('contextmenu', e => e.preventDefault());
stage.addEventListener('wheel', e => {
  e.preventDefault();
  if (e.ctrlKey) { const r = stage.getBoundingClientRect(); zoomAt(e.clientX - r.left, e.clientY - r.top, zoom * Math.exp(-e.deltaY / 200)); return; }
  const k = e.deltaMode === 1 ? 40 : 1;
  act({ t: 'wheel', dx: Math.round(e.deltaX * k * 1.2), dy: Math.round(-e.deltaY * k * 1.2) });
}, { passive: false });

/* ---- bàn phím thật, khi đang chọn vùng màn hình ---- */
const codes = { Backspace:'backspace', Tab:'tab', Enter:'enter', NumpadEnter:'enter', ShiftLeft:'shift', ShiftRight:'shift', ControlLeft:'ctrl', ControlRight:'ctrl', AltLeft:'alt', AltRight:'alt', CapsLock:'capslock', Escape:'esc', Space:'space', PageUp:'pageup', PageDown:'pagedown', End:'end', Home:'home', ArrowLeft:'left', ArrowUp:'up', ArrowRight:'right', ArrowDown:'down', Insert:'insert', Delete:'delete', MetaLeft:'win', MetaRight:'win', Semicolon:';', Equal:'=', Comma:',', Minus:'-', Period:'.', Slash:'/', Backquote:'`', BracketLeft:'[', Backslash:'\\', BracketRight:']', Quote:"'" };
const mac = /Mac|iPhone|iPad/.test(navigator.platform);
function keyName(e) {
  if (mac && /^Meta/.test(e.code)) return 'ctrl'; // Cmd+C trên iPad thành Ctrl+C
  const m = /^(?:Key([A-Z])|(?:Digit|Numpad)(\d)|(F\d+))$/.exec(e.code);
  return m ? (m[1] || m[2] || m[3]).toLowerCase() : codes[e.code];
}
const held = new Set();
// Trên iPad, chạm vào nút hay ra ngoài hình thì phím vẫn phải tới máy đích, nên
// nghe trên cả trang; ô nhập và bảng đang mở tự lo phím của chúng.
const forStage = e => e.target === stage || touch && $('shade').hidden && !e.target.closest?.('input, textarea, select');
const lendShift = () => { if (touch && !held.has('shift')) { held.add('shift'); act({ t: 'keydown', k: 'shift' }); } };
addEventListener('keydown', e => {
  const k = keyName(e);
  if (!k || !forStage(e)) return;
  if (touch) sawKeyboard();
  // Để trình duyệt tự xử lý lệnh dán: sự kiện "paste" cho ta cả chữ lẫn ảnh.
  if (k === 'v' && (e.ctrlKey || e.metaKey) && !e.altKey) return;
  e.preventDefault();
  if (hard && typeHard(e, k)) return;
  if (touch) resetLive();
  if (e.shiftKey && k !== 'shift') lendShift();
  held.add(k); act({ t: 'keydown', k });
});
addEventListener('keyup', e => {
  const k = keyName(e);
  if (!k || !held.delete(k)) return;
  e.preventDefault(); act({ t: 'keyup', k });
  if (mac && k === 'ctrl') { held.clear(); act({ t: 'release' }); } // macOS không báo nhả phím khi đang giữ Cmd
});
addEventListener('blur', () => { if (held.size) { held.clear(); act({ t: 'release' }); } });
stage.addEventListener('blur', () => { if (held.size) { held.clear(); act({ t: 'release' }); } });

/* ---- bàn phím rời ----
   Safari không cho trang biết có bàn phím rời hay không. Hai dấu hiệu chắc chắn: phím
   tới mà không có ô nhập nào đang mở, và iPad có trackpad (any-hover), vì Magic Keyboard
   luôn có trackpad. pad nhớ bàn phím lần trước có trackpad không, để tháo ra là biết. */
const hover = matchMedia('(any-hover: hover)');
const keyboards = { auto: 'Tự nhận', on: 'Luôn dùng', off: 'Tắt' };
let keyMode = localStorage.getItem('hardmode') in keyboards ? localStorage.getItem('hardmode') : 'auto', hard = false;
function guessHard() {
  const pad = localStorage.getItem('hardpad');
  if (!touch || keyMode === 'off') return false;
  if (keyMode === 'on') return true;
  return pad === '0' ? localStorage.getItem('hard') === '1' : hover.matches && (pad === '1' || guess() === 'iPad');
}
function setHard(on) {
  hard = on; $('lang').hidden = !on;
  if (on && own) { own = false; dropMods(); }
  resetLive(); footer();
}
function sawKeyboard() { // vừa có phím thật
  if (hard || keyMode === 'off') return;
  const shown = own;
  localStorage.setItem('hardpad', hover.matches ? '1' : '0'); localStorage.setItem('hard', '1');
  setHard(true);
  if (shown) note('Đang dùng bàn phím rời');
}
function showKeyboard() { // người dùng tự gọi bàn phím ảo: đoán sai, hoặc đã tháo bàn phím rời
  if (hard) { localStorage.setItem('hardpad', '0'); localStorage.setItem('hard', '0'); setHard(false); }
  useKeyboard(localStorage.getItem('keyboard') !== 'ios');
}
const checkHard = () => { if (keyMode === 'auto' && guessHard() !== hard && localStorage.getItem('hardpad') !== '0') setHard(guessHard()); };
hover.addEventListener('change', checkHard);
document.addEventListener('visibilitychange', () => { if (!document.hidden) checkHard(); });
// Đang ở VI thì chữ đi qua bộ gõ Telex của trang như bàn phím riêng; ở EN thì gửi
// nguyên phím. Shift để dành tới khi có phím không phải chữ cần tới nó.
function typeHard(e, k) {
  if (roomy() && !typing) { before = null; typing = true; restart(); } // hình đang phóng to: đi theo chỗ nhập
  if (typing) chase();
  if (!viet || e.ctrlKey || e.metaKey || e.altKey || mods.size) return false;
  if (k === 'shift') return true;
  if (!/^([a-z]|space|backspace)$/.test(k) || k === 'backspace' && !now()) return false;
  if (held.delete('shift')) act({ t: 'keyup', k: 'shift' });
  if (k === 'backspace') backKey();
  else if (k === 'space') { endWord(); done += ' '; sync(now()); }
  else typeKey(e.shiftKey !== e.getModifierState('CapsLock') ? k.toUpperCase() : k);
  return true;
}

/* ---- gõ thẳng bằng bàn phím của điện thoại ----
   Bàn phím iPhone hay sửa lại chữ vừa gõ (bỏ dấu tiếng Việt, tự sửa lỗi, đọc
   chính tả), nên mỗi lần ô thay đổi ta so với phần đã gửi, xóa chỗ khác rồi gõ lại. */
const live = $('live');
let sent = '';
const cutter = window.Intl?.Segmenter ? new Intl.Segmenter('vi', { granularity: 'grapheme' }) : null;
const letters = s => cutter ? [...cutter.segment(s)].map(x => x.segment) : [...s];

/* ---- bộ gõ Telex ----
   Ghép lại cả từ sau mỗi phím, nên dấu gõ ở đâu trong từ cũng được. Từ không
   thể là tiếng Việt (claude, windows) thì giữ nguyên các phím đã bấm. */
const MARK = { '^': '\u0302', '(': '\u0306', '+': '\u031b' }, TONE = { s: '\u0301', f: '\u0300', r: '\u0309', x: '\u0303', j: '\u0323' };
const isVowel = c => 'aeiouy'.includes(c);
const START = /^(ngh|ng|nh|gh|gi(?=[aeiouy])|kh|ch|ph|th|tr|qu|[bcdghklmnpqrstvx])?/;
const NUCLEI = new Set('a e i o u y ai ao au ay eo eu ia ie ieu iu oa oai oao oay oe oeo oi oo ua uay ue ui uo uoi uou uu uy uya uye uyu ye yeu'.split(' '));
const SHAPE = /^([aeiouy]*)(|c|ch|m|n|ng|nh|p|t)$/;
function split(ls) { // vị trí của phụ âm đầu, cụm nguyên âm, phụ âm cuối
  const s = ls.map(l => l.c).join(''), from = START.exec(s)[0].length;
  const m = SHAPE.exec(s.slice(from));
  return { from, to: m ? from + m[1].length : -1, nucleus: m?.[1] ?? null, tail: m?.[2] ?? '' };
}
function telex(raw) {
  const ls = []; // { c: chữ gốc, m: dấu của chữ, up: viết hoa }
  let tone = '', literal = false, prev = '';
  const add = (c, up, m = '') => ls.push({ c, up, m });
  for (const ch of raw) {
    const k = ch.toLowerCase(), up = ch !== k, twice = prev === k;
    prev = k;
    if (literal) { add(k, up); continue; }
    const { from, to } = split(ls), hasVowel = ls.some((l, i) => i >= from && isVowel(l.c));
    if (k in TONE && hasVowel) {
      if (tone === k && twice) { tone = ''; literal = true; add(k, up); } else tone = k;
      continue;
    }
    if (k === 'z' && tone) { tone = ''; continue; }
    if (k === 'd' && ls[0]?.c === 'd' && (ls.length === 1 || hasVowel)) {
      if (!ls[0].m) { ls[0].m = '-'; continue; }
      if (twice) { ls[0].m = ''; literal = true; }
      add(k, up); continue;
    }
    if ('aeo'.includes(k) && to > from) {
      let i = to - 1;
      while (i >= from && 'iuy'.includes(ls[i].c) && k !== ls[i].c) i--;
      if (i >= from && ls[i].c === k) {
        if (ls[i].m !== '^') { ls[i].m = '^'; if (k === 'o' && ls[i - 1]?.m === '+') ls[i - 1].m = ''; continue; }
        if (twice) { ls[i].m = ''; literal = true; }
      }
      add(k, up); continue;
    }
    if (k === 'w') {
      if (to <= from) {
        if (ls.length && split(ls).nucleus === null) add(k, up); else add('u', up, '+');
        continue;
      }
      const v = ls.slice(from, to), s = v.map(l => l.c).join('');
      let hit = s.includes('uo') ? (to < ls.length || !s.endsWith('uo') ? [s.indexOf('uo'), s.indexOf('uo') + 1] : [s.indexOf('uo') + 1])
        : s.includes('oa') ? [s.indexOf('oa') + 1] : [s.search(/[uoa]/)];
      hit = hit.filter(i => i >= 0).map(i => v[i]);
      if (hit.length && twice && hit.every(l => l.m === '+' || l.m === '(')) {
        literal = true;
        if (ls.length === 1 + from && raw[from]?.toLowerCase() === 'w') hit[0].c = 'w'; // chữ ư gõ bằng w
        else { hit.forEach(l => { l.m = ''; }); add(k, up); }
        hit.forEach(l => { l.m = ''; });
      } else if (hit.length) hit.forEach(l => { l.m = l.c === 'a' ? '(' : '+'; });
      else add(k, up);
      continue;
    }
    add(k, up);
  }
  const { from, to, nucleus, tail } = split(ls);
  if (!literal && (nucleus === null || (nucleus && !NUCLEI.has(nucleus)))) return raw;
  if (!literal) for (let i = from; i < to - 1; i++) // uơ có chữ theo sau thành ươ
    if (ls[i].c === 'u' && !ls[i].m && ls[i + 1].c === 'o' && ls[i + 1].m === '+' && i + 2 < ls.length) ls[i].m = '+';
  let at = -1;
  if (tone) {
    for (let i = from; i < to; i++) if (ls[i].m) at = i;
    const n = to - from;
    if (at < 0) at = n === 1 ? from : n === 2 ? (tail ? from + 1 : from) : nucleus === 'uye' ? to - 1 : from + 1;
  }
  return ls.map((l, i) => {
    const c = l.m === '-' ? 'đ' : (l.c + (MARK[l.m] || '') + (i === at ? TONE[tone] : '')).normalize('NFC');
    return l.up ? c.toUpperCase() : c;
  }).join('');
}
// Đổi chữ đã có dấu về các phím Telex, để bỏ dấu tiếp được sau khi xóa lùi.
function untelex(s) {
  let out = '', tone = '';
  for (const ch of s) {
    const low = ch.toLowerCase(), up = ch !== low, d = [...low.normalize('NFD')];
    let key = low === 'đ' ? 'dd' : d[0];
    for (const x of d.slice(1)) {
      const t = Object.keys(TONE).find(k => TONE[k] === x);
      if (t) tone = t; else key += x === MARK['^'] ? d[0] : 'w';
    }
    out += up ? key[0].toUpperCase() + key.slice(1) : key;
  }
  return out + tone;
}

// done là phần đã xong, word là các phím của từ đang gõ trên bàn phím riêng.
let done = '', word = '';
function resetLive() { live.value = sent = done = word = ''; }

function sync(v) {
  const a = letters(sent), b = letters(v);
  let i = 0;
  while (i < a.length && i < b.length && a[i] === b[i]) i++;
  const gone = a.length - i, add = b.slice(i).join('');
  if (mods.size && !gone && b.length - i === 1) {
    const k = add === ' ' ? 'space' : add.toLowerCase();
    live.value = sent;
    if (/^([a-z0-9]|space|[;=,\-./`[\\\]'])$/.test(k)) { pressWith(k); resetLive(); } else note('Phím này không dùng được với Ctrl, Alt, Shift.', true);
    return;
  }
  const ev = [];
  for (let n = gone; n > 0; n -= 500) ev.push({ t: 'press', keys: ['backspace'], n: Math.min(n, 500) }); // máy đích nhận tối đa 500 lần bấm mỗi lệnh
  if (add) ev.push({ t: 'text', s: add });
  sent = v;
  if (ev.length) { chase(); act(...ev); }
}
live.addEventListener('input', () => {
  const lines = live.value.normalize('NFC').split('\n');
  sync(lines[0]);
  for (const line of lines.slice(1)) {
    resetLive(); chase(); pressWith('enter');
    if (line) { live.value = line; sync(line); }
  }
  if (sent.length > 2000) { sent = letters(sent).slice(-200).join(''); live.value = sent; }
});
const moving = new Set(['tab', 'esc', 'left', 'right', 'up', 'down', 'home', 'end', 'pageup', 'pagedown', 'delete', 'insert']);
live.addEventListener('keydown', e => {
  if (e.isComposing) return;
  if (e.key === 'Backspace') {
    if (live.value && !mods.size) return; // ô tự xóa, sự kiện input lo phần còn lại
    e.preventDefault(); chase(); resetLive(); pressWith('backspace');
    return;
  }
  // Bàn phím rời của iPad: phím di chuyển và phím tắt.
  const k = keyName(e), cmd = e.ctrlKey || e.metaKey;
  if (!k || (cmd && k === 'v') || !(moving.has(k) || /^f\d+$/.test(k) || (cmd && k !== 'ctrl'))) return;
  e.preventDefault(); resetLive();
  if (touch) { sawKeyboard(); live.blur(); stage.focus({ preventScroll: true }); } // bàn phím ảo của iPad không có các phím này
  press(...(cmd ? ['ctrl'] : []), ...(e.altKey ? ['alt'] : []), ...(e.shiftKey ? ['shift'] : []), k);
});

/* ---- ba trạng thái của phần chân trang: thanh chính, hàng phím, ô soạn ---- */
let composing = false, own = false;
function footer() {
  const keysOn = own || document.activeElement === live;
  if (!own || composing) leaveVoice();
  $('bar').hidden = keysOn || composing; $('strip').hidden = !keysOn || composing; $('compose').hidden = !composing;
  $('kb').hidden = $('tools').hidden = !own || composing;
  $('app').classList.toggle('mine', own && !composing);
  $('app').classList.toggle('dock', !keysOn && !composing);
  measureDock(); layout();
  $('hideKeys').setAttribute('aria-label', own ? 'Ẩn bàn phím' : 'Dùng bàn phím HRemote');
  $('hideKeys').classList.toggle('back', !own);
  setTyping(touch && (keysOn || document.activeElement === $('text')));
}
live.addEventListener('focus', () => { resetLive(); footer(); });
const dropMods = () => { for (const k of [...mods.keys()]) setMod(k, 0); };
live.addEventListener('blur', () => { resetLive(); if (!own) dropMods(); footer(); });
$('text').addEventListener('focus', footer); $('text').addEventListener('blur', footer);
// Bàn phím riêng không có thanh ‹ › ✓ mà iPhone gắn vào bàn phím của nó.
function useKeyboard(mine) {
  localStorage.setItem('keyboard', mine ? 'hremote' : 'ios');
  own = mine; resetLive();
  if (mine) { live.blur(); layer = 'abc'; drawKeys(); footer(); loadQuick(); } else live.focus({ preventScroll: true });
}
$('openKeys').onclick = () => { openMenu(false); showKeyboard(); };
$('hideKeys').onclick = () => {
  if (!own) { useKeyboard(true); return; }
  own = false; resetLive(); dropMods(); footer();
};
$('openText').onclick = () => { openMenu(false); composing = true; own = false; footer(); $('text').focus({ preventScroll: true }); };
$('closeText').onclick = () => { composing = false; $('text').blur(); footer(); };
// Bấm nút trên hàng phím không được lấy mất bàn phím.
for (const type of ['pointerdown', 'mousedown']) document.querySelector('footer').addEventListener(type, e => {
  if ((document.activeElement === live || document.activeElement === $('text')) && !e.target.closest('textarea')) e.preventDefault();
});
document.querySelector('footer').addEventListener('contextmenu', e => { if (e.target.id !== 'text') e.preventDefault(); });

/* ---- bàn phím riêng ---- */
let layer = 'abc', shift = 0, viet = localStorage.getItem('viet') !== '0', lastShift = 0, lastSpace = 0;
const icon = d => `<svg class="i" viewBox="0 0 24 24" aria-hidden="true"><path d="${d}"/></svg>`;
const LAYERS = {
  abc: ['qwertyuiop', 'asdfghjkl', 'zxcvbnm'],
  num: ['1234567890', '-/:;()&@"', ".,?!'"],
  sym: ['[]{}#%^*+=', '_\\|~<>$€•', ".,?!'"],
};
function keyButton(html, cls, run, name) {
  const b = document.createElement('button');
  b.type = 'button'; b.className = cls; b.innerHTML = `<b>${html}</b>`; b.tabIndex = -1;
  if (name) b.setAttribute('aria-label', name);
  b.run = run;
  return b;
}
function drawKeys() {
  if (layer === 'voice') { drawVoice(); return; }
  leaveVoice();
  const kb = $('kb'), rows = LAYERS[layer], abc = layer === 'abc';
  const row = (...x) => { const d = document.createElement('div'); d.className = 'r'; d.append(...x); return d; };
  const gap = () => { const d = document.createElement('i'); d.className = 'gap'; return d; };
  const keys = str => [...str].map(c => {
    const t = abc && shift ? c.toUpperCase() : c, b = keyButton('', 'letter', () => typeKey(t));
    b.firstChild.textContent = b.firstChild.dataset.k = t;
    return b;
  });
  const left = abc
    ? keyButton(icon('M12 4l8 9h-4v6H8v-6H4z'), 'fn w15 l' + (shift === 2 ? ' lock' : ''), tapShift, shift === 2 ? 'Đang khóa chữ hoa' : 'Chữ hoa')
    : keyButton(layer === 'num' ? '#+=' : '123', 'fn w15 l', () => setLayer(layer === 'num' ? 'sym' : 'num'));
  if (abc) left.setAttribute('aria-pressed', shift > 0);
  const back = keyButton(arrowBack, 'fn w15 e', backKey, 'Xóa lùi'); back.repeat = true;
  // Giữ phím cách để đổi giữa gõ dấu (VI) và không dấu (EN).
  const space = cls => {
    const b = keyButton(`<small>${viet ? 'VI' : 'EN'}</small>`, cls, spaceKey, `Dấu cách, giữ để chuyển sang ${viet ? 'EN' : 'VI'}`);
    b.hold = swapLang;
    return b;
  };
  const quickKey = keyButton(icon('M13 3L5 13.5h6L10 21l8-10.5h-6z'), 'fn w12', () => setLayer('quick'), 'Phím tắt nhanh');
  if (layer === 'quick') {
    kb.replaceChildren(quickPanel(), row(keyButton('ABC', 'fn w12', () => setLayer('abc')),
      keyButton(editing ? 'Xong' : 'Sửa', 'fn w25', () => { editing = !editing; drawKeys(); }),
      space('w25'), back,
      keyButton(returnIcon, 'fn go w25', enterKey, 'Enter')));
    return;
  }
  kb.replaceChildren(
    row(...keys(rows[0])),
    abc ? row(gap(), ...keys(rows[1]), gap()) : row(...keys(rows[1])),
    row(left, ...keys(rows[2]), back),
    row(keyButton(abc ? '123' : 'ABC', 'fn w12', () => setLayer(abc ? 'num' : 'abc')), quickKey,
      space('w50'),
      keyButton(returnIcon, 'fn go w25', enterKey, 'Enter')));
}
const returnIcon = icon('M20 5v6a3 3 0 0 1-3 3H5M9 10l-4 4 4 4');
const arrowBack = icon('M9 5h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H9l-6-7zM12 9.5l5 5M17 9.5l-5 5');
function setLayer(l) { layer = l; editing = false; drawKeys(); }
function setShift(n) { if (n !== shift) { shift = n; if (layer === 'abc') drawKeys(); } }
function tapShift() {
  const now = performance.now(), quick = now - lastShift < 350;
  lastShift = now; setShift(shift === 2 ? 0 : quick ? 2 : shift ? 0 : 1);
}
const now = () => done + (viet ? telex(word) : word);
function endWord() { done = now(); word = ''; if (done.length > 2000) done = sent = ''; }
function typeKey(c) {
  askTurn++;
  if (mods.size) { // phím tắt như Ctrl + C
    const k = c.toLowerCase();
    if (k in vkeyNames) { resetLive(); chase(); pressWith(k); } else note('Phím này không dùng được với Ctrl, Alt, Shift.', true);
  } else {
    if (/[a-z]/i.test(c)) word += c; else { endWord(); done += c; }
    sync(now());
  }
  if (shift === 1) setShift(0);
}
const vkeyNames = Object.fromEntries([...'abcdefghijklmnopqrstuvwxyz0123456789;=,-./`[\\]\''].map(c => [c, 1]));
function spaceKey() {
  if (mods.size) { resetLive(); pressWith('space'); return; }
  endWord();
  const t = performance.now();
  if (t - lastSpace < 350 && /[\p{L}\p{N}] $/u.test(done)) { done = done.slice(0, -1) + '. '; lastSpace = 0; } // như iPhone
  else { done += ' '; lastSpace = t; }
  sync(now());
  if (/[.!?] $/.test(done)) setShift(1);
  if (layer === 'num' || layer === 'sym') setLayer('abc');
}
function enterKey() { chase(); resetLive(); pressWith('enter'); setShift(1); }
function backKey() {
  if (mods.size || !now()) { chase(); resetLive(); pressWith('backspace'); return; }
  done = letters(now()).slice(0, -1).join('');
  // Đưa từ còn lại về các phím Telex để có thể sửa dấu tiếp.
  const tail = /\p{L}*$/u.exec(done)[0], raw = viet ? untelex(tail) : tail;
  word = '';
  if (tail && (viet ? telex(raw) : raw) === tail) { word = raw; done = done.slice(0, done.length - tail.length); }
  sync(now());
}
/* Gõ ngay khi chạm, không chờ nhấc tay, để hai ngón cái gõ xen nhau vẫn đủ chữ. */
$('kb').addEventListener('touchstart', e => { if (!e.target.closest('#quick, #voice')) e.preventDefault(); }, { passive: false });
let waiting = null; // phím cách đang chờ biết là bấm hay giữ
$('kb').addEventListener('pointerdown', e => {
  const b = e.target.closest('button');
  if (!b?.run) return; // nút trong bảng phím tắt và khung giọng nói tự xử lý
  e.preventDefault();
  waiting?.(); // gõ phím khác khi chưa nhấc phím cách thì dấu cách vào trước
  let timer;
  const face = b.firstChild.dataset.k;
  if (b.hold) {
    const press = waiting = () => { clearTimeout(timer); if (waiting === press) waiting = null; b.run(); };
    timer = setTimeout(() => { waiting = null; b.hold(); }, 450);
    b.classList.add('down');
    const up = x => {
      if (x.pointerId !== e.pointerId) return;
      if (waiting === press) { if (x.type === 'pointerup') press(); else { clearTimeout(timer); waiting = null; } }
      b.classList.remove('down');
      removeEventListener('pointerup', up); removeEventListener('pointercancel', up);
    };
    addEventListener('pointerup', up); addEventListener('pointercancel', up);
    return;
  }
  b.run();
  // Bấm phím có thể làm bàn phím vẽ lại; tìm phím mới ở cùng chỗ để tô sáng.
  const lit = b.isConnected ? b : document.elementFromPoint(e.clientX, e.clientY)?.closest('#kb button') || b;
  lit.classList.add('down'); if (face && lit !== b) lit.firstChild.dataset.k = face;
  if (b.repeat) timer = setTimeout(function again() { b.run(); timer = setTimeout(again, 65); }, 420);
  const up = x => {
    if (x.pointerId !== e.pointerId) return;
    clearTimeout(timer); lit.classList.remove('down');
    removeEventListener('pointerup', up); removeEventListener('pointercancel', up);
  };
  addEventListener('pointerup', up); addEventListener('pointercancel', up);
});

/* ---- nhập bằng giọng nói ----
   Ghi âm ở đây, máy đích gửi sang Google rồi trả chữ về (voice.go). Chữ được gõ như
   gõ phím nên xóa lùi được; sửa bằng lời thì chỉ gõ lại từ chỗ khác đi. */
const voiceMost = 5 * 60; // giây
// step: '' chưa làm gì, rec đang ghi, work chờ Google, done đã gõ, fail chưa được.
// text là các đoạn đọc liền nhau vừa gõ ra, tới đúng chỗ con trỏ chữ.
const talk = { step: '', edit: false, text: '', why: '', clip: null, turn: 0, rec: null, ask: null };
const canEdit = () => !!talk.text && !word && done.endsWith(talk.text);
function setTalk(step, why = '') { talk.step = step; talk.why = why; if (layer === 'voice') drawVoice(); }
function drawVoice() {
  const box = document.createElement('div'), say = document.createElement('div'), acts = document.createElement('div');
  box.id = 'voice'; say.className = 'say'; acts.className = 'acts';
  const line = (tag, text) => { const x = document.createElement(tag); x.textContent = text; say.append(x); return x; };
  const act = (label, run, cls, name) => { const b = plain(label, run); b.className = cls || ''; if (name) b.setAttribute('aria-label', name); acts.append(b); return b; };
  const abc = () => act('ABC', () => setLayer('abc'), 'sq', 'Về bàn phím chữ');
  if (talk.step === 'ask') { line('h3', 'Đang mở micro'); act('Hủy', dropVoice); }
  if (talk.step === 'rec') {
    const clock = line('h3', ''), wave = document.createElement('canvas');
    say.append(wave); line('p', talk.edit ? 'Nói cần sửa gì, ví dụ: đổi thứ hai thành thứ ba' : 'Cứ nói tự nhiên, nói nhầm thì đính chính luôn');
    act('Hủy', dropVoice); act('Xong', () => talk.rec?.finish(), 'primary');
    talk.rec.show(clock, wave);
  }
  if (talk.step === 'work') { line('h3', talk.edit ? 'Đang sửa câu' : 'Đang nhận chữ'); say.append(document.createElement('progress')); act('Hủy', dropVoice); }
  if (talk.step === 'done') {
    say.classList.add('text'); line('p', talk.text || 'Đã xóa đoạn vừa đọc.');
    abc();
    if (talk.text) { act('Bỏ', undoVoice); act('Sửa câu', () => listen(true)); }
    act('Nói tiếp', () => listen(false), 'primary');
    act(returnIcon, () => { enterKey(); talk.text = ''; setLayer('abc'); }, 'sq', 'Enter');
  }
  if (talk.step === 'fail') {
    say.setAttribute('role', 'alert'); line('p', talk.why);
    abc(); act('Micro ' + guess(), () => { note(`Bấm micro trên bàn phím ${guess()} rồi đọc`); useKeyboard(false); });
    if (talk.clip) { act('Bỏ', dropVoice); act('Thử lại', sendVoice, 'primary'); }
    else act('Đọc lại', () => listen(talk.edit), 'primary');
  }
  box.append(say, acts); $('kb').replaceChildren(box);
  if (say.classList.contains('text')) say.scrollTop = say.scrollHeight;
}
// Bỏ hẳn lần đọc này.
function dropVoice() {
  talk.turn++; talk.clip = null; talk.rec?.close(); talk.ask?.abort(); talk.rec = talk.ask = null;
  if (talk.text && canEdit()) setTalk('done'); else { talk.step = ''; setLayer('abc'); }
}
// Rời khung giữa chừng (ẩn bàn phím, bấm ra ngoài): giữ đoạn đã đọc, lần sau mở lại còn gửi được.
function leaveVoice() {
  if (talk.step === 'ask') { talk.turn++; talk.step = ''; }
  if (talk.step === 'rec') { talk.step = 'fail'; talk.why = keptVoice; talk.rec.finish(); }
  if (talk.step === 'work') { talk.turn++; talk.ask?.abort(); talk.step = 'fail'; talk.why = keptVoice; }
}
const keptVoice = 'Đoạn vừa đọc chưa gửi xong. Bấm Thử lại để gõ nó vào chỗ con trỏ đang đứng.';
async function openVoice() {
  if (layer === 'voice' && talk.step && talk.step !== 'done') return;
  if (!own) useKeyboard(true);
  if (talk.step === 'fail' && talk.clip) { layer = 'voice'; drawVoice(); return; }
  listen(false);
}
for (const b of document.querySelectorAll('.mic')) b.onclick = openVoice;
let voiceReady = localStorage.getItem('voice') === '1';
async function listen(edit) {
  if (!voiceReady) { // cài khóa ở thiết bị khác thì ở đây cũng dùng được
    try {
      const r = await fetch('/api/voice', { signal: AbortSignal.timeout(8000) });
      if (!r.ok) throw new Error();
      setVoiceReady((await r.json()).ready);
    } catch { note('Chưa hỏi được máy đích. Hãy thử lại.', true); return; }
    if (!voiceReady) { openVoiceSet(true); return; }
  }
  if (edit && !canEdit()) { note('Đoạn vừa đọc không còn ngay trước con trỏ nên không sửa bằng lời được.', true); return; }
  if (!edit && !canEdit()) talk.text = '';
  const turn = ++talk.turn;
  talk.edit = edit; talk.clip = null; layer = 'voice'; setTalk('ask');
  let stream, sound;
  try {
    if (!navigator.mediaDevices?.getUserMedia || !window.MediaRecorder) throw new Error('Trình duyệt này không ghi âm được.');
    sound = new (window.AudioContext || webkitAudioContext)();
    stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true } });
    if (turn !== talk.turn) throw new Error();
    talk.rec = record(stream, sound, turn);
  } catch (e) {
    stream?.getTracks().forEach(t => t.stop()); sound?.close().catch(() => {});
    if (turn !== talk.turn) return;
    setTalk('fail', e.name === 'NotAllowedError' ? 'Safari chưa được dùng micro. Bấm nút bên trái thanh địa chỉ, chọn Cài đặt trang web, Micro, Cho phép.'
      : e.name === 'NotFoundError' ? 'Thiết bị này không có micro.' : e.name === 'Error' ? e.message : 'Chưa mở được micro. Ứng dụng khác có thể đang dùng nó.');
    return;
  }
  setTalk('rec');
}
function record(stream, sound, turn) {
  const mic = new MediaRecorder(stream), parts = [], from = performance.now();
  const meter = sound.createAnalyser(), wave = new Float32Array(1024), bars = [];
  meter.fftSize = 1024; sound.createMediaStreamSource(stream).connect(meter); sound.resume().catch(() => {});
  let clock, canvas, raf = 0, at = 0, closed = false;
  // Đang đọc thì máy đích đừng tưởng không ai dùng mà cài bản mới.
  const awake = setInterval(() => push({ t: 'release' }).catch(() => {}), 40000);
  const close = () => {
    if (closed) return;
    closed = true; cancelAnimationFrame(raf); clearInterval(awake); clearTimeout(limit);
    if (mic.state !== 'inactive') mic.stop();
    stream.getTracks().forEach(t => t.stop()); sound.close().catch(() => {});
  };
  const finish = () => { if (mic.state !== 'inactive') mic.stop(); };
  const limit = setTimeout(finish, voiceMost * 1000);
  mic.ondataavailable = e => { if (e.data.size) parts.push(e.data); };
  mic.onstop = async () => {
    close();
    if (turn !== talk.turn) return;
    talk.rec = null;
    talk.clip = parts.length ? { raw: new Blob(parts, { type: mic.mimeType }) } : null;
    if (talk.step === 'rec') sendVoice(); else if (layer === 'voice') drawVoice();
  };
  stream.getTracks()[0].onended = finish; // cuộc gọi đến hoặc iPhone lấy lại micro
  const tick = now => {
    raf = requestAnimationFrame(tick);
    if (now - at < 60) return;
    at = now; meter.getFloatTimeDomainData(wave);
    bars.push(Math.min(1, Math.sqrt(wave.reduce((sum, v) => sum + v * v, 0) / wave.length) * 7));
    const secs = Math.floor((now - from) / 1000), left = voiceMost - secs;
    clock.textContent = left <= 30 ? `Còn ${Math.max(0, left)} giây` : `${talk.edit ? 'Đang nghe lời sửa' : 'Đang nghe'} ${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, '0')}`;
    const k = devicePixelRatio, w = canvas.clientWidth, h = canvas.clientHeight, c = canvas.getContext('2d');
    if (canvas.width !== Math.round(w * k)) { canvas.width = Math.round(w * k); canvas.height = Math.round(h * k); }
    c.setTransform(k, 0, 0, k, 0, 0); c.clearRect(0, 0, w, h); c.fillStyle = '#4fd1a5';
    const n = Math.floor(w / 6); if (bars.length > n) bars.splice(0, bars.length - n);
    bars.forEach((v, i) => { const tall = Math.max(3, v * h); c.fillRect(w - (bars.length - i) * 6, (h - tall) / 2, 3, tall); });
  };
  mic.start();
  return { finish, close, show(a, b) { clock = a; canvas = b; cancelAnimationFrame(raf); raf = requestAnimationFrame(tick); } };
}
/* Mỗi trình duyệt ghi một kiểu tệp; đổi hết về WAV 16 kHz một kênh, kiểu Google chắc
   chắn đọc được. Không giải mã được thì gửi nguyên tệp. */
async function toWav(raw) {
  let sound, all;
  try {
    sound = new (window.AudioContext || webkitAudioContext)();
    all = await sound.decodeAudioData(await raw.arrayBuffer());
  } catch { return { file: new Blob([raw], { type: /webm/.test(raw.type) ? 'audio/webm' : 'audio/m4a' }), loud: true }; }
  finally { sound?.close().catch(() => {}); }
  const rate = 16000, room = new OfflineAudioContext(1, Math.max(1, Math.ceil(all.duration * rate)), rate), from = room.createBufferSource();
  from.buffer = all; from.connect(room.destination); from.start();
  const pcm = (await room.startRendering()).getChannelData(0), out = new DataView(new ArrayBuffer(44 + pcm.length * 2));
  const word4 = (at, s) => [...s].forEach((c, i) => out.setUint8(at + i, c.charCodeAt(0)));
  word4(0, 'RIFF'); out.setUint32(4, 36 + pcm.length * 2, true); word4(8, 'WAVEfmt '); out.setUint32(16, 16, true);
  out.setUint16(20, 1, true); out.setUint16(22, 1, true); out.setUint32(24, rate, true); out.setUint32(28, rate * 2, true);
  out.setUint16(32, 2, true); out.setUint16(34, 16, true); word4(36, 'data'); out.setUint32(40, pcm.length * 2, true);
  let peak = 0;
  for (let i = 0; i < pcm.length; i++) { const v = Math.max(-1, Math.min(1, pcm[i])); peak = Math.max(peak, Math.abs(v)); out.setInt16(44 + i * 2, v * 32767, true); }
  return { file: new Blob([out], { type: 'audio/wav' }), loud: peak > .004 };
}
async function sendVoice() {
  if (talk.edit && !canEdit()) { talk.clip = null; setTalk('fail', 'Con trỏ đã rời đoạn vừa đọc nên không sửa bằng lời được nữa.'); talk.edit = false; return; }
  const turn = ++talk.turn, edit = talk.edit, old = talk.text;
  setTalk('work');
  try {
    talk.clip.wav ||= await toWav(talk.clip.raw);
    if (turn !== talk.turn) return;
    // Im lặng mà gửi đi thì máy nhận diện có thể tự bịa ra chữ.
    if (!talk.clip.wav.loud) { talk.clip = null; setTalk('fail', 'Không nghe thấy tiếng nói. Hãy kiểm tra micro rồi đọc lại.'); return; }
    const body = new FormData(), stop = talk.ask = new AbortController(), late = setTimeout(() => stop.abort(), 130000);
    body.append('audio', talk.clip.wav.file, 'voice'); if (edit) body.append('source', old);
    let r;
    try { r = await fetch('/api/voice', { method: 'POST', body, signal: stop.signal }); } finally { clearTimeout(late); }
    if (!r.ok) throw new Error(await said(r));
    const { text } = await r.json();
    if (turn !== talk.turn) return;
    if (edit && !canEdit()) throw new Error('Con trỏ đã rời đoạn vừa đọc nên chưa sửa được.');
    talk.clip = null; typeVoice(text, edit); setTalk('done');
  } catch (e) {
    if (turn === talk.turn) setTalk('fail', e.name === 'Error' && e.message ? e.message : 'Đoạn đọc chưa tới máy đích. Hãy thử lại.');
  }
}
function typeVoice(text, edit) {
  dropMods();
  if (edit) { done = done.slice(0, done.length - talk.text.length) + text; talk.text = text; }
  else {
    endWord();
    const joined = talk.text && done.endsWith(talk.text), gap = done && !/\s$/.test(done) ? ' ' : '';
    done += gap + text; talk.text = joined ? talk.text + gap + text : text;
  }
  sync(now());
}
function undoVoice() {
  if (!canEdit()) { note('Đoạn vừa đọc không còn ngay trước con trỏ. Hãy dùng Hoàn tác.', true); return; }
  typeVoice('', true); setLayer('abc');
}
document.addEventListener('visibilitychange', () => { if (document.hidden) leaveVoice(); else if (own && layer === 'voice') drawVoice(); });
function setVoiceReady(on) { voiceReady = on; localStorage.setItem('voice', on ? '1' : '0'); }
async function openVoiceSet(on) {
  if (on) openMenu(false);
  $('voiceSet').hidden = $('shade').hidden = !on; $('voiceErr').textContent = ''; $('voiceKey').value = '';
  if (!on) return;
  $('voiceSet').scrollTop = 0; $('voiceSave').disabled = true;
  try {
    const r = await fetch('/api/voice', { signal: AbortSignal.timeout(8000) });
    if (!r.ok) throw new Error();
    showVoiceSet(await r.json()); $('voiceSave').disabled = false;
  } catch { $('voiceErr').textContent = 'Chưa hỏi được máy đích. Đóng bảng này rồi mở lại.'; }
}
function showVoiceSet(v) {
  setVoiceReady(v.ready); $('voiceWords').value = v.words.join(', '); $('voiceForget').hidden = !v.ready;
  $('voiceKey').placeholder = v.ready ? 'Đã có khóa, để trống nếu không đổi' : 'Dán khóa vào đây';
}
async function saveVoiceSet(body, said) {
  $('voiceErr').textContent = ''; $('voiceSave').disabled = $('voiceForget').disabled = true;
  try {
    const r = await fetch('/api/voice/setup', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body), signal: AbortSignal.timeout(30000) });
    if (!r.ok) throw new Error(await said(r));
    showVoiceSet(await r.json()); openVoiceSet(false); note(said);
  } catch (e) { $('voiceErr').textContent = e.name === 'Error' ? e.message : 'Lệnh chưa tới máy đích. Hãy thử lại.'; }
  $('voiceSave').disabled = $('voiceForget').disabled = false;
}
$('voiceSet').onsubmit = e => {
  e.preventDefault();
  const key = $('voiceKey').value.trim();
  if (!key && !voiceReady) { $('voiceErr').textContent = 'Hãy dán khóa Google.'; return; }
  saveVoiceSet({ key, words: $('voiceWords').value.split(/[,\n]/) }, key ? 'Đã lưu khóa. Bấm micro trên bàn phím để đọc.' : 'Đã lưu');
};
$('voiceForget').onclick = () => saveVoiceSet({ forget: true }, 'Đã gỡ khóa Google');
$('voiceNo').onclick = () => openVoiceSet(false);

/* ---- bảng phím tắt nhanh, lưu trên máy đích nên iPhone và iPad dùng chung ---- */
let quick = [], editing = false;
const keyNames = { ctrl: 'Ctrl', shift: 'Shift', alt: 'Alt', win: 'Win', enter: 'Enter', tab: 'Tab', esc: 'Esc', space: 'Dấu cách', backspace: 'Xóa lùi', delete: 'Delete', insert: 'Insert', left: '←', right: '→', up: '↑', down: '↓', home: 'Home', end: 'End', pageup: 'Page Up', pagedown: 'Page Down' };
const showKey = k => keyNames[k] || k.toUpperCase();
const combo = keys => keys.map(showKey).join(' + ');
async function loadQuick() {
  try {
    const r = await fetch('/api/shortcuts');
    if (r.ok) { quick = await r.json(); if (layer === 'quick') drawKeys(); }
  } catch {}
}
async function saveQuick(list) {
  try {
    const r = await fetch('/api/shortcuts', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(list) });
    if (!r.ok) throw new Error(await said(r));
    quick = list; return true;
  } catch (e) { note(e.message.startsWith('Phím') ? e.message : 'Chưa lưu được phím tắt. Hãy thử lại.', true); return false; }
}
function quickPanel() {
  const box = document.createElement('div'); box.id = 'quick'; box.classList.toggle('editing', editing);
  const tile = (top, sub, run, cls) => {
    const b = document.createElement('button'), a = document.createElement('span'); b.type = 'button'; b.className = cls || '';
    a.textContent = top; b.append(a);
    if (sub) { const c = document.createElement('span'); c.textContent = sub; b.append(c); }
    b.onclick = run; return b;
  };
  quick.forEach((q, i) => box.append(tile(q.name || combo(q.keys), q.name && combo(q.keys), () => {
    if (editing) editQuick(i); else { chase(); resetLive(); press(...q.keys); }
  })));
  box.append(tile('+ Thêm', '', () => editQuick(-1), 'add'));
  return box;
}
function editQuick(i) {
  const f = $('edit'), q = quick[i] || { name: '', keys: ['ctrl', 'c'] }, held = ['ctrl', 'shift', 'alt', 'win'];
  const main = q.keys.find(k => !held.includes(k)) || '';
  const opt = k => `<option value="${k.replace(/"/g, '&quot;')}"${k === main ? ' selected' : ''}>${k ? showKey(k) : 'Không có'}</option>`;
  const set = (name, list) => `<optgroup label="${name}">${list.map(opt).join('')}</optgroup>`;
  f.innerHTML = `<h2>${i < 0 ? 'Thêm phím tắt' : 'Sửa phím tắt'}</h2>
    <div class="four">${held.map(k => `<button type="button" data-hold="${k}" aria-pressed="${q.keys.includes(k)}">${showKey(k)}</button>`).join('')}</div>
    <label>Phím chính<select>${opt('')}${set('Chữ', [...'abcdefghijklmnopqrstuvwxyz'])}${set('Số', [...'0123456789'])}${set('Phím khác', Object.keys(keyNames).slice(4))}${set('Phím F', Array.from({ length: 12 }, (_, n) => 'f' + (n + 1)))}${set('Dấu', [..."-=[];',./`\\"])}</select></label>
    <label>Tên hiển thị, có thể bỏ trống<input maxlength="24" autocomplete="off" placeholder="Ví dụ: Lưu"></label>
    <div class="end">${i < 0 ? '' : '<button type="button" class="del">Xóa</button>'}<button type="button" class="no">Hủy</button><button class="primary">Lưu</button></div>`;
  f.querySelector('input').value = q.name;
  const close = () => { f.hidden = true; $('shade').hidden = true; };
  for (const b of f.querySelectorAll('[data-hold]')) b.onclick = () => b.setAttribute('aria-pressed', b.getAttribute('aria-pressed') !== 'true');
  f.querySelector('.no').onclick = close;
  const store = async list => { if (await saveQuick(list)) { close(); drawKeys(); } };
  if (i >= 0) f.querySelector('.del').onclick = () => store(quick.filter((_, n) => n !== i));
  f.onsubmit = e => {
    e.preventDefault();
    const keys = [...f.querySelectorAll('[data-hold][aria-pressed=true]')].map(b => b.dataset.hold), last = f.querySelector('select').value;
    if (last) keys.push(last);
    if (!keys.length) { note('Hãy chọn ít nhất một phím.', true); return; }
    const item = { name: f.querySelector('input').value.trim(), keys };
    store(i < 0 ? [...quick, item] : quick.map((x, n) => n === i ? item : x));
  };
  f.hidden = false; $('shade').hidden = false;
}

/* ---- ô soạn: đoạn dài, nhiều dòng ---- */
async function typeText(enter) {
  const s = $('text').value;
  const ev = [];
  if (s) ev.push({ t: 'text', s });
  if (enter) ev.push({ t: 'press', keys: ['enter'] });
  if (!ev.length) return;
  $('send').disabled = $('enter').disabled = true;
  try { await push(...ev); if ($('text').value === s) $('text').value = ''; grow(); } catch {}
  $('send').disabled = $('enter').disabled = false;
}
function grow() { const t = $('text'); t.style.height = '44px'; t.style.height = Math.min(132, t.scrollHeight + 2) + 'px'; }
$('text').addEventListener('input', grow);
$('compose').onsubmit = e => { e.preventDefault(); typeText(false); };
$('enter').onclick = () => typeText(true);
$('text').onkeydown = e => { if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && !touch) { e.preventDefault(); typeText(true); } };

/* ---- ảnh ---- */
const MAX = 3000;
async function prepare(file) {
  let img;
  try { img = await createImageBitmap(file, { imageOrientation: 'from-image' }); }
  catch { // Safari cũ chỉ đọc được HEIC qua thẻ ảnh
    const url = URL.createObjectURL(file);
    try { img = new Image(); img.src = url; await img.decode(); }
    catch { throw new Error('Thiết bị này không đọc được ảnh vừa chọn.'); }
    finally { URL.revokeObjectURL(url); }
  }
  const k = Math.min(1, MAX / Math.max(img.width, img.height));
  if (k === 1 && file.type === 'image/png') return file;
  // Vẽ lại để ảnh đúng chiều và là JPEG, kể cả khi iPhone đưa ảnh HEIC.
  const c = document.createElement('canvas');
  c.width = Math.round(img.width * k); c.height = Math.round(img.height * k);
  const x = c.getContext('2d'); x.fillStyle = '#fff'; x.fillRect(0, 0, c.width, c.height);
  x.drawImage(img, 0, 0, c.width, c.height); img.close?.();
  const b = await new Promise(r => c.toBlob(r, 'image/jpeg', 0.9));
  if (!b) throw new Error('Không xử lý được ảnh này.');
  return b;
}
let sending = Promise.resolve();
/* Thẻ tiến trình khi gửi ảnh, tệp. Cách tính giống progress.go. */
const sizeText = n => { let u = 'KB', v = n / 1024; for (const x of ['MB', 'GB', 'TB']) { if (v < 1000) break; u = x; v /= 1024; } return v.toFixed(v >= 100 || u === 'KB' ? 0 : 1).replace('.', ',') + ' ' + u; };
const leftText = s => s < 10 ? 'còn vài giây' : s < 60 ? `còn ${Math.ceil(s / 5) * 5} giây` : s < 3600 ? `còn ${Math.ceil(s / 60)} phút` : `còn ${Math.floor(s / 3600)} giờ ${Math.floor(s % 3600 / 60)} phút`;
let sendNow = null;
function showSend(name, info, percent) {
  $('send').hidden = false;
  $('sendName').textContent = name; $('sendInfo').textContent = info;
  $('sendPct').textContent = percent + '%'; $('sendBar').value = percent;
}
/* post gửi body và báo tiến trình; fetch không cho biết đã gửi được bao nhiêu. */
function post(path, body, name, lost) {
  return new Promise((done, fail) => {
    const x = sendNow = new XMLHttpRequest();
    let at = performance.now(), was = 0, speed = 0;
    showSend(name, 'Đang chuẩn bị', 0);
    x.open('POST', path);
    x.upload.onprogress = e => {
      if (!e.lengthComputable) return;
      const t = (performance.now() - at) / 1000;
      if (t >= .5) { const v = (e.loaded - was) / t; speed = speed ? speed + (v - speed) * Math.min(t / 4, 1) : v; at = performance.now(); was = e.loaded; }
      if (e.loaded >= e.total) return showSend(name, sizeText(e.total) + ', đang dán vào ứng dụng', 100);
      showSend(name, `${sizeText(e.loaded)} / ${sizeText(e.total)}` + (speed >= 1024 ? `, ${leftText((e.total - e.loaded) / speed)}` : ''), Math.floor(e.loaded * 100 / e.total));
    };
    x.onabort = () => fail(new Error('Đã dừng gửi.'));
    x.onerror = () => fail(new Error(lost));
    x.onload = () => {
      x.status >= 200 && x.status < 300 ? done() : fail(new Error(saidIn(x.responseText) || 'Chưa gửi được.'));
    };
    x.send(body);
  }).finally(() => { sendNow = null; });
}
let sendStopped = false;
$('sendStop').onclick = () => { sendStopped = true; sendNow?.abort(); };
function sendPhotos(files) { return sending = sending.then(() => sendAll([...files])); }
async function sendAll(files) {
  let done = 0;
  const many = files.length > 1, of = many ? ` ${files.length} ảnh` : ' ảnh';
  sendStopped = false;
  try {
    for (const f of files) {
      const name = many ? `Đang gửi ảnh ${done + 1}/${files.length}` : 'Đang gửi ảnh';
      showSend(name, 'Đang chuẩn bị', 0);
      const body = await prepare(f);
      if (sendStopped) throw new Error('Đã dừng gửi.');
      await fitApp(); // ảnh phải vào đúng ứng dụng đang điều khiển
      await post('/api/photo', body, name, 'Ảnh chưa tới máy đích. Kiểm tra kết nối rồi gửi lại.');
      if (++done < files.length) await new Promise(r => setTimeout(r, 900)); // chờ ứng dụng nhận xong ảnh trước
    }
    $('send').hidden = true; note(`Đã dán${of} vào ${app ? app.app : 'ứng dụng đang mở'}`); checkPasted();
  } catch (e) { $('send').hidden = true; note(e.message + (many ? ` Đã dán ${done}/${files.length} ảnh.` : ''), !sendStopped); }
}
for (const input of document.querySelectorAll('.pick')) input.onchange = e => {
  const files = [...e.target.files]; e.target.value = '';
  if (files.length) sendPhotos(files);
};
/* ---- ảnh qua ứng dụng Phím tắt ----
   Safari luôn hiện bảng Thư viện, Chụp ảnh, Chọn tệp. Phím tắt thì vào thẳng thư
   viện, gửi ảnh lên máy đích; quay lại đây thì trang lấy ảnh về rồi dán. */
const apple = /iPhone|iPad/.test(guess());
let viaShortcut = apple && localStorage.getItem('shortcut') === '1', sharing = false;
const shareLife = 10 * 60e3;
function pickByShortcut() {
  const t = [...crypto.getRandomValues(new Uint8Array(16))].map(b => b.toString(16).padStart(2, '0')).join('');
  localStorage.setItem('ticket', JSON.stringify([t, Date.now()]));
  // Gửi mã đi cùng lúc với việc rời trang: chờ trả lời thì Safari không cho mở ứng dụng nữa.
  fetch('/api/share', { method: 'POST', keepalive: true, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ ticket: t }) })
    .then(async r => { if (!r.ok) note(await said(r), true); }, () => note('Chưa tới được máy đích. Hãy thử lại.', true));
  location.href = 'shortcuts://run-shortcut?name=HRemote&input=text&text=' + encodeURIComponent(`${location.origin}/api/share/photos?t=${t}`);
}
for (const input of document.querySelectorAll('.pick')) input.addEventListener('click', e => { if (viaShortcut) { e.preventDefault(); pickByShortcut(); } });
async function collectShared() {
  if (sharing || document.hidden) return;
  let t, born;
  try { [t, born] = JSON.parse(localStorage.getItem('ticket')); } catch { return; }
  if (Date.now() - born > shareLife) { localStorage.removeItem('ticket'); return; }
  sharing = true;
  try {
    for (const end = Date.now() + 20e3; !document.hidden;) {
      const s = await (await fetch('/api/share?t=' + t)).json();
      if (s.fault) { note(s.fault, true); break; }
      if (s.state === 'gone') { if (Date.now() - born > 5e3) localStorage.removeItem('ticket'); break; }
      if (s.state === 'ready') {
        localStorage.removeItem('ticket'); note('Đang lấy ảnh vừa chọn', false, true);
        const files = [];
        for (let n = 0; n < s.count; n++) {
          const r = await fetch(`/api/share/photo?t=${t}&n=${n}`);
          if (!r.ok) throw new Error();
          files.push(await r.blob());
        }
        note(''); await sendPhotos(files);
        await fetch('/api/share/end', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ ticket: t }) });
        break;
      }
      if (s.state === 'receive') note('Đang nhận ảnh từ Phím tắt', false, true);
      else if (Date.now() > end) break; // chưa chọn ảnh; lần sau quay lại sẽ hỏi tiếp
      await new Promise(r => setTimeout(r, 700));
    }
  } catch { note('Chưa lấy được ảnh vừa chọn. Bấm Ảnh để chọn lại.', true); }
  sharing = false;
}
document.addEventListener('visibilitychange', collectShared); addEventListener('pageshow', collectShared);
/* ---- tệp bất kỳ, gửi nguyên bản ---- */
function sendFiles(files) { return sending = sending.then(async () => {
  const body = new FormData(), what = files.length > 1 ? files.length + ' tệp' : files[0].name;
  for (const f of files) body.append('f', f, f.name);
  sendStopped = false;
  try {
    await fitApp();
    await post('/api/attach', body, 'Đang gửi ' + what, 'Tệp chưa tới máy đích. Kiểm tra kết nối rồi gửi lại.');
    $('send').hidden = true; note(`Đã dán ${what} vào ${app ? app.app : 'ứng dụng đang mở'}`); checkPasted();
  } catch (e) { $('send').hidden = true; note(e.message, !sendStopped); }
}); }
function attachPicked(e) {
  const files = [...e.target.files]; e.target.value = '';
  if (files.length) sendFiles(files);
}
$('shot').onclick = async () => {
  let stream;
  try { stream = await navigator.mediaDevices.getDisplayMedia({ video: true }); } catch { return; }
  try {
    const v = document.createElement('video'); v.srcObject = stream; v.muted = true; await v.play();
    await new Promise(r => setTimeout(r, 400));
    const c = document.createElement('canvas'); c.width = v.videoWidth; c.height = v.videoHeight;
    c.getContext('2d').drawImage(v, 0, 0);
    await sendPhotos([await new Promise(r => c.toBlob(r, 'image/png'))]);
  } catch { note('Không chụp được màn hình.', true); }
  finally { stream.getTracks().forEach(t => t.stop()); }
};
const images = dt => [...dt.files].filter(f => f.type.startsWith('image/'));
addEventListener('paste', e => {
  const box = e.target.closest?.('input, textarea');
  if (box && box !== live && box !== $('text')) return; // ô cài đặt của trang, như ô khóa Google
  const f = images(e.clipboardData);
  if (f.length) { e.preventDefault(); sendPhotos(f); return; }
  const s = e.clipboardData.getData('text/plain');
  if (s && document.activeElement !== $('text')) { e.preventDefault(); resetLive(); act({ t: 'text', s }); }
});
// Lấy chữ hoặc ảnh vừa chép trên thiết bị này. iPhone sẽ hỏi lại bằng nút Dán của nó.
async function pasteHere() {
  try {
    const files = [], texts = [];
    for (const item of await navigator.clipboard.read()) {
      const pic = item.types.find(t => t.startsWith('image/'));
      if (pic) files.push(await item.getType(pic));
      else if (item.types.includes('text/plain')) texts.push(await (await item.getType('text/plain')).text());
    }
    if (files.length) return sendPhotos(files);
    if (!texts.join('')) return note('Chưa có chữ hay ảnh nào được chép trên thiết bị này.', true);
    resetLive(); act({ t: 'text', s: texts.join('\n') });
  } catch { note('Chưa dán được. Hãy chép lại rồi chọn Dán khi thiết bị hỏi.', true); }
}
addEventListener('dragover', e => e.preventDefault());
addEventListener('drop', e => {
  e.preventDefault(); const all = [...e.dataTransfer.files], f = images(e.dataTransfer);
  if (all.length) f.length === all.length ? sendPhotos(f) : sendFiles(all);
});

/* ---- các phím ---- */
const phone = !touch ? 'máy này' : guess();
const arrow = d => `<svg class="i" viewBox="0 0 24 24" aria-hidden="true"><path d="${d}"/></svg>`;
const K = {
  esc: ['Esc', 'esc'], tab: ['Tab', 'tab'], enter: ['Enter', 'enter'],
  left: [arrow('M19 12H5M11 6l-6 6 6 6'), 'left'], right: [arrow('M5 12h14M13 6l6 6-6 6'), 'right'],
  up: [arrow('M12 19V5M6 11l6-6 6 6'), 'up'], down: [arrow('M12 5v14M6 13l6 6 6-6'), 'down'],
  back: [arrow('M9 5h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H9l-6-7zM12 9.5l5 5M17 9.5l-5 5'), 'backspace'],
  line: ['Xuống dòng', 'shift', 'enter'], all: ['Chọn hết', 'ctrl', 'a'], copy: ['Chép', 'ctrl', 'c'], cut: ['Cắt', 'ctrl', 'x'],
  paste: ['Dán', 'ctrl', 'v'], undo: ['Hoàn tác', 'ctrl', 'z'], swap: ['Đổi cửa sổ', 'alt', 'tab'], win: ['Windows', 'win'],
};
const names = { left: 'Sang trái', right: 'Sang phải', up: 'Lên', down: 'Xuống', back: 'Xóa lùi' };
function plain(label, run) {
  const b = document.createElement('button'); b.type = 'button'; b.innerHTML = label; b.onclick = () => run(b);
  return b;
}
function key(id) {
  const [label, ...keys] = K[id];
  const run = () => { chase(); resetLive(); if (keys.length === 1) pressWith(...keys); else press(...keys); };
  if (!names[id]) return plain(label, run);
  // Mũi tên và xóa: giữ thì lặp lại.
  const b = plain(label, () => { if (!repeated) run(); repeated = false; });
  let timer, repeated = false;
  b.className = 'sq'; b.setAttribute('aria-label', names[id]);
  b.addEventListener('pointerdown', () => { repeated = false; timer = setTimeout(function again() { repeated = true; run(); timer = setTimeout(again, 70); }, 420); });
  for (const t of ['pointerup', 'pointercancel', 'pointerleave']) b.addEventListener(t, () => clearTimeout(timer));
  return b;
}
function mod(label, k) {
  const b = plain(label, () => setMod(k, ((mods.get(k) || 0) + 1) % 3));
  b.dataset.mod = k; b.setAttribute('aria-pressed', false);
  return b;
}
const pasteButton = () => plain('Dán từ ' + phone, () => { openMenu(false); pasteHere(); });
function swapLang() {
  if (lockedViet !== null) { note('Lúc này chưa gõ dấu được'); return; }
  viet = !viet; localStorage.setItem('viet', viet ? '1' : '0'); endWord(); drawKeys(); showLang();
  note(viet ? 'VI: gõ dấu tiếng Việt kiểu Telex' : 'EN: gõ không dấu');
}
function showLang() { $('lang').firstChild.textContent = viet ? 'VI' : 'EN'; $('lang').setAttribute('aria-label', viet ? 'Đang gõ tiếng Việt, bấm để tắt dấu' : 'Đang gõ không dấu, bấm để gõ tiếng Việt'); }
$('lang').onclick = swapLang; showLang();
$('toPhone').onclick = () => useKeyboard(false);
$('hideMine').onclick = () => $('hideKeys').click();
/* Hàng phím phía trên bàn phím; thứ tự do người dùng xếp, nhớ trên từng thiết bị. */
const strip = new Map([
  // Thứ tự mặc định do người dùng chọn ngày 24/12/2026.
  ...['tab', 'copy', 'paste', 'all'].map(id => [id, key(id)]),
  ...['win', 'ctrl', 'shift', 'alt'].map(k => ['mod-' + k, mod(k[0].toUpperCase() + k.slice(1), k)]),
  ...['esc', 'left', 'right', 'up', 'down'].map(id => [id, key(id)]),
  ['phone', pasteButton()],
  ...['cut', 'undo', 'swap', 'line'].map(id => [id, key(id)]),
]);
let saved = null;
try { saved = JSON.parse(localStorage.getItem('strip')); } catch {}
function layStrip(ids) { // bản sau có thêm phím mới thì phím đó đứng cuối
  const known = Array.isArray(ids) ? ids.filter(id => strip.has(id)) : [];
  $('keys').append(...[...new Set([...known, ...strip.keys()])].map(id => strip.get(id)));
}
layStrip(saved);
const chips = $('order').querySelector('.chips');
function keepOrder() {
  const ids = [...chips.children].map(c => c.dataset.id);
  localStorage.setItem('strip', JSON.stringify(ids)); layStrip(ids);
}
function drawOrder() {
  const now = [...$('keys').children];
  chips.replaceChildren(...[...strip].sort((a, b) => now.indexOf(a[1]) - now.indexOf(b[1])).map(([id, b]) => {
    const c = plain(b.innerHTML, () => {}); c.dataset.id = id; c.setAttribute('aria-label', (b.ariaLabel || b.textContent) + ', kéo để đổi chỗ');
    return c;
  }));
}
let carried = null;
chips.addEventListener('pointerdown', e => {
  const c = e.target.closest('button');
  if (!c || carried) return;
  const r = c.getBoundingClientRect();
  carried = { c, id: e.pointerId, dx: e.clientX - r.left, dy: e.clientY - r.top };
  chips.setPointerCapture(e.pointerId); c.classList.add('held');
});
chips.addEventListener('pointermove', e => {
  if (carried?.id !== e.pointerId) return;
  const { c, dx, dy } = carried, over = document.elementFromPoint(e.clientX, e.clientY)?.closest('#order .chips button');
  if (over && over !== c) { // tiến thì đứng sau ô đó, lùi thì đứng trước
    if (c.compareDocumentPosition(over) & Node.DOCUMENT_POSITION_FOLLOWING) over.after(c); else over.before(c);
  }
  c.style.transform = '';
  const r = c.getBoundingClientRect();
  c.style.transform = `translate(${e.clientX - dx - r.left}px,${e.clientY - dy - r.top}px)`;
});
for (const t of ['pointerup', 'pointercancel']) chips.addEventListener(t, e => {
  if (carried?.id !== e.pointerId) return;
  carried.c.classList.remove('held'); carried.c.style.transform = ''; carried = null; keepOrder();
});
chips.addEventListener('keydown', e => { // bàn phím rời của iPad
  const c = e.target, by = { ArrowLeft: c.previousElementSibling, ArrowRight: c.nextElementSibling }[e.key];
  if (!by) return;
  e.preventDefault(); e.stopPropagation();
  if (e.key === 'ArrowLeft') by.before(c); else by.after(c);
  c.focus(); keepOrder();
});
function openOrder(on) {
  if (on) { openMenu(false); drawOrder(); $('keys').scrollLeft = 0; }
  $('order').hidden = $('shade').hidden = !on;
}
/* Hình mô phỏng: một màn máy tính nhỏ có cửa sổ, ngón tay là chấm tròn. */
function demo(group, kind) {
  const two = group === 'two', tap = group === 'tap', auto = kind === 'auto';
  const inner = kind === 'scroll' || auto ? 'roll' : '', outer = kind === 'pan' || auto ? 'move' : kind === 'zoom' ? 'grow' : '';
  const lines = Array.from({ length: 11 }, (_, i) => `<rect class="ln${i % 4 === 1 ? ' hot' : ''}" x="4" y="${4 + i * 7}" width="${[34, 26, 38, 30][i % 4]}" height="3" rx="1.5"/>`).join('');
  const icons = [0, 1, 2, 3, 4].map(i => `<rect class="ico" x="98" y="${10 + i * 20}" width="10" height="10" rx="2.5"/>`).join('');
  const tip = (x, y, cls) => `<circle class="tip ${cls}" cx="${x}" cy="${y}" r="5.5"/>`;
  const tips = auto ? tip(44, 56, 'tipA') + tip(88, 60, 'tipB') : two ? tip(38, 56, 'up') + tip(54, 54, 'up') : tip(46, 56, tap ? 'tap2' : 'up');
  return `<svg class="demo" viewBox="0 0 120 72" aria-hidden="true"><g class="${auto ? 'both' : ''}"><g class="${outer}"><rect class="desk" width="120" height="104"/>${icons}<rect class="win" x="14" y="8" width="60" height="58" rx="3"/><rect class="cap" x="14" y="8" width="60" height="7" rx="3"/><svg x="16" y="16" width="56" height="48"><g class="${inner}">${lines}</g></svg></g>${tips}</g></svg>`;
}
for (const [k, [title, kinds]] of Object.entries(styles)) {
  const h = document.createElement('h3'), set = document.createElement('div');
  h.textContent = title; set.className = 'set'; set.setAttribute('role', 'radiogroup'); set.setAttribute('aria-label', title);
  const mark = () => { for (const b of set.children) b.setAttribute('aria-checked', b.dataset.v === style[k]); };
  for (const [v, text] of Object.entries(kinds)) {
    const b = plain(demo(k, v), () => { style[k] = v; localStorage.setItem('style-' + k, v); mark(); });
    b.append(text); b.dataset.v = v; b.setAttribute('role', 'radio'); set.append(b);
  }
  mark(); $('styles').lastElementChild.before(h, set);
}
function openShare(on) { if (on) openMenu(false); $('share').hidden = $('shade').hidden = !on; if (on) $('share').scrollTop = 0; }
function setShortcut(on) {
  viaShortcut = on; localStorage.setItem('shortcut', on ? '1' : '0'); shareBtn.show(on ? 'Bật' : 'Tắt'); openShare(false);
  note(on ? 'Nút Ảnh sẽ mở Phím tắt' : 'Nút Ảnh dùng bảng chọn của iPhone');
}
$('shareOn').onclick = () => setShortcut(true);
$('shareOff').onclick = () => setShortcut(false);
function openStyles(on) { if (on) openMenu(false); $('styles').hidden = $('shade').hidden = !on; if (on) $('styles').scrollTop = 0; }
$('stylesDone').onclick = () => openStyles(false);
$('orderDone').onclick = () => openOrder(false);
$('orderReset').onclick = () => { localStorage.removeItem('strip'); layStrip(); drawOrder(); };

function grid(cls, ...items) { const d = document.createElement('div'); d.className = 'grid ' + cls; d.append(...items); return d; }
// Các thẻ của bảng Thêm: việc hay dùng luôn ở trên, phần còn lại chia ba thẻ.
const pages = [];
function tab(name, body) {
  const b = plain(name, () => pickTab(b));
  b.setAttribute('role', 'tab'); body.setAttribute('role', 'tabpanel'); body.setAttribute('aria-label', name);
  pages.push([b, body]);
}
function pickTab(b) { for (const [x, body] of pages) { x.setAttribute('aria-selected', x === b); body.hidden = x !== b; } }
function openMenu(on) { $('menu').hidden = $('shade').hidden = !on; $('more').setAttribute('aria-expanded', on); }
$('more').onclick = () => openMenu($('menu').hidden);
$('shade').onclick = () => { openMenu(false); $('edit').hidden = $('order').hidden = $('styles').hidden = $('share').hidden = $('voiceSet').hidden = $('apps').hidden = $('sizes').hidden = true; };
const closing = b => { b.addEventListener('click', () => openMenu(false)); return b; };
const icons = {
  clip: 'M20 11.5l-8.1 8.1a5 5 0 0 1-7.1-7.1l8.5-8.5a3.3 3.3 0 0 1 4.7 4.7l-8.5 8.5a1.7 1.7 0 0 1-2.4-2.4l7.8-7.8',
  scan: 'M4 8V5a1 1 0 0 1 1-1h3M16 4h3a1 1 0 0 1 1 1v3M20 16v3a1 1 0 0 1-1 1h-3M8 20H5a1 1 0 0 1-1-1v-3M8 8.5h8M8 12h8M8 15.5h5',
  swap: 'M8 4h10a2 2 0 0 1 2 2v8M4 10a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2z', win: 'M4 5h7v6.5H4zM13 5h7v6.5h-7zM4 13.5h7V20H4zM13 13.5h7V20h-7z',
  view: 'M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5', update: 'M12 4v11M7 10.5l5 5 5-5M5 20h14', mon: 'M3 5h13v9H3zM8 18h13V9M7 18h2',
  size: 'M3 5h18v12H3zM8 20.5h8M8 13.5v-2.5M8 13.5h2.5M16 8.5v2.5M16 8.5h-2.5',
  paste: 'M9 4h6v3H9zM9 5.5H6V20h5M15 5.5h3V10M13 16h8M18 13l3 3-3 3', close: 'M6 6l12 12M18 6L6 18',
};
const openScan = () => { location.href = '/scan/'; };
for (const b of document.querySelectorAll('.toScan')) b.onclick = openScan;
// Kèm tệp chỉ có trong bảng Thêm; dải nút dưới bàn phím dành chỗ cho Quét giấy tờ.
function attachTile() {
  const b = document.createElement('label'), pick = document.createElement('input'); b.className = 'btn'; pick.type = 'file'; pick.multiple = true;
  b.innerHTML = arrow(icons.clip); b.append(pick, 'Kèm tệp'); pick.onchange = e => { openMenu(false); attachPicked(e); };
  return b;
}
const withIcon = (b, id, label) => { b.innerHTML = arrow(icons[id]); b.append(label); return b; };
// Dòng tùy chỉnh: công tắc khi có on, không thì hiện giá trị đang chọn.
function item(name, hint, run) {
  const b = plain('', run), text = document.createElement('span'), end = document.createElement('em');
  text.append(name); if (hint) { const s = document.createElement('small'); s.textContent = hint; text.append(s); }
  b.append(text, end); b.className = 'item';
  b.show = (value, on) => {
    if (on === undefined) { end.textContent = value; return; }
    if (b.lastChild === end) { end.replaceWith(document.createElement('i')); b.setAttribute('role', 'switch'); }
    b.setAttribute('aria-checked', on);
  };
  return b;
}
const fastBtn = item('Hình nhanh hơn, bớt nét', '', () => { fast = !fast; localStorage.setItem('fast4', fast ? '1' : '0'); setFast(); link.tune(); });
const setFast = () => fastBtn.show('', fast);
let sound = localStorage.getItem('sound') === '1';
const soundBtn = item('Nghe tiếng máy đích', '', () => { sound = !sound; localStorage.setItem('sound', sound ? '1' : '0'); soundBtn.show('', sound); link.sound(); });
soundBtn.show('', sound);
setFast();
const monBtn = closing(withIcon(plain('', () => { mon = (mon + 1) % monitors; restart(); zoom = 1; spot = null; }), 'mon', 'Màn khác'));
monBtn.id = 'monBtn'; monBtn.hidden = true;
const autoBtn = item('Bàn phím tự hiện', 'Khi bấm vào ô nhập trên máy đích', () => { autoKeys = !autoKeys; localStorage.setItem('autokeys', autoKeys ? '1' : '0'); setAuto(); });
const setAuto = () => autoBtn.show('', autoKeys);
setAuto(); autoBtn.hidden = !touch;
const hardBtn = item('Bàn phím rời', 'Ẩn bàn phím ảo khi có bàn phím thật', () => {
  const all = Object.keys(keyboards); keyMode = all[(all.indexOf(keyMode) + 1) % all.length];
  localStorage.setItem('hardmode', keyMode); hardBtn.show(keyboards[keyMode]); setHard(guessHard());
});
hardBtn.show(keyboards[keyMode]); hardBtn.hidden = !touch;
const speedBtn = item('Tốc độ chuột', '', () => { speed = (speed + 1) % speeds.length; localStorage.setItem('speed', speed); setSpeed(); });
const setSpeed = () => speedBtn.show(speeds[speed][0][0].toUpperCase() + speeds[speed][0].slice(1));
setSpeed(); speedBtn.hidden = !touch;
const dragBtn = closing(item('Kéo để chọn chữ', '', () => {
  dragMode = !dragMode; dragBtn.show('', dragMode);
  note(dragMode ? 'Vuốt một ngón để chọn chữ hoặc kéo' : 'Đã tắt kéo để chọn chữ');
}));
dragBtn.show('', false);
const viewBtn = closing(withIcon(plain('', () => {
  glide(); quiet = true; before = null;
  if (roomy()) { zoom = 1; layout(); return; }
  // Lấp đầy màn điện thoại, giữ chỗ vừa dùng ở giữa.
  const W = stageW(), H = stageH(), w = canvas.width * scale, h = canvas.height * scale;
  const at = spot || (inside({ x: cx, y: cy }) ? { x: cx, y: cy } : { x: .5, y: .5 });
  zoom = Math.min(8, Math.max(2, W / w, H / h)); layout();
  panX = W / 2 - at.x * canvas.width * scale; panY = H / 2 - at.y * canvas.height * scale; layout();
}), 'view', 'Phóng to'));
viewBtn.id = 'viewBtn';
const sizeBtn = withIcon(plain('', () => openSizes(true)), 'size', 'Cỡ màn hình');
sizeBtn.hidden = !touch || phone === 'iPad'; // iPad có nút riêng trên thanh chính
const stylesBtn = item('Kiểu thao tác', 'Một ngón và hai ngón làm gì', () => openStyles(true));
stylesBtn.show('Mở'); stylesBtn.hidden = !touch;
const shareBtn = item('Nút Ảnh vào thẳng thư viện', 'Dùng ứng dụng Phím tắt của iPhone', () => openShare(true));
shareBtn.show(viaShortcut ? 'Bật' : 'Tắt'); shareBtn.hidden = !apple;
const voiceBtn = item('Nhập bằng giọng nói', 'Google nhận diện và sửa câu', () => openVoiceSet(true));
voiceBtn.show('Mở'); voiceBtn.hidden = !touch;
const orderBtn = item('Sắp xếp hàng phím', 'Dải phím phía trên bàn phím', () => openOrder(true));
orderBtn.show('Mở');
const meterBtn = closing(item('Đo độ mượt khi vuốt', 'Hiện số đo sau mỗi cú vuốt', () => {
  metering = !metering; localStorage.setItem('meter', metering ? '1' : '0'); meterBtn.show('', metering);
  note(metering ? 'Vuốt để cuộn, rồi chụp màn hình dòng số hiện ra' : '');
}));
meterBtn.show('', metering); meterBtn.hidden = !touch;
const updateBtn = closing(item('Cập nhật HRemote trên máy đích', '', updateNow));
updateBtn.show(myVersion);
const head = document.createElement('header'), shut = withIcon(plain('', () => openMenu(false)), 'close', '');
shut.setAttribute('aria-label', 'Đóng');
const ver = document.createElement('small'); ver.id = 'menuVer'; head.append('Thêm', ver, shut); $('menu').append(head);
$('menu').append(grid('acts', viewBtn, closing(withIcon(key('swap'), 'swap', 'Đổi cửa sổ')), closing(withIcon(key('win'), 'win', 'Windows')), withIcon(pasteButton(), 'paste', 'Dán từ ' + phone), attachTile(), withIcon(plain('', openScan), 'scan', 'Quét giấy tờ'), sizeBtn, monBtn));
tab('Phím', grid('keys', key('esc'), key('tab'), key('enter'), key('back'), key('left'), key('up'), key('down'), key('right')));
tab('Sửa chữ', grid('', key('all'), key('copy'), key('cut'), key('paste'), key('undo')));
const tuning = document.createElement('div'); tuning.className = 'list'; tuning.append(stylesBtn, voiceBtn, orderBtn, shareBtn, hardBtn, autoBtn, speedBtn, dragBtn, fastBtn, soundBtn, meterBtn, updateBtn);
tab('Tùy chỉnh', tuning);
const tabs = document.createElement('div'); tabs.className = 'tabs'; tabs.setAttribute('role', 'tablist'); tabs.append(...pages.map(p => p[0]));
$('menu').append(tabs, ...pages.map(p => p[1])); pickTab(pages[0][0]);

/* ---- điều khiển riêng một ứng dụng ----
   Máy đích thu cửa sổ theo khổ khung này rồi chỉ gửi hình phần đó. app là ứng dụng
   đã chọn; single (trên kia) là hình đang hiện có đúng là của nó không. */
const widths = { near: ['Chữ to', 1], mid: ['Vừa', 1.25], far: ['Thấy nhiều', 1.8] };
const press1 = (name, ...keys) => ({ name, keys }), opens = (name, ...keys) => ({ name, keys, picks: true });
// Phím tắt lấy từ tài liệu của Claude Desktop, thẻ Code; bảng nào mở ra thì chọn bằng số.
const claudeActs = [press1('Phiên mới', 'ctrl', 'n'), press1('Phiên trước', 'ctrl', 'shift', '['), press1('Phiên sau', 'ctrl', 'shift', ']'),
  opens('Chế độ', 'ctrl', 'shift', 'm'), opens('Mô hình', 'ctrl', 'shift', 'i'), opens('Mức nghĩ', 'ctrl', 'shift', 'e'),
  press1('Dừng', 'esc'), press1('Thay đổi', 'ctrl', 'shift', 'd'), press1('Kiểu xem', 'ctrl', 'o')];
const shellActs = [press1('Enter', 'enter'), press1('↑', 'up'), press1('↓', 'down'), press1('1', '1'), press1('2', '2'), press1('3', '3'),
  press1('Đổi chế độ', 'shift', 'tab'), press1('Dừng', 'esc'), press1('Ctrl + C', 'ctrl', 'c')];
const actsFor = { claude: claudeActs, windowsterminal: shellActs, cmd: shellActs, powershell: shellActs, pwsh: shellActs };
let picking;
function drawActs(picks) {
  clearTimeout(picking);
  const list = !app ? [] : picks ? [...'123456'].map(n => press1(n, n)).concat(press1('Đóng', 'esc')) : actsFor[app.exe] || [];
  $('appActs').replaceChildren(...list.map(a => plain(a.name, () => { press(...a.keys); if (picks || a.picks) drawActs(a.picks); })));
  $('appActs').scrollLeft = 0;
  if (picks) picking = setTimeout(drawActs, 10000);
}
const wideOf = a => widths[localStorage.getItem('wide-' + a.exe)] ? localStorage.getItem('wide-' + a.exe) : 'mid';
async function askApps(body) {
  const r = await fetch('/api/apps', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body), signal: AbortSignal.timeout(10000) });
  if (!r.ok) throw new Error(r.status === 404 ? 'Máy đích cần bản HRemote mới hơn.' : await said(r));
}
const appFail = e => note(e.name === 'Error' ? e.message : 'Lệnh chưa tới máy đích. Hãy thử lại.', true);
let fitting = null, fitLater, fitAgain = 0;
// fitApp đưa ứng dụng lên trước và thu theo khung hiện tại; các lần gọi chồng nhau dùng chung một lệnh.
function fitApp() {
  if (!app) return Promise.resolve();
  clearTimeout(fitLater); measureDock();
  const a = app, w = Math.round(stageW()), h = Math.round(stageH());
  if (w < 100 || h < 50) return Promise.resolve();
  const now = (fitting || Promise.resolve()).catch(() => {}).then(() => app === a ? askApps({ do: 'open', id: a.id, w, h, wide: widths[wideOf(a)][1] }) : null);
  fitting = now; now.catch(() => {}).then(() => { if (fitting === now) fitting = null; });
  return now;
}
// Xoay máy, mở hoặc đóng bàn phím: chờ khung đứng yên rồi mới đổi cỡ cửa sổ.
let fitW = 0, fitH = 0;
function refit() {
  if (!app || Math.abs(stageW() - fitW) < 2 && Math.abs(stageH() - fitH) < 2) return;
  clearTimeout(fitLater);
  fitLater = setTimeout(() => { fitW = stageW(); fitH = stageH(); fitApp().catch(appFail); }, 250);
}
function setApp(a) {
  app = a; $('front').hidden = true;
  if (a) sessionStorage.setItem('app', JSON.stringify({ id: a.id, app: a.app, exe: a.exe })); else sessionStorage.removeItem('app');
  $('appbar').hidden = !a; $('openApps').setAttribute('aria-pressed', !!a);
  $('appName').firstElementChild.textContent = a ? a.app : '';
  drawActs(); measureDock(); layout();
}
async function openApp(a) {
  const old = app;
  openApps(false); note('Đang mở ' + a.app, false, true); setApp(a);
  fitW = stageW(); fitH = stageH();
  try { await fitApp(); note(''); restart(); }
  catch (e) { if (app === a) setApp(null); if (old) askApps({ do: 'close' }).catch(() => {}); appFail(e); }
}
function closeApp(why) {
  if (!app) return;
  const last = fitting || Promise.resolve();
  setApp(null); clearTimeout(fitLater); restart();
  last.catch(() => {}).then(() => { if (!app) return askApps({ do: 'close' }); }).catch(() => {});
  if (why) note(why);
}
function sawApp(h) {
  if (!app) return;
  if (h.gone) { closeApp(app.app + ' đã đóng hoặc bị thu nhỏ'); return; }
  // Máy đích đã trả cửa sổ về chỗ cũ (mất kết nối lâu, vừa cập nhật): thu lại.
  if (h.app && !h.held && !fitting && performance.now() - fitAgain > 3000) { fitAgain = performance.now(); fitApp().catch(appFail); }
  const f = h.front;
  $('front').hidden = !f;
  if (f) { front = f; $('frontText').textContent = f.app + ' vừa hiện lên trước ' + app.app; $('frontBack').textContent = 'Quay lại ' + app.app; }
}
let front = null;
$('frontGo').onclick = () => openApp(front);
$('frontBack').onclick = () => { $('front').hidden = true; fitApp().catch(appFail); };
// Ảnh dán bằng Ctrl + V nên ô nhập phải đang được chọn.
async function checkPasted() {
  if (!app) return;
  try { if (await (await fetch('/api/focus')).json() === 'other') note('Nếu chưa thấy ảnh, bấm vào ô nhập rồi gửi lại', false, true); } catch {}
}
function face(a) {
  const f = document.createElement(a.icon ? 'img' : 'b'); f.className = 'face';
  if (a.icon) { f.src = a.icon; f.alt = ''; } else if (a.sign) f.innerHTML = arrow(a.sign); else f.textContent = a.app.slice(0, 1).toUpperCase();
  return f;
}
function appRow(a, on, run) {
  const b = item(a.app, a.title, run); b.prepend(face(a)); b.setAttribute('aria-current', on);
  return b;
}
async function openApps(on) {
  if (on) openMenu(false);
  $('apps').hidden = $('shade').hidden = !on;
  if (!on) return;
  $('wide').hidden = $('wideTitle').hidden = !app;
  if (app) $('wide').replaceChildren(...Object.entries(widths).map(([k, [name]]) => {
    const b = plain(name, () => { localStorage.setItem('wide-' + app.exe, k); openApps(false); fitApp().catch(appFail); });
    b.setAttribute('role', 'radio'); b.setAttribute('aria-selected', wideOf(app) === k); b.setAttribute('aria-checked', wideOf(app) === k);
    return b;
  }));
  const say = text => { const p = document.createElement('p'); p.className = 'item'; p.style.margin = 0; p.textContent = text; $('appList').replaceChildren(p); };
  if (!$('appList').childElementCount) say('Đang hỏi máy đích');
  try {
    const r = await fetch('/api/apps', { signal: AbortSignal.timeout(10000) });
    if (!r.ok) throw new Error();
    const list = (await r.json()).sort((a, b) => (b.exe === 'claude') - (a.exe === 'claude'));
    const rows = list.map(a => appRow(a, app?.id === a.id, () => openApp(a)));
    rows.push(appRow({ app: 'Cả màn hình', title: 'Thấy mọi thứ trên máy đích', sign: icons.mon }, !app, () => { openApps(false); closeApp(); }));
    $('appList').replaceChildren(...rows);
  } catch { say('Chưa hỏi được máy đích. Đóng bảng này rồi thử lại.'); }
}
$('openApps').onclick = () => openApps($('apps').hidden);
$('appName').onclick = () => openApps(true);
$('appOut').onclick = () => closeApp();
$('appLess').onclick = () => askApps({ do: 'smaller', id: app.id }).catch(appFail);
$('appMore').onclick = () => askApps({ do: 'bigger', id: app.id }).catch(appFail);
stage.addEventListener('pointerdown', () => { if (picking) drawActs(); });
document.querySelector('#appbar').addEventListener('mousedown', e => e.preventDefault()); // không lấy mất bàn phím
try { const a = JSON.parse(sessionStorage.getItem('app')); if (a?.id) setApp(a); } catch {}

/* ---- cỡ màn hình ----
   Chọn trong các cỡ máy đích nhận được cỡ hợp nhất với khung hình trên thiết bị này.
   Máy đích chỉ đổi thử (display.go); thấy hình ở cỡ mới rồi trang mới báo giữ, nên
   hỏng giữa chừng thì sau 15 giây máy đích tự về cỡ cũ. */
let fill = localStorage.getItem('fill') === '1', slim = localStorage.getItem('slim') === '1', sizes = null, sizing = false, filled = 0;
const sameSize = (a, b) => !!a && !!b && a.w === b.w && a.h === b.h, sizeName = m => `${m.w} × ${m.h}`;
function fillStage() { // lấp đầy: cạnh thừa nằm ngoài khung, kéo để xem
  if (!fill || single) return;
  const w = canvas.width * scale / zoom, h = canvas.height * scale / zoom;
  zoom = filled = Math.max(1, stageW() / w, stageH() / h);
  panX = (stageW() - w * zoom) / 2; panY = (stageH() - h * zoom) / 2;
}
function setFill(on) {
  fill = on; localStorage.setItem('fill', on ? '1' : '0');
  zoom = 1; before = null; layout(); fillStage(); glide(); layout(); drawFill();
}
function drawFill() {
  $('fill').replaceChildren(...[['Thấy hết', false], ['Lấp đầy', true]].map(([name, on]) => {
    const b = plain(name, () => setFill(on));
    b.setAttribute('role', 'radio'); b.setAttribute('aria-selected', fill === on); b.setAttribute('aria-checked', fill === on);
    return b;
  }));
}
function setSlim(on) {
  slim = on; localStorage.setItem('slim', on ? '1' : '0'); $('app').classList.toggle('slim', on); $('app').classList.remove('open');
  slimBtn.show('', on); measureDock(); layout(); fillStage(); layout();
  if (!$('sizes').hidden) drawSizes();
}
// Mở thanh tạm khi đang thu gọn: thanh nằm đè, hình đứng yên.
$('mini').onclick = () => $('app').classList.add('open');
const slimBtn = item('Thu gọn thanh nút', 'Hình dùng hết màn, thanh nằm sau tay nắm ở mép phải', () => setSlim(!slim));
const autoSizeBtn = item('Tự về 1920 × 1080', 'Thoát ra thì máy đích tự về cỡ gốc', () => { autoSize = !autoSize; localStorage.setItem('autosize', autoSize ? '1' : '0'); autoSizeBtn.show('', autoSize); drawSizes(); (autoSize ? link.lend() : link.giveBack()).catch(() => {}); });
autoSizeBtn.show('', autoSize); autoSizeBtn.hidden = !handheld;
$('sizesMore').append(autoSizeBtn, slimBtn);
/* Ba cỡ đề xuất cho màn nằm ngang: tỉ lệ sát khung hình được tính nặng nhất, rồi tới bề
   ngang mong muốn. Khung 1210 điểm (iPad Pro 11 inch) thì là khoảng 1280, 1600 và 2200. */
function bestSizes(list, W, H) {
  const wide = Math.max(W, H), want = Math.max(W, H) / Math.min(W, H), used = [];
  for (const [name, k] of [['Chữ to', 1.06], ['Vừa', 1.36], ['Thấy nhiều', 1.82]]) {
    const cost = m => 3 * Math.abs(Math.log(m.w / m.h / want)) + Math.abs(Math.log(m.w / (wide * k)));
    const left = list.filter(m => m.w > m.h && !used.some(u => sameSize(u, m))).sort((a, b) => cost(a) - cost(b));
    if (left.length) used.push({ ...left[0] });
  }
  return used.sort((a, b) => a.w - b.w || a.h - b.h).map((m, i, all) => ({ ...m, name: all.length === 3 ? ['Chữ to', 'Vừa', 'Thấy nhiều'][i] : i ? 'Thấy nhiều' : 'Chữ to' }));
}
const askSizes = async body => {
  // Đang mượn cỡ thì nhân đổi hộ và nhớ cỡ gốc để trả lại.
  if (body && handheld && autoSize) { if (body.do === 'try') { sizes.was = sizes.now; await link.resize(body); } else if (body.do === 'undo') await link.resize(sizes.was); return null; }
  const r = await fetch('/api/display' + (body ? '' : '?mon=' + mon), { signal: AbortSignal.timeout(15000), ...(body && { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ mon, ...body }) }) });
  if (!r.ok) throw new Error(await said(r));
  return body ? null : r.json();
};
const sizeFail = e => note(e.name === 'Error' ? e.message : 'Chưa đổi được cỡ màn hình. Hãy thử lại.', true);
async function openSizes(on) {
  if (on) openMenu(false);
  $('sizes').hidden = $('shade').hidden = !on;
  if (!on) return;
  $('sizes').scrollTop = 0; sizes = null; drawFill(); drawSizes();
  if (app) return;
  try { sizes = await askSizes(); drawSizes(); }
  catch (e) { $('sizesText').textContent = e.name === 'Error' ? e.message : 'Chưa hỏi được máy đích. Đóng bảng này rồi thử lại.'; }
}
function drawSizes() {
  const fits = $('sizes').querySelector('.fits'), list = sizes?.list || [], back = JSON.parse(localStorage.getItem('size-' + mon) || 'null');
  $('fitsTitle').textContent = `Máy đích, vừa ${phone === 'iPad' && [screen.width, screen.height].sort().join() === '1210,834' ? 'iPad Pro 11 inch' : phone}`;
  $('sizesText').textContent = app ? `Đang điều khiển riêng ${app.app}. Cỡ cửa sổ nằm ở tên ứng dụng phía trên.` : sizes ? '' : 'Đang hỏi máy đích';
  measureDock();
  fits.replaceChildren(...bestSizes(list, stageW(), stageH()).map(m => {
    const b = plain('', () => useSize(m)), s = document.createElement('small'); s.textContent = sizeName(m);
    b.append(m.name, s); b.setAttribute('role', 'radio'); b.setAttribute('aria-checked', sameSize(m, sizes.now));
    return b;
  }));
  const rows = [];
  if (back && !(handheld && autoSize) && list.some(m => sameSize(m, back)) && !sameSize(back, sizes.now)) { const b = item('Về cỡ cũ', 'Cỡ trước khi chỉnh từ thiết bị này', () => useSize(back)); b.show(sizeName(back)); rows.push(b); }
  if (list.length) {
    const b = item('Tất cả các cỡ', '', () => b.replaceWith(...list.map(m => {
      const c = item(sizeName(m), m.best ? 'Cỡ gốc của màn hình' : '', () => useSize(m)); if (sameSize(m, sizes.now)) c.show('Đang dùng'); return c;
    })));
    b.show('Mở'); rows.push(b);
  }
  $('sizesList').hidden = !rows.length; $('sizesList').replaceChildren(...rows);
}
let sizedTimer;
async function useSize(m) {
  if (sizing) return;
  openSizes(false); $('sized').hidden = true; clearTimeout(sizedTimer);
  const old = sizes.now, home = 'size-' + mon;
  if (sameSize(m, old)) return;
  sizing = true; note('Đang đổi máy đích sang ' + sizeName(m), false, true);
  try {
    await askSizes({ do: 'try', w: m.w, h: m.h });
    restart();
    // Thấy cỡ mới ở cả hai nơi: khung máy đích báo và hình đang hiện.
    const seen = () => canvas.width === m.w && canvas.height === m.h && Math.abs(video.videoWidth / video.videoHeight - m.w / m.h) < .02;
    for (const end = performance.now() + 9000; !seen();) {
      if (performance.now() > end) { await askSizes({ do: 'undo' }); throw new Error('Không thấy hình ở cỡ mới nên máy đích đã về cỡ cũ.'); }
      await new Promise(r => setTimeout(r, 100));
    }
    await askSizes({ do: 'keep' });
    const first = JSON.parse(localStorage.getItem(home) || 'null') || old;
    if (handheld && autoSize || sameSize(first, m)) localStorage.removeItem(home); else localStorage.setItem(home, JSON.stringify({ w: first.w, h: first.h }));
    sizes.now = m; note('');
    $('sizedText').textContent = 'Máy đích đang ở ' + sizeName(m); $('sizedBack').onclick = () => useSize(old); $('sized').hidden = false;
    sizedTimer = setTimeout(() => { $('sized').hidden = true; }, 10000);
  } catch (e) { sizeFail(e); } finally { sizing = false; }
}
$('sizedKeep').onclick = () => { $('sized').hidden = true; };
$('openSizes').hidden = phone !== 'iPad'; $('openSizes').onclick = () => openSizes($('sizes').hidden);

function setMouse(on) {
  mouseMode = on; localStorage.setItem('mouse', on ? '1' : '0');
  restart(); // chỉ hỏi chỗ con trỏ khi cần vẽ nó
  for (const b of document.querySelectorAll('.mouse')) b.setAttribute('aria-pressed', on);
  dragBtn.hidden = on || !touch; layout();
}
for (const b of document.querySelectorAll('.mouse')) {
  b.hidden = !touch;
  b.onclick = () => { setMouse(!mouseMode); note(mouseMode ? 'Chuột: di để đưa con trỏ, chạm để bấm' : 'Cảm ứng: chạm để bấm'); };
}
setMouse(touch && mouseMode);
setSlim(slim && touch); setHard(guessHard());
$('openKeys').hidden = !touch;
$('shot').hidden = touch || !navigator.mediaDevices?.getDisplayMedia;

/* ---- ghép thiết bị ---- */
function guess() {
  const ua = navigator.userAgent;
  if (/iPhone/.test(ua)) return 'iPhone';
  if (/iPad/.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1)) return 'iPad';
  return 'Máy tính';
}
const link = openLink({
  touch: handheld, full: () => handheld && autoSize, quality: () => ({ fast, sound }),
  onState: sawState, onRefused: why => { if (!link.retry(why)) refused(why); }, onUpdate: showUpdate,
});
// Đang điều khiển riêng một ứng dụng thì chờ lâu hơn, vì quay lại sẽ phải thu lại cửa sổ đó.
link.stay = () => app ? 10000 : 1000;
const oldVersion = localStorage.getItem('version');
function greet() {
  if (!myVersion) { setTimeout(greet, 500); return; }
  localStorage.setItem('version', myVersion);
  if (oldVersion && myVersion.localeCompare(oldVersion, 'en', { numeric: true }) > 0) note('Đã cập nhật lên bản ' + myVersion);
}
setTimeout(greet, 1500);
showState('load', 'Đang vào ' + host, 'Thường mất một đến hai giây');
link.start();
loop();
window.__hremoteStarted = true;
