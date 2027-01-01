/* Trang quét giấy: máy ảnh, tự chụp, xem lại, sửa góc, lưu về máy đích. */
const $ = id => document.getElementById(id);
const version = new URL(import.meta.url).search;
const hex = n => [...crypto.getRandomValues(new Uint8Array(n))].map(b => b.toString(16).padStart(2, '0')).join('');
const remember = (k, v) => { try { localStorage.setItem('scan-' + k, v); } catch {} };
const recall = (k, d) => { try { return localStorage.getItem('scan-' + k) ?? d; } catch { return d; } };
const wait = ms => new Promise(r => setTimeout(r, ms));
const late = (p, ms, why) => Promise.race([p, wait(ms).then(() => { throw new Error(why); })]);

/* ---- hai worker, xem worker.mjs ---- */
function hire() {
  const w = new Worker('worker.mjs' + version, { type: 'module' }), open = new Map(); let n = 0;
  w.onmessage = ({ data }) => { const p = open.get(data.id); open.delete(data.id); if (data.error) p?.no(new Error(data.error)); else p?.yes(data); };
  w.onerror = () => { for (const p of open.values()) p.no(new Error('Phần nhận diện không chạy được trên trình duyệt này')); open.clear(); };
  return (job, more = {}, give = []) => new Promise((yes, no) => { const id = ++n; open.set(id, { yes, no }); w.postMessage({ id, job, ...more }, give); });
}
const eye = hire(), hand = hire();

/* ---- máy ảnh ---- */
const video = $('video'), poly = $('shape').firstElementChild;
let stream = null, track = null, shooter = null, opening = false, broken = '';
/* Mở thẳng luồng hình 12 MP: khung hình đã đủ nét, và takePhoto không phải đổi chế độ ống kính
   ngay lúc chụp (đổi thì máy lấy nét lại từ đầu, ảnh dễ mờ). Không mở nổi thì xuống mức sau. */
const SIZES = [[4032, 3024], [1920, 1440], [3840, 2160]];
if (recall('heavy', '0') === '1') remember('light', 1); // lần trước trang sập khi đang mở 12 MP: từ nay mở nhẹ hơn
let tier = recall('light', '0') === '1' ? 1 : 0, misses = 0;
async function openCamera() {
  if (opening) return; opening = true; closeCamera(); $('trouble').hidden = true; hint('Đang mở máy ảnh');
  try {
    if (!navigator.mediaDevices?.getUserMedia) throw Object.assign(new Error(), { name: 'NoCamera' });
    for (;; tier++) try {
      if (tier === 0) remember('heavy', 1);
      const [width, height] = SIZES[tier];
      stream = await navigator.mediaDevices.getUserMedia({ audio: false, video: { facingMode: { ideal: 'environment' }, width: { ideal: width }, height: { ideal: height }, frameRate: { ideal: 30 } } });
      video.srcObject = stream; await late(video.play(), 6000, 'Máy ảnh không trả hình'); break;
    } catch (e) { if (e.name === 'NotAllowedError' || tier >= SIZES.length - 1) throw e; console.warn('máy ảnh mức', tier, e); closeCamera(); }
    track = stream.getVideoTracks()[0]; track.onended = () => { if (!document.hidden) openCamera(); };
    const can = track.getCapabilities?.() || {};
    if (can.focusMode?.includes('continuous')) track.applyConstraints({ advanced: [{ focusMode: 'continuous' }] }).catch(() => {});
    $('torch').hidden = !can.torch; $('torch').setAttribute('aria-pressed', false);
    shooter = null;
    if ('ImageCapture' in window && misses < 2) try {
      const s = new ImageCapture(track), o = {};
      if (video.videoWidth * video.videoHeight < 11e6) { // luồng hình nhỏ thì phải xin ảnh cỡ lớn nhất
        const c = await late(s.getPhotoCapabilities(), 2000, '');
        if (c.imageWidth?.max) o.imageWidth = c.imageWidth.max; if (c.imageHeight?.max) o.imageHeight = c.imageHeight.max;
      }
      shooter = () => s.takePhoto(o);
    } catch { shooter = null; }
  } catch (e) {
    closeCamera();
    const no = e.name === 'NotAllowedError';
    $('troubleTitle').textContent = no ? 'Chưa được dùng máy ảnh' : 'Không mở được máy ảnh';
    $('troubleText').textContent = no ? 'Trên iPhone, mở Cài đặt, Ứng dụng, Safari, Camera, chọn Cho phép, rồi bấm Mở lại máy ảnh. Vẫn quét được ảnh có sẵn bằng nút Ảnh.' : 'Đóng ứng dụng khác đang dùng máy ảnh rồi thử lại. Vẫn quét được ảnh có sẵn bằng nút Ảnh.';
    $('trouble').hidden = false; hint('');
  }
  opening = false;
}
function closeCamera() { remember('heavy', 0); stream?.getTracks().forEach(t => { t.onended = null; t.stop(); }); stream = track = shooter = null; video.srcObject = null; }
$('again').onclick = openCamera;
addEventListener('pagehide', closeCamera);
document.addEventListener('visibilitychange', () => { if (document.hidden) closeCamera(); else if (!$('camera').hidden) openCamera(); });
$('torch').onclick = async () => {
  const on = $('torch').getAttribute('aria-pressed') !== 'true';
  try { await track.applyConstraints({ advanced: [{ torch: on }] }); $('torch').setAttribute('aria-pressed', on); } catch { hint('Không bật được đèn', true); }
};
let hintText = '', hintHold = 0;
function hint(t, bad, ms = 0) {
  if (!ms && performance.now() < hintHold) return;
  hintHold = ms ? performance.now() + ms : 0;
  if (t !== hintText) { hintText = t; $('hint').textContent = t; $('hint').hidden = !t; } $('hint').classList.toggle('bad', !!bad);
}

/* ---- nhìn liên tục ---- */
let auto = recall('auto', '1') === '1';
const setAuto = () => { $('auto').setAttribute('aria-pressed', auto); $('auto').textContent = auto ? 'Tự chụp' : 'Chụp tay'; };
$('auto').onclick = () => { auto = !auto; remember('auto', auto ? 1 : 0); setAuto(); resetHold(); };
setAuto();
const small = document.createElement('canvas'), pen = small.getContext('2d');
let shown = null, goal = null, weak = true; // khung đang vẽ và khung cần tới, theo tỉ lệ hình
let past = [], steadyAt = 0, seen = null, spent = null, shooting = false;
const HOLD = 650; // giữ yên bấy nhiêu mili giây thì chụp
const gap = (a, b) => { let m = 0; for (let i = 0; i < 8; i += 2) m = Math.max(m, Math.hypot(a[i] - b[i], a[i + 1] - b[i + 1])); return m; };
const unlike = (a, b) => { let s = 0; for (let i = 0; i < a.length; i++) s += Math.abs(a[i] - b[i]); return s / a.length; };
function resetHold() { steadyAt = 0; past = []; hold(0); }
const ring = document.querySelector('.hold');
const hold = k => { ring.style.strokeDashoffset = 213.6 * (1 - k); };

async function watch() {
  for (;;) {
    const w = video.videoWidth, h = video.videoHeight;
    if ($('camera').hidden || document.hidden || !stream || !w || shooting) { if (!shooting) goal = null; await wait(120); continue; }
    if (!$('shade').hidden) { goal = null; resetHold(); await wait(200); continue; }
    const k = 720 / Math.max(w, h); small.width = Math.round(w * k); small.height = Math.round(h * k);
    pen.drawImage(video, 0, 0, small.width, small.height);
    try {
      const frame = await createImageBitmap(small), r = await eye('look', { frame }, [frame]);
      broken = ''; if (!shooting && !$('camera').hidden) judge(r, w, h);
    } catch (e) {
      if (broken !== e.message) { broken = e.message; hint('Chưa tự nhận diện được, vẫn chụp tay được', true, 4000); console.error(e); }
      goal = null; await wait(1500);
    }
    await wait(0);
  }
}
function judge(r, w, h) {
  const now = performance.now();
  if (!r.quad || r.score < .3) { goal = null; resetHold(); if (spent && now - spent.seen > 500) spent = null; hint(spent ? 'Đã chụp. Đưa trang tiếp theo vào' : 'Đưa cả tờ giấy vào khung'); return; }
  goal = r.quad; const q = r.quad, k = Math.min(1, w / h), px = q.map((v, i) => i % 2 ? v * h / Math.max(w, h) : v * w / Math.max(w, h));
  seen = { px, mark: r.mark };
  const edge = q.some(v => v < .006 || v > .994), sure = r.agree && r.score > .55 || r.score > .8 && r.held > .8;
  weak = !sure;
  // Trang vừa chụp còn nằm nguyên thì không chụp lại.
  if (spent) {
    if (gap(px, spent.px) < .06 && unlike(r.mark, spent.mark) < .07) { spent.seen = now; resetHold(); hint('Đã chụp. Đưa trang tiếp theo vào'); return; }
    if (now - spent.seen > 250) spent = null; else return;
  }
  let say = '';
  if (r.share < .12 * k) say = 'Lại gần hơn'; else if (edge) say = 'Lùi ra cho thấy đủ bốn góc'; else if (!sure) say = 'Chưa rõ mép giấy';
  if (say) { resetHold(); hint(say); return; }
  if (!auto) { resetHold(); hint('Bấm nút tròn để chụp'); return; }
  past = past.filter(p => now - p.at < HOLD + 300); past.push({ at: now, px });
  if (past.some(p => gap(p.px, px) > .014)) { past = [{ at: now, px }]; steadyAt = now; hold(0); hint('Giữ yên máy'); return; }
  steadyAt ||= now; const done = (now - steadyAt) / HOLD; hold(Math.min(1, done)); hint('Giữ yên máy');
  if (done >= 1 && past.length >= 3) { spent = { ...seen, seen: now }; shoot(q); }
}
// Khung viền trượt mượt giữa hai lần nhận diện.
(function paint() {
  requestAnimationFrame(paint);
  if ($('camera').hidden) return;
  if (!goal) { shown = null; poly.setAttribute('opacity', 0); return; }
  shown = shown && gap(shown, goal) < .3 ? shown.map((v, i) => v + (goal[i] - v) * .35) : goal;
  const W = $('lens').clientWidth, H = $('lens').clientHeight, w = video.videoWidth, h = video.videoHeight, s = Math.min(W / w, H / h);
  poly.setAttribute('points', [0, 2, 4, 6].map(i => `${(W - w * s) / 2 + shown[i] * w * s},${(H - h * s) / 2 + shown[i + 1] * h * s}`).join(' '));
  poly.setAttribute('opacity', 1); poly.classList.toggle('weak', weak);
})();

/* ---- chụp ---- */
const canvasBlob = c => new Promise((yes, no) => c.toBlob(b => b ? yes(b) : no(new Error('Không lấy được hình')), 'image/jpeg', .95));
async function grab() {
  const c = document.createElement('canvas'); c.width = video.videoWidth; c.height = video.videoHeight;
  c.getContext('2d').drawImage(video, 0, 0); const blob = await canvasBlob(c), size = c.width * c.height; c.width = c.height = 1;
  return { blob, size };
}
// Độ nét của phần giữa hình, đo ở cùng một cỡ để so hai lần chụp với nhau.
async function crisp(src, w, h) {
  const n = 900, c = document.createElement('canvas'); c.width = c.height = n; const x = c.getContext('2d', { willReadFrequently: true }), s = Math.min(w, h) * .4;
  x.drawImage(src, (w - s) / 2, (h - s) / 2, s, s, 0, 0, n, n); const d = x.getImageData(0, 0, n, n).data; c.width = c.height = 1;
  let e = 0, m = 0, v = 0, k = 0;
  for (let y = 2; y < n - 2; y += 2) for (let i = (y * n + 2) * 4; i < (y * n + n - 2) * 4; i += 8) { const g = d[i + 1], l = 4 * g - d[i - 7] - d[i + 9] - d[i + 1 - n * 8] - d[i + 1 + n * 8]; e += l * l; m += g; v += g * g; k++; }
  return e / (v - m * m / k + 1);
}
async function shoot(q) {
  if (shooting || !stream) return;
  shooting = true; hold(0); $('shoot').disabled = true;
  try {
    const nett = shooter ? await crisp(video, video.videoWidth, video.videoHeight) : 0, frame = await grab(); let blob = frame.blob, exact = true;
    goal = null; // khung viền của hình đã chụp không được nằm lại trên hình mới
    if (shooter) {
      hint('Giữ yên, đang chụp');
      try {
        const p = await late(shooter(), 7000, 'chậm'), b = await createImageBitmap(p), size = b.width * b.height, own = await crisp(b, b.width, b.height); b.close();
        // Ảnh tĩnh ít nhiễu hơn khung hình nên được ưu tiên, trừ khi nó nhỏ hơn hoặc bị mờ vì rung hay chưa kịp lấy nét.
        if (size > frame.size * .9 && own > nett * (size > frame.size * 1.5 ? .4 : .7)) { blob = p; exact = false; }
      } catch (e) { // chụp hụt hai lần thì từ đó tới khi mở lại trang chỉ lấy khung hình
        console.warn('takePhoto', e); if (++misses > 1) { shooter = null; if (tier === 1) { tier = 2; setTimeout(openCamera, 0); } }
      }
    }
    $('flash').classList.remove('on'); void $('flash').offsetWidth; $('flash').classList.add('on');
    if (navigator.vibrate) navigator.vibrate(30);
    // Ảnh tĩnh rộng hơn khung hình nên góc của khung hình chỉ dùng được khi giữ đúng khung hình đó.
    addPage(blob, exact ? q : null, exact ? 'video' : 'photo');
    hint('Đã chụp', false, 900);
  } catch (e) { spent = null; hint(e.message, true, 2500); }
  shooting = false; $('shoot').disabled = false; resetHold();
}
// Chụp tay cũng tính là đã chụp trang đang thấy, để chế độ tự chụp không chụp lại nó.
$('shoot').onclick = () => { if (goal && seen) spent = { ...seen, seen: performance.now() }; shoot(goal); };
$('pick').onchange = e => { for (const f of e.target.files) addPage(f, null, 'file'); e.target.value = ''; };
$('native').onchange = e => { for (const f of e.target.files) addPage(f, null, 'camera'); e.target.value = ''; if (pages.length) { current = pages.length - 1; go('review'); } };

/* ---- các trang ---- giữ trong IndexedDB, để lỡ đóng trang hay iPhone dọn bộ nhớ thì không phải chụp lại. */
let pages = [], current = 0, mode = recall('mode', 'color'); if (mode === 'photo') mode = 'color';
const connect = () => new Promise(yes => {
  try { const r = indexedDB.open('hremote-scan', 2); r.onupgradeneeded = () => { for (const n of ['pages', 'docs', 'docpages']) if (!r.result.objectStoreNames.contains(n)) r.result.createObjectStore(n, { keyPath: 'id' }); }; r.onsuccess = () => { r.result.onversionchange = () => r.result.close(); yes(r.result); }; r.onerror = () => yes(null); } catch { yes(null); }
});
let box = connect();
// iPhone có thể ngắt kho khi HRemote nằm nền lâu: thấy đứt thì mở lại.
async function store() { const db = await box; try { db?.transaction('pages'); return db; } catch { return box = connect(); } }
/* Ảnh được cất thành dãy byte. Cất cả Blob thì Safari chỉ giữ đường dẫn tới một tệp của nó: ghi lại
   bản lưu, dọn tệp tạm của ảnh vừa chọn hay ngủ nền lâu là Blob đang cầm không đọc được nữa. */
const PHOTOS = ['blob', 'jpeg', 'thumb', 'pdf'];
const copy = async b => new Blob([await b.arrayBuffer()], { type: b.type });
async function pack(o) { const c = { ...o }; for (const k of PHOTOS) if (c[k] instanceof Blob) c[k] = { raw: await c[k].arrayBuffer(), type: c[k].type }; return c; }
const unpack = o => { if (o) for (const k of PHOTOS) if (o[k]?.raw instanceof ArrayBuffer) o[k] = new Blob([o[k].raw], { type: o[k].type }); return o; };
const finish = t => new Promise((yes, no) => { t.oncomplete = yes; t.onabort = t.onerror = () => no(t.error); });
// Các lần cất nối đuôi nhau, để bản cũ không ghi đè bản mới và trang đã xóa không hiện lại.
let shelf = Promise.resolve();
const shelve = f => shelf = shelf.then(f).catch(e => console.warn('giữ trang', e));
const keep = p => shelve(async () => {
  if (!pages.includes(p)) return; await whole(p); const o = await pack(plainPage(p)), db = await store(); if (!db || !pages.includes(p)) return;
  const t = db.transaction('pages', 'readwrite'); t.objectStore('pages').put(o); await finish(t);
});
// Bảo đảm ảnh của trang còn đọc được, hỏng thì lấy lại từ kho. Trả về true nếu đã thay ảnh nào.
async function whole(p) {
  p.own ||= copy(p.blob).then(b => { p.blob = b; }, () => {}); await p.own;
  let old = null, changed = false;
  for (const k of ['blob', 'jpeg', 'thumb']) if (p[k]) try { await p[k].slice(0, 16).arrayBuffer(); } catch {
    old ||= unpack(await docGet('pages', p.id)) || {}; if (!old[k] && p.doc) old = { ...(await docGet('docpages', p.doc))?.pages.find(x => x.id === p.id), ...old };
    const b = old[k] && await copy(old[k]).catch(() => null); if (b) { p[k] = b; changed = true; } else if (k === 'blob') throw new Error('iPhone đã dọn mất ảnh gốc của trang này nên không chỉnh được nữa. Hãy chụp hoặc chọn lại ảnh.');
  }
  return changed;
}
// Cách làm của bản đang hiện: sửa không xong thì quay về đây, để nút chọn luôn khớp với hình.
const settle = p => { p.good = { mode: p.mode, turn: p.turn, quad: p.quad, bend: p.bend, snug: p.snug, sure: p.sure }; };
const plainPage = ({ id, at, blob, quad, bend, snug, sure, mode, turn, jpeg, thumb, w, h, paper, words, how, raw, doc }) => ({ id, at, blob, quad, bend, snug, sure, mode, turn, jpeg, thumb, w, h, paper, words, how, raw, doc });
const forget = list => shelve(async () => { const db = await store(); if (!db) return; const t = db.transaction('pages', 'readwrite'); for (const p of list) t.objectStore('pages').delete(p.id); await finish(t); });
async function restore() {
  const db = await store(); if (!db) return;
  const old = await new Promise(yes => { const r = db.transaction('pages').objectStore('pages').getAll(); r.onsuccess = () => yes(r.result.map(unpack)); r.onerror = () => yes([]); });
  if (!old.length) return;
  pages = old.sort((a, b) => a.at - b.at).concat(pages);
  const d = editing(); if (d) named ||= (await docGet('docs', d))?.name || '';
  for (const p of old) { if (p.jpeg) settle(p); p.face = p.thumb && URL.createObjectURL(p.thumb); if (!p.jpeg) work(p); else if (!p.words) read(p); }
  list(); hint(editing() ? 'Bản đang chỉnh vẫn còn, chưa lưu' : `Còn ${old.length} trang chưa lưu từ lần trước`, false, 3000);
}
function addPage(blob, hint, how) {
  const p = { id: hex(8), at: Date.now() + pages.length / 1000, blob, hint, how, mode, turn: 0, snug: true };
  pages.push(p); list(); keep(p); work(p, true).then(() => { if (each && p.jpeg && !editing()) save([p], true); });
}
// Mỗi trang một hàng việc; chỉ kết quả của lần sửa mới nhất được dùng.
function work(p, find = false) {
  const turnNo = p.job = (p.job || 0) + 1; p.busy = true; p.fault = ''; p.words = null; show(p);
  return p.done = (async () => {
    try {
      await whole(p); if (p.job !== turnNo) return p.done;
      if (find || !p.found && !p.quad) {
        const f = await eye('find', { blob: p.blob, hint: p.hint }); if (p.job !== turnNo) return p.done;
        Object.assign(p, { quad: f.quad, bend: f.bend || null, sure: !!f.quad && f.sure, snug: true, found: true, raw: f.w + 'x' + f.h });
      }
      const m = await hand('make', { blob: p.blob, quad: p.quad, bend: p.bend, mode: p.mode, turn: p.turn, snug: p.snug }); if (p.job !== turnNo) return p.done;
      if (p.face) URL.revokeObjectURL(p.face); if (p.link) URL.revokeObjectURL(p.link); p.link = '';
      Object.assign(p, { jpeg: m.jpeg, thumb: m.thumb, w: m.w, h: m.h, paper: m.paper, face: URL.createObjectURL(m.thumb) }); settle(p);
      read(p);
    } catch (e) { if (p.job !== turnNo) return p.done; p.fault = e.message; if (p.jpeg && p.good) { Object.assign(p, p.good); read(p); } console.error(e); }
    p.busy = false; keep(p); list(); show(p);
  })();
}

/* ---- nhận dạng chữ ---- chạy sau lưng, từng trang một; chỉ để PDF tìm và chép được chữ. */
let reader = null, reading = Promise.resolve(), setup = { text: true };
function read(p) {
  if (!setup.text || setup.images || !p.jpeg) { p.reading = null; return; }
  const jpeg = p.jpeg;
  p.reading = reading = reading.then(async () => {
    if (p.jpeg !== jpeg || !pages.includes(p) || p.words) return;
    try {
      reader ||= Tesseract.createWorker('vie', 1, { workerPath: 'read-worker.js' + version, corePath: 'read-core.js' + version, langPath: new URL('.', location.href).href.replace(/\/$/, ''), workerBlobURL: false, cacheMethod: 'none', gzip: true });
      const r = await (await reader).recognize((await hand('plain', { blob: jpeg })).blob, {}, { blocks: true, text: false }), words = [];
      for (const b of r.data.blocks || []) for (const g of b.paragraphs) for (const l of g.lines) for (const x of l.words) if (x.confidence > 30 && x.text.trim()) words.push({ t: x.text, b: [x.bbox.x0 / p.w, l.bbox.y0 / p.h, x.bbox.x1 / p.w, l.bbox.y1 / p.h] });
      if (p.jpeg === jpeg) { p.words = words; keep(p); }
    } catch (e) { console.error('đọc chữ', e); reader = null; }
  });
}

/* ---- xem lại ---- */
const MODES = [['color', 'Màu'], ['gray', 'Xám'], ['bw', 'Đen trắng'], ['photo', 'Ảnh gốc']];
for (const [id, label] of MODES) { const b = document.createElement('button'); b.type = 'button'; b.setAttribute('role', 'radio'); b.dataset.mode = id; b.textContent = label; b.onclick = () => { const p = pages[current]; if (!p) return; if (id !== 'photo') { mode = id; remember('mode', id); } /* Ảnh gốc chỉ dùng cho trang này, trang sau vẫn được làm sạch */ if (p.mode !== id) { p.mode = id; work(p); } }; $('modes').append(b); }
function list() {
  const n = pages.length, last = pages[n - 1]; $('pile').hidden = $('save1').hidden = !n; if (n) { $('pile').querySelector('b').textContent = n; const f = [...pages].reverse().find(p => p.face)?.face; $('pile').style.backgroundImage = f ? `url(${f})` : ''; }
  current = Math.max(0, Math.min(current, n - 1));
  $('thumbs').replaceChildren(...pages.map((p, i) => { const b = document.createElement('button'), s = document.createElement('span'); b.type = 'button'; b.setAttribute('aria-label', 'Trang ' + (i + 1)); b.setAttribute('aria-current', i === current); if (p.face) b.style.backgroundImage = `url(${p.face})`; b.classList.toggle('warn', !p.busy && !p.sure); s.textContent = i + 1; b.append(s); b.onclick = () => { current = i; list(); show(p); }; return b; }));
}
function show(p) {
  if ($('review').hidden || p !== pages[current]) return;
  if (p.jpeg) $('big').src = p.link ||= URL.createObjectURL(p.jpeg);
  $('big').hidden = !p.jpeg; $('busy').hidden = !p.busy && !p.fault; $('busy').textContent = p.fault || 'Đang xử lý'; $('warn').hidden = p.busy || p.sure;
  const from = { photo: 'Ảnh chụp', video: 'Khung hình', camera: 'Camera iPhone', file: 'Ảnh có sẵn' }[p.how]; $('info').hidden = !p.raw || !from; if (p.raw && from) $('info').textContent = `${from} ${p.raw.replace('x', ' × ')}`;
  for (const b of $('modes').children) b.setAttribute('aria-checked', b.dataset.mode === p.mode);
}
const stamp = () => { const d = new Date(), z = n => String(n).padStart(2, '0'); return `Quét ${d.getFullYear()}-${z(d.getMonth() + 1)}-${z(d.getDate())} ${z(d.getHours())}.${z(d.getMinutes())}.${z(d.getSeconds())}`; };
let named = '';
function go(id) {
  for (const v of ['camera', 'review', 'docs', 'crop']) $(v).hidden = v !== id;
  if (id === 'camera') { if (!stream) openCamera(); resetHold(); } else closeCamera();
  if (id === 'review') { list(); show(pages[current]); kindName(); $('name').value = named; $('name').placeholder = 'Tên tệp: tự đặt theo ngày giờ'; }
}
$('name').oninput = () => { named = $('name').value; };
$('name').onkeydown = e => { if (e.key === 'Enter') e.target.blur(); };
$('pile').onclick = () => { current = pages.length - 1; go('review'); };
$('back').onclick = () => {
  if (!editing()) return go('camera');
  tell('Đang chỉnh bản đã quét', named); offer('Đóng, bỏ thay đổi', () => { clear(); panel(''); openDocs(); }, 'Chụp thêm trang', () => { panel(''); go('camera'); }, 'Chỉnh tiếp', () => panel('')); panel('saving');
};
const kindName = () => { $('kind').textContent = setup.images ? 'Ảnh rời' : 'PDF'; };
$('kind').onclick = async () => { setup.images = !setup.images; kindName(); if (!await change({ images: setup.images })) { alertBar('Chưa đổi được kiểu tệp, kiểm tra kết nối với máy đích'); setTimeout(() => show(pages[current]), 2500); } kindName(); };
$('leave').onclick = () => { closeCamera(); location.href = '/'; };
// Quay lại sau khi HRemote nằm nền: ảnh nào iPhone đã bỏ thì lấy lại ngay từ kho.
document.addEventListener('visibilitychange', async () => {
  if (document.visibilityState !== 'visible') return;
  for (const p of [...pages]) if (!p.busy && await whole(p).catch(() => false) && pages.includes(p)) { drop(p); p.face = p.thumb && URL.createObjectURL(p.thumb); list(); show(p); }
});
$('spin').onclick = () => { const p = pages[current]; if (p) { p.turn = (p.turn + 1) % 4; work(p); } };
$('first').onclick = () => { if (current > 0) { [pages[current - 1], pages[current]] = [pages[current], pages[current - 1]]; const a = pages[current - 1], b = pages[current]; [a.at, b.at] = [b.at, a.at]; keep(a); keep(b); current--; list(); } };
let sureDrop = 0;
$('drop').onclick = () => {
  if (performance.now() - sureDrop > 3000) { sureDrop = performance.now(); $('drop').lastChild.textContent = 'Bấm lại'; setTimeout(() => { $('drop').lastChild.textContent = 'Xóa'; }, 3000); return; }
  sureDrop = 0; $('drop').lastChild.textContent = 'Xóa'; const [p] = pages.splice(current, 1); if (p) { p.job = -1; forget([p]); drop(p); } if (!pages.length) go('camera'); list(); show(pages[current]);
};
const drop = p => { for (const u of [p.face, p.link]) if (u) URL.revokeObjectURL(u); p.face = p.link = ''; };

/* ---- sửa góc ---- */
let fixing = null;
async function openCrop() {
  const p = pages[current]; if (!p) return;
  await whole(p); const img = await createImageBitmap(p.blob); go('crop');
  fixing = { p, img, w: img.width, h: img.height, quad: p.quad ? [...p.quad] : [0, 0, img.width, 0, img.width, img.height, 0, img.height], bend: p.bend, auto: p.snug && !!p.quad, held: -1 };
  place();
}
function place() {
  const f = fixing; if (!f) return; const W = $('board').clientWidth, H = $('board').clientHeight, m = 26, s = Math.min((W - 2 * m) / f.w, (H - 2 * m) / f.h), c = $('under'), d = Math.min(3, devicePixelRatio || 1);
  Object.assign(f, { s, x: (W - f.w * s) / 2, y: (H - f.h * s) / 2 }); c.width = f.w * s * d; c.height = f.h * s * d; Object.assign(c.style, { left: f.x + 'px', top: f.y + 'px', width: f.w * s + 'px', height: f.h * s + 'px' });
  c.getContext('2d').drawImage(f.img, 0, 0, c.width, c.height); marks();
}
function marks() {
  const f = fixing, at = i => [f.x + f.quad[2 * i] * f.s, f.y + f.quad[2 * i + 1] * f.s];
  $('board').querySelector('polygon').setAttribute('points', [0, 1, 2, 3].map(i => at(i).join()).join(' '));
  $('board').querySelectorAll('circle').forEach((c, i) => { const [x, y] = at(i); c.setAttribute('cx', x); c.setAttribute('cy', y); });
  const l = $('loupe'); l.hidden = f.held < 0; if (f.held < 0) return;
  // Kính lúp đứng ở góc xa ngón tay, dấu cộng nằm đúng góc đang kéo.
  const [x] = at(f.held); l.style.left = x < $('board').clientWidth / 2 ? 'auto' : '12px'; l.style.right = x < $('board').clientWidth / 2 ? '12px' : 'auto';
  const g = l.getContext('2d'), r = 60 / f.s / 2.5; g.fillStyle = '#000'; g.fillRect(0, 0, 240, 240); g.drawImage(f.img, f.quad[2 * f.held] - r, f.quad[2 * f.held + 1] - r, 2 * r, 2 * r, 0, 0, 240, 240);
  g.strokeStyle = '#4fd1a5'; g.lineWidth = 3; g.beginPath(); g.moveTo(120, 90); g.lineTo(120, 150); g.moveTo(90, 120); g.lineTo(150, 120); g.stroke();
}
$('board').onpointerdown = e => {
  const f = fixing, b = $('board').getBoundingClientRect(), x = (e.clientX - b.left - f.x) / f.s, y = (e.clientY - b.top - f.y) / f.s; let best = 0, d = 1e9;
  for (let i = 0; i < 4; i++) { const v = Math.hypot(f.quad[2 * i] - x, f.quad[2 * i + 1] - y); if (v < d) { d = v; best = i; } }
  if (d * f.s > 70) return; f.held = best; f.dx = f.quad[2 * best] - x; f.dy = f.quad[2 * best + 1] - y; $('board').setPointerCapture(e.pointerId); marks();
};
$('board').onpointermove = e => {
  const f = fixing; if (!f || f.held < 0) return; const b = $('board').getBoundingClientRect();
  f.quad[2 * f.held] = Math.max(0, Math.min(f.w, (e.clientX - b.left - f.x) / f.s + f.dx)); f.quad[2 * f.held + 1] = Math.max(0, Math.min(f.h, (e.clientY - b.top - f.y) / f.s + f.dy)); f.auto = false; f.bend = null; marks();
};
$('board').onpointerup = $('board').onpointercancel = () => { if (fixing) { fixing.held = -1; marks(); } };
const endCrop = () => { fixing?.img.close(); fixing = null; go('review'); };
$('fix').onclick = () => openCrop().catch(e => alertBar(e.message));
const alertBar = t => { $('busy').textContent = t; $('busy').hidden = false; };
$('cropNo').onclick = endCrop;
const bent = q => { for (let i = 0; i < 4; i++) { const a = 2 * i, b = 2 * ((i + 1) % 4), c = 2 * ((i + 2) % 4); if ((q[b] - q[a]) * (q[c + 1] - q[b + 1]) - (q[b + 1] - q[a + 1]) * (q[c] - q[b]) <= 0) return true; } return false; };
$('cropYes').onclick = () => {
  const { p, quad, bend, auto: own } = fixing; if (bent(quad)) { $('crop').querySelector('.mid').textContent = 'Bốn góc đang chéo nhau'; return; }
  $('crop').querySelector('.mid').textContent = 'Kéo bốn góc'; Object.assign(p, { quad, bend, snug: own, sure: true, found: true }); endCrop(); work(p);
};
$('cropAll').onclick = () => { const f = fixing; f.quad = [0, 0, f.w, 0, f.w, f.h, 0, f.h]; f.bend = null; f.auto = false; marks(); };
$('cropFind').onclick = async () => { const f = fixing, r = await eye('find', { blob: f.p.blob }).catch(() => null); if (fixing !== f) return; if (r?.quad) { f.quad = r.quad; f.bend = r.bend; f.auto = true; marks(); } else $('crop').querySelector('.mid').textContent = 'Không thấy tờ giấy'; };
addEventListener('resize', () => place());

/* ---- nơi lưu và cài đặt ---- */
const api = async (url, body) => {
  let r; try { r = await fetch(url, { ...(body ? { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) } : {}), signal: AbortSignal.timeout(30000) }); } catch { throw new Error('Chưa nối được với máy đích. Kiểm tra Tailscale rồi thử lại.'); }
  if (r.status === 401) { location.href = '/'; throw new Error('Thiết bị chưa được ghép'); }
  if (!r.ok) throw new Error((await r.text()).trim()); return r.json();
};
let each = recall('each', '0') === '1';
function item(name, small, value, run) {
  const b = document.createElement('button'), s = document.createElement('span'); b.type = 'button'; b.className = 'item'; s.textContent = name;
  if (small) { const m = document.createElement('small'); m.textContent = small; s.append(m); } b.append(s);
  if (typeof value === 'boolean') { b.setAttribute('role', 'switch'); b.setAttribute('aria-checked', value); b.append(document.createElement('i')); } else if (value) { const e = document.createElement('em'); e.textContent = value; b.append(e); }
  b.onclick = () => run(b); return b;
}
const panel = id => { for (const p of ['options', 'folders', 'docPanel', 'saving']) $(p).hidden = p !== id; $('shade').hidden = !id; };
async function change(v) { try { setup = await api('/api/scan/setup', v); drawOptions(); for (const p of pages) if (!p.words) read(p); return true; } catch (e) { drawOptions(e.message); return false; } }
function drawOptions(fault) {
  $('optList').replaceChildren(
    item('Nơi lưu trên máy đích', fault || (setup.ready === false ? 'Không mở được: ' : '') + (setup.folder || 'Đang hỏi máy đích'), 'Đổi', () => browse(setup.ready ? setup.folder : '')),
    item('Mỗi trang một ảnh JPEG', 'Tắt thì gộp mọi trang thành một tệp PDF', !!setup.images, () => change({ images: !setup.images })),
    item('PDF tìm và chép được chữ', 'Nhận dạng chữ tiếng Việt ngay trên điện thoại', !!setup.text, () => change({ text: !setup.text })),
    item('Lưu ngay từng trang', 'Chụp trang nào lưu luôn trang đó thành tệp riêng', each, () => { each = !each; remember('each', each ? 1 : 0); drawOptions(); }));
  const old = (setup.recent || []).filter(p => p !== setup.folder); $('recentTitle').hidden = $('recent').hidden = !old.length;
  $('recent').replaceChildren(...old.map(p => item(p, '', 'Dùng', () => change({ folder: p }))));
}
$('setup').onclick = () => { panel('options'); drawOptions(); change({}); };
for (const b of document.querySelectorAll('.shut')) b.onclick = () => panel('');
$('shade').onclick = () => { if ($('saving').hidden) panel(''); };
let where = null;
async function browse(path) {
  panel('folders'); $('here').textContent = 'Đang mở'; $('useHere').disabled = $('mkdir').disabled = true;
  try { where = await api('/api/scan/folders?path=' + encodeURIComponent(path)); }
  catch (e) { $('here').textContent = e.message; if (path) $('tree').replaceChildren(item('Về danh sách ổ đĩa', '', '', () => browse(''))); return; }
  $('here').textContent = where.path || 'Chọn một chỗ để bắt đầu'; $('useHere').disabled = $('mkdir').disabled = !where.path; $('tree').scrollTop = 0;
  const up = where.path ? [item('Lên một cấp', '', '', () => browse(where.parent))] : [];
  $('tree').replaceChildren(...up, ...where.list.map(f => item(f.name, where.path ? '' : f.path, '›', () => browse(f.path))));
  if (where.path && !where.list.length) $('tree').append(item('Không có thư mục con', '', '', () => {}));
}
$('useHere').onclick = async () => { const p = where.path; if (await change({ folder: p })) panel('options'); else { panel('options'); } };
$('mkdir').onclick = () => {
  const box = document.createElement('input'); box.id = 'newName'; box.placeholder = 'Tên thư mục mới, xong bấm Enter'; box.className = 'item'; box.style.cssText = 'font:inherit;font-size:16px;border:0;color:inherit;background:var(--bg)'; box.enterKeyHint = 'done';
  box.onkeydown = async e => { if (e.key !== 'Enter' || !box.value.trim()) return; try { const d = await api('/api/scan/folders', { path: where.path, name: box.value }); browse(d.path); } catch (x) { $('here').textContent = x.message; } };
  $('tree').prepend(box); $('tree').scrollTop = 0; box.focus();
};

/* ---- lưu ---- */
let saving = false, saveID = null, queue = [];
function send(form, step) { // XMLHttpRequest vì fetch không báo tiến trình gửi
  return new Promise((yes, no) => {
    const x = new XMLHttpRequest(); x.open('POST', '/api/scan/save'); x.timeout = 300000; x.upload.onprogress = e => step(e.loaded / e.total * 100);
    x.onload = () => { if (x.status === 200) yes(JSON.parse(x.responseText)); else no(new Error(x.status === 401 ? 'Thiết bị chưa được ghép với máy đích' : x.responseText.trim() || 'Máy đích không nhận được')); };
    x.onerror = x.ontimeout = () => no(new Error('Mất kết nối với máy đích. Các trang vẫn còn trên điện thoại, hãy thử lại.')); x.send(form);
  });
}
const tell = (t, s, v) => { $('saveTitle').textContent = t; $('saveText').textContent = s || ''; $('saveBar').hidden = v == null; if (v != null) $('saveBar').value = v; };
const offer = (a, fa, b, fb, c, fc) => { for (const [x, t, f] of [['saveA', a, fa], ['saveB', b, fb], ['saveC', c, fc]]) { $(x).hidden = !t; $(x).disabled = false; $(x).textContent = t || ''; $(x).onclick = f; } $('saveB').classList.toggle('primary', !c); };
const editing = () => pages.find(p => p.doc)?.doc || '';
function clear() { forget(pages); pages.forEach(p => { p.job = -1; drop(p); }); pages = []; named = ''; saveID = null; current = 0; list(); }
async function save(chosen, quiet, how) {
  if (saving) { if (quiet) queue.push(chosen); return; }
  if (!chosen.length) return;
  const docID = chosen.find(p => p.doc)?.doc || '', doc = docID ? await docGet('docs', docID) : null;
  if (doc?.saved && !how) { // bản mở lại để chỉnh: hỏi rõ trước khi đụng tới tệp cũ
    tell('Lưu thay đổi', doc.path); offer('Lưu thành tệp mới', () => save(chosen, false, 'new'), 'Cập nhật tệp cũ', () => save(chosen, false, 'replace')); panel('saving'); return;
  }
  const say = quiet ? () => {} : tell, buttons = quiet ? () => {} : offer, replace = how === 'replace' ? doc.saved : '', images = !!setup.images;
  saving = true; if (!quiet) panel('saving'); buttons();
  try {
    for (let i = 0; i < chosen.length; i++) while (chosen[i].busy) { say('Đang xử lý ảnh', `Trang ${i + 1} trên ${chosen.length}`, i / chosen.length * 100); await chosen[i].done; }
    if (chosen.some(p => !p.jpeg)) throw new Error('Có trang xử lý chưa được. Mở phần xem lại để chụp hoặc xóa trang đó.');
    if (setup.text && !images) {
      let skip = null; const skipped = new Promise(r => { skip = r; });
      buttons('Lưu luôn, không chờ', () => skip(true));
      for (let i = 0; i < chosen.length; i++) { say('Đang nhận dạng chữ', `Trang ${i + 1} trên ${chosen.length}`, i / chosen.length * 100); if (!chosen[i].words && await Promise.race([chosen[i].reading, skipped]) === true) break; }
      buttons();
    }
    // Gửi lại cùng một bộ trang thì giữ mã cũ, để máy đích không tạo hai tệp.
    const key = chosen.map(p => p.id + p.job).join() + named + images + replace; if (saveID?.key !== key) saveID = { key, id: hex(12), name: named.trim() || stamp() };
    for (const p of chosen) await whole(p).catch(e => { if (!p.jpeg) throw e; });
    const form = new FormData(); form.append('meta', JSON.stringify({ id: saveID.id, name: saveID.name, images, replace, pages: chosen.map(p => ({ paper: p.paper || '', shot: [p.how, p.raw, p.mode].filter(Boolean).join(' '), words: p.words || [] })) }));
    chosen.forEach((p, i) => form.append('page', p.jpeg, i + '.jpg'));
    say('Đang gửi sang máy đích', '', 0);
    let r; for (let n = 0; ; n++) try { r = await send(form, v => say('Đang gửi sang máy đích', '', v)); break; } catch (e) { if (n > 1 || !/Mất kết nối|còn đang chạy/.test(e.message)) throw e; await wait(2500); }
    const kept = await archive({ id: how === 'new' || !docID ? saveID.id : docID, saved: saveID.id, name: images ? saveID.name : r.path.split(/[\\/]/).pop().replace(/\.pdf$/, ''), path: r.path, images, at: Date.now() }, chosen);
    pages = pages.filter(p => !chosen.includes(p)); forget(chosen); chosen.forEach(drop); named = ''; saveID = null; list();
    if (quiet) hint('Đã lưu ' + r.path.split(/[\\/]/).pop(), false, 2500);
    else { say(`Đã lưu ${chosen.length} trang`, r.path); buttons('Các bản đã quét', () => { panel(''); openDocs(); }, 'Quét tiếp', () => { panel(''); go('camera'); }, 'Đang chuẩn bị tệp cho iPhone'); $('saveC').disabled = true;
      const mine = $('saveTitle').lastSave = kept.doc.saved; // không chờ ở đây, để quét và lưu tiếp được ngay
      filesOf(kept.doc, kept.pages, images).catch(e => { console.warn(e); return null; }).then(files => {
        if ($('saveTitle').lastSave !== mine || !$('saveTitle').textContent.startsWith('Đã lưu')) return;
        $('saveC').disabled = !files; $('saveC').textContent = files ? 'Lưu vào Tệp trên iPhone' : 'Chưa lấy được tệp về iPhone'; $('saveC').onclick = () => give(files).catch(e => { $('saveText').textContent = e.message; });
      }); }
  } catch (e) {
    if (quiet) hint(e.message, true, 5000);
    else { say('Chưa lưu được', e.message); buttons('Đổi nơi lưu', () => { panel('options'); change({}); }, 'Thử lại', () => { saving = false; save(chosen, false, how); }, replace ? 'Lưu thành tệp mới' : '', () => { saving = false; save(chosen, false, 'new'); }); }
  }
  saving = false; const next = queue.shift(); if (next) save(next.filter(p => pages.includes(p)), true);
}

/* ---- các bản đã quét ---- giữ trên điện thoại cả ảnh gốc, để xem lại, chỉnh rồi lưu lại, hay cất vào ứng dụng Tệp. */
const MOST_DOCS = 60, MOST_PAGES = 300;
const ask = r => new Promise((yes, no) => { r.onsuccess = () => yes(r.result); r.onerror = () => no(r.error); });
async function docGet(name, id) { const db = await store(), o = db && await ask(db.transaction(name).objectStore(name).get(id)).catch(() => null); o?.pages?.forEach(unpack); return unpack(o); }
async function docAll() { const db = await store(); return db ? (await ask(db.transaction('docs').objectStore('docs').getAll()).catch(() => [])).map(unpack).sort((a, b) => b.at - a.at) : []; }
async function docPut(doc, body) {
  const d = await pack(doc), b = body && { id: doc.id, ...await pack(body), pages: await Promise.all(body.pages.map(pack)) }, db = await store(); if (!db) return;
  const t = db.transaction(['docs', 'docpages'], 'readwrite'); t.objectStore('docs').put(d); if (b) t.objectStore('docpages').put(b); await finish(t);
}
async function docDrop(ids) { const db = await store(); if (!db) return; const t = db.transaction(['docs', 'docpages'], 'readwrite'); for (const id of ids) { t.objectStore('docs').delete(id); t.objectStore('docpages').delete(id); } await new Promise(yes => { t.oncomplete = t.onabort = t.onerror = yes; }); }
async function archive(doc, chosen) {
  const list = chosen.map(p => ({ ...plainPage(p), doc: doc.id })); doc.n = list.length; doc.thumb = list[0].thumb;
  let n = doc.n; const all = (await docAll()).filter(d => d.id !== doc.id), old = all.filter((d, i) => (n += d.n) > MOST_PAGES || i >= MOST_DOCS - 1).map(d => d.id);
  if (old.length) await docDrop(old);
  for (let last = false; ; last = true) try { await docPut(doc, { pages: list }); break; } catch (e) { // hết chỗ: bỏ nửa số bản cũ nhất rồi thử lại một lần
    console.warn('giữ bản đã quét', e); if (last) break; const rest = await docAll(); await docDrop(rest.slice(rest.length >> 1).map(d => d.id));
  }
  return { doc, pages: list };
}
const safe = t => t.replace(/[\\/:*?"<>|]/g, '_').trim() || 'Quét';
// PDF lấy lại từ máy đích một lần rồi giữ luôn trên điện thoại.
async function filesOf(doc, list, images) {
  if (images) return list.map((p, i) => new File([p.jpeg], `${safe(doc.name)}${list.length > 1 ? ' - trang ' + (i + 1) : ''}.jpg`, { type: 'image/jpeg' }));
  let pdf = (await docGet('docpages', doc.id))?.pdf;
  if (!pdf) {
    const r = await fetch('/api/scan/file?id=' + doc.saved, { signal: AbortSignal.timeout(120000) }); if (!r.ok) throw new Error((await r.text()).trim());
    pdf = await r.blob(); await docPut(doc, { pages: list, pdf }).catch(e => console.warn(e));
  }
  return [new File([pdf], safe(doc.name) + '.pdf', { type: 'application/pdf' })];
}
// iPhone chỉ cho trang web mở bảng chia sẻ khi người dùng vừa bấm, nên tệp phải có sẵn trước lúc bấm.
async function give(files) {
  if (navigator.canShare?.({ files })) { try { await navigator.share({ files }); } catch (e) { if (e.name !== 'AbortError') throw e; } return; }
  for (const f of files) { const a = document.createElement('a'); a.href = URL.createObjectURL(f); a.download = f.name; a.click(); setTimeout(() => URL.revokeObjectURL(a.href), 60000); }
}
let faces = [];
async function openDocs() {
  go('docs'); const all = await docAll(); faces.forEach(u => URL.revokeObjectURL(u)); faces = [];
  if (!all.length) { const p = document.createElement('p'); p.textContent = 'Chưa có bản nào. Mỗi lần lưu xong, bản quét được giữ ở đây để xem lại và chỉnh.'; $('docList').replaceChildren(p); return; }
  $('docList').replaceChildren(...all.map(d => {
    const b = document.createElement('button'), i = document.createElement('i'), s = document.createElement('span'), m = document.createElement('small'); b.type = 'button'; b.className = 'doc';
    if (d.thumb) { const u = URL.createObjectURL(d.thumb); faces.push(u); i.style.backgroundImage = `url(${u})`; }
    s.textContent = d.name; m.textContent = aboutDoc(d); s.append(m); b.append(i, s); b.onclick = () => openDoc(d); return b;
  }));
}
const aboutDoc = d => `${d.n} trang, ${d.images ? 'ảnh rời' : 'PDF'}, ${new Date(d.at).toLocaleString('vi-VN', { day: 'numeric', month: 'numeric', hour: '2-digit', minute: '2-digit' })}`;
async function openDoc(d) {
  $('docName').textContent = d.name; $('docText').textContent = 'Trên máy đích: ' + d.path; panel('docPanel');
  const list = (await docGet('docpages', d.id))?.pages; if (!list) { $('docText').textContent = 'Bản này không còn trên điện thoại.'; $('docActs').replaceChildren(item('Xóa khỏi danh sách', '', '', () => docDrop([d.id]).then(() => { panel(''); openDocs(); }))); return; }
  const fault = e => { $('docText').textContent = e.message; };
  const share = (name, small, images) => { let files = null; const b = item(name, small, 'Đang lấy', () => files && give(files).catch(fault)); b.disabled = true; filesOf(d, list, images).then(f => { files = f; b.disabled = false; b.querySelector('em').textContent = '›'; }).catch(e => { b.querySelector('em').textContent = 'Không lấy được'; b.querySelector('small').textContent = e.message; }); return b; };
  let sure = 0; const gone = item('Xóa khỏi điện thoại', 'Tệp trên máy đích vẫn còn', '', async () => { if (performance.now() - sure > 3000) { sure = performance.now(); gone.querySelector('span').firstChild.data = 'Bấm lại để xóa'; return; } await docDrop([d.id]); panel(''); openDocs(); }); gone.classList.add('del');
  $('docActs').replaceChildren(
    item('Xem và chỉnh', 'Sửa góc, xoay, đổi kiểu ảnh, thêm hoặc bớt trang', '›', () => {
      if (pages.length) { $('docText').textContent = `Đang có ${pages.length} trang chưa lưu. Hãy lưu hoặc xóa các trang đó trước.`; return; }
      pages = list.map(p => ({ ...p, found: true, face: p.thumb && URL.createObjectURL(p.thumb) })); pages.forEach(p => { if (p.jpeg) settle(p); keep(p); }); named = d.name; current = 0; panel(''); go('review');
    }),
    ...(d.images ? [] : [share('Lưu PDF vào Tệp', 'Trong bảng hiện ra, chọn Lưu vào Tệp', false)]),
    share('Lưu từng trang thành ảnh', 'Chọn Lưu ảnh để vào thư viện, hoặc Lưu vào Tệp', true), gone);
}
$('history').onclick = openDocs; $('docsBack').onclick = () => go('camera');

$('save1').onclick = $('save2').onclick = () => save([...pages]);

setup.ready = true; navigator.storage?.persist?.().catch(() => {});
api('/api/scan').then(v => { setup = v; if (!v.ready) hint('Nơi lưu đang không mở được, hãy chọn lại', true, 4000); }).catch(e => hint(e.message, true, 4000)).then(restore);
eye('wake').catch(() => {}); openCamera(); watch();
