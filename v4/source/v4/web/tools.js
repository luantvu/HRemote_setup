// Các tính năng riêng của HRemote: điều khiển riêng một ứng dụng, gửi ảnh và tệp thẳng vào ứng
// dụng đang mở, quét giấy tờ, giọng nói, tự hiện bàn phím, tự về Full HD khi dùng điện thoại.
import { api, readStorage, writeStorage } from './api.js';
import { icons, installOwnKeyboard, svg } from './own-keyboard.js';

const $ = (id) => document.getElementById(id);
const pref = (key, fallback) => (readStorage('localStorage', 'hremote4.' + key) ?? fallback) === '1';
const setPref = (key, on) => writeStorage('localStorage', 'hremote4.' + key, on ? '1' : '0');

/* Điện thoại và iPad xem hình 1920 × 1080 dễ hơn màn hình rộng của máy đích. Máy đích tự trả về
   cỡ cũ khi không còn ai điều khiển. */
export async function fullHdFirst(display) {
  if (!pref('fullHd', '1') || display.isVirtual) return display;
  const w = display.pixelWidth || display.width, h = display.pixelHeight || display.height;
  const path = '/api/displays/' + encodeURIComponent(display.id);
  try {
    // Vẫn báo khi đã đúng cỡ: có thể máy đích sắp trả về cỡ cũ của lần điều khiển trước.
    if (w === 1920 && h === 1080) return await api(path + '/mode', 'POST', { width: 1920, height: 1080, hiDPI: false });
    const modes = await api(path + '/modes');
    if (!Array.isArray(modes) || !modes.some((m) => m.width === 1920 && m.height === 1080)) return display;
    return await api(path + '/mode', 'POST', { width: 1920, height: 1080, hiDPI: false });
  } catch {
    return display;
  }
}

/* Phần màn hình mà cửa sổ chiếm, theo tỉ lệ 0..1. */
export function focusOf(area, screen) {
  if (!area || !screen || !screen[2] || !screen[3]) return null;
  const clamp = (n) => Math.max(0, Math.min(1, n));
  const x0 = clamp((area[0] - screen[0]) / screen[2]), y0 = clamp((area[1] - screen[1]) / screen[3]);
  const x1 = clamp((area[0] + area[2] - screen[0]) / screen[2]), y1 = clamp((area[1] + area[3] - screen[1]) / screen[3]);
  return x1 - x0 < 0.02 || y1 - y0 < 0.02 ? null : { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}

const LARGEST = 3000;
async function prepare(file) {
  let img;
  try { img = await createImageBitmap(file, { imageOrientation: 'from-image' }); } catch { // Safari cũ chỉ đọc được HEIC qua thẻ ảnh
    const url = URL.createObjectURL(file);
    try { img = new Image(); img.src = url; await img.decode(); } catch { throw new Error('Thiết bị này không đọc được ảnh vừa chọn.'); } finally { URL.revokeObjectURL(url); }
  }
  const k = Math.min(1, LARGEST / Math.max(img.width, img.height));
  if (k === 1 && file.type === 'image/png') return file;
  // Vẽ lại để ảnh đúng chiều và là JPEG, kể cả khi iPhone đưa ảnh HEIC.
  const c = document.createElement('canvas');
  c.width = Math.round(img.width * k);
  c.height = Math.round(img.height * k);
  const x = c.getContext('2d');
  x.fillStyle = '#fff';
  x.fillRect(0, 0, c.width, c.height);
  x.drawImage(img, 0, 0, c.width, c.height);
  img.close?.();
  const b = await new Promise((r) => c.toBlob(r, 'image/jpeg', 0.9));
  if (!b) throw new Error('Không xử lý được ảnh này.');
  return b;
}

const act = (name, ...keys) => ({ name, keys }), opens = (name, ...keys) => ({ name, keys, picks: true });
// Phím tắt lấy từ tài liệu của Claude Desktop, thẻ Code; bảng nào mở ra thì chọn bằng số.
const claudeActs = [act('Phiên mới', 'ctrl', 'n'), act('Phiên trước', 'ctrl', 'shift', '['), act('Phiên sau', 'ctrl', 'shift', ']'),
  opens('Chế độ', 'ctrl', 'shift', 'm'), opens('Mô hình', 'ctrl', 'shift', 'i'), opens('Mức nghĩ', 'ctrl', 'shift', 'e'),
  act('Dừng', 'esc'), act('Thay đổi', 'ctrl', 'shift', 'd'), act('Kiểu xem', 'ctrl', 'o')];
const shellActs = [act('Enter', 'enter'), act('↑', 'up'), act('↓', 'down'), act('1', '1'), act('2', '2'), act('3', '3'),
  act('Đổi chế độ', 'shift', 'tab'), act('Dừng', 'esc'), act('Ctrl + C', 'ctrl', 'c')];
const actsFor = { claude: claudeActs, windowsterminal: shellActs, cmd: shellActs, powershell: shellActs, pwsh: shellActs };
const widths = { near: ['Chữ to', 1], mid: ['Vừa', 1.25], far: ['Thấy nhiều', 1.8] };

export function installTools({ touchViewer, input, zoom, stage, getHost, getDisplay, isConnected, openPanel, closePanel, showToast, refreshTouchMode, syncModifiers, reveal }) {
  const appBar = $('appBar'), frontNote = $('frontNote');
  const node = (tag, cls, text) => { const n = document.createElement(tag); if (cls) n.className = cls; if (text) n.textContent = text; return n; };
  const button = (text, run, cls = '') => { const b = node('button', cls, text); b.type = 'button'; b.onclick = run; return b; };
  const iconButton = (icon, label, run) => { const b = button('', run); b.innerHTML = svg(icons[icon]); b.setAttribute('aria-label', label); return b; };
  const fail = (e) => showToast(e?.message || 'Lệnh chưa tới máy đích. Hãy thử lại.', 5000);

  /* Cho máy đích biết còn người đang xem: nó tự gõ mật khẩu đã lưu lúc mới vào, và chỉ khóa lại
     khi không còn ai. Máy vừa được mở khóa thì nối lại. */
  (async () => {
    for (let was = false; ; await new Promise((r) => setTimeout(r, was ? 2000 : 20000))) {
      if (document.hidden) continue;
      try {
        const { locked } = await api('/api/view');
        if (was && !locked && !isConnected()) $('reconnect').click();
        was = Boolean(locked);
      } catch {}
    }
  })();

  const keyboard = touchViewer ? installOwnKeyboard({
    input, zoom, touchViewer, showToast, openPanel, closePanel,
    onToggle: () => { refreshTouchMode(); refit(); },
    actions: { pickPhotos: () => $('pickPhotos').click(), scan: openScan, onModifiers: syncModifiers, onTyping: () => { askTurn++; } },
  }) : null;

  /* ---- tự hiện bàn phím ----
     Sau khi bấm, hỏi máy đích xem chỗ vừa chọn có nhập chữ được không. Claude và vài ứng dụng
     khác lần đầu được hỏi phải mất chừng hai giây mới trả lời được nên hỏi thêm vài lần. */
  let askTurn = 0;
  input.onClick = () => {
    if (!keyboard) return;
    keyboard.clicked();
    if (pref('autoKeys', '1')) checkFocus();
  };
  async function checkFocus() {
    const turn = ++askTurn;
    let kind;
    try {
      for (const [i, ms] of [220, 450, 600, 800, 1000, 1000].entries()) {
        if (i > 1 && kind !== 'unknown') return;
        await new Promise((r) => setTimeout(r, ms));
        if (turn !== askTurn) return;
        kind = await api('/api/focus');
        if (turn !== askTurn) return;
        if (kind === 'text' && !input.isSoftKeyboardOpen()) keyboard.autoShow();
        if (kind === 'other') keyboard.close();
      }
    } catch {}
  }

  /* ---- gửi ảnh, tệp vào ứng dụng đang mở ---- */
  let sending = Promise.resolve(), request = null, stopped = false;
  const sizeText = (n) => { let u = 'KB', v = n / 1024; for (const x of ['MB', 'GB']) { if (v < 1000) break; u = x; v /= 1024; } return v.toFixed(v >= 100 || u === 'KB' ? 0 : 1).replace('.', ',') + ' ' + u; };
  const progress = (text) => showToast(text, { actionLabel: 'Dừng', onAction: () => { stopped = true; request?.abort(); } });
  function post(path, body, name) {
    return new Promise((done, reject) => {
      const x = request = new XMLHttpRequest();
      let shown = -1;
      progress(name);
      x.open('POST', path);
      x.upload.onprogress = (e) => {
        const pct = e.lengthComputable ? Math.floor((e.loaded * 100) / e.total) : 0;
        if (pct === shown) return;
        shown = pct;
        progress(pct >= 100 ? `${name}, đang dán` : `${name} ${pct}%, ${sizeText(e.total)}`);
      };
      x.onabort = () => reject(new Error('Đã dừng gửi.'));
      x.onerror = () => reject(new Error('Chưa gửi được tới máy đích. Kiểm tra kết nối rồi gửi lại.'));
      x.onload = () => {
        if (x.status >= 200 && x.status < 300) { done(); return; }
        let why = '';
        try { why = JSON.parse(x.responseText).error; } catch {}
        reject(new Error(why || 'Chưa gửi được.'));
      };
      x.send(body);
    }).finally(() => { request = null; });
  }
  const queue = (run) => { sending = sending.then(async () => { stopped = false; await run(); }).catch(fail); return sending; };
  const into = () => (app ? app.app : 'ứng dụng đang mở');
  const sendPhotos = (files) => queue(async () => {
    for (const [i, f] of files.entries()) {
      const name = files.length > 1 ? `Đang gửi ảnh ${i + 1}/${files.length}` : 'Đang gửi ảnh';
      progress(name);
      const body = await prepare(f);
      if (stopped) throw new Error('Đã dừng gửi.');
      await fitApp(); // ảnh phải vào đúng ứng dụng đang điều khiển
      await post('/api/photo', body, name);
      if (i + 1 < files.length) await new Promise((r) => setTimeout(r, 900)); // chờ ứng dụng nhận xong ảnh trước
    }
    showToast(`Đã dán ${files.length > 1 ? files.length + ' ảnh' : 'ảnh'} vào ${into()}`, 3000);
    checkPasted();
  });
  const sendFiles = (files) => queue(async () => {
    const what = files.length > 1 ? files.length + ' tệp' : files[0].name, body = new FormData();
    for (const f of files) body.append('f', f, f.name);
    await fitApp();
    await post('/api/attach', body, 'Đang gửi ' + what);
    showToast(`Đã dán ${what} vào ${into()}`, 3000);
    checkPasted();
  });
  // Dán bằng Ctrl + V nên ô nhập phải đang được chọn.
  async function checkPasted() {
    if (!app) return;
    try { if (await api('/api/focus') === 'other') showToast('Nếu chưa thấy, bấm vào ô nhập rồi gửi lại', 5000); } catch {}
  }
  for (const [id, send] of [['pickPhotos', sendPhotos], ['pickFiles', sendFiles]]) {
    $(id).onchange = (e) => {
      const files = [...e.target.files];
      e.target.value = '';
      if (files.length) send(files);
    };
  }
  function openScan() { location.href = '/scan/'; }

  /* ---- điều khiển riêng một ứng dụng ----
     Máy đích thu cửa sổ theo khổ khung ở đây; hình phóng đúng vào cửa sổ đó. */
  let app = null, fitting = null, fitTimer = 0, fitW = 0, fitH = 0, fitAgain = 0, picking = 0, front = null, poll = 0;
  const wideOf = (a) => { const w = readStorage('localStorage', 'hremote4.wide-' + a.exe); return widths[w] ? w : 'mid'; };
  function edge() {
    const box = stage.getBoundingClientRect(), bar = appBar.getBoundingClientRect();
    // Nút chuột và nút bàn phím nằm dưới cùng; chừa chỗ để không che ô nhập của ứng dụng.
    let dock = 0;
    for (const id of touchViewer && !keyboard?.isOpen() ? ['mouseDock', 'dockKeyboard'] : []) {
      const d = $(id);
      if (!d.hidden && !d.classList.contains('dock-hidden')) dock = Math.max(dock, d.offsetHeight + (id === 'dockKeyboard' ? 30 : 12));
    }
    return { top: Math.max(0, bar.bottom - box.top), bottom: dock, width: box.width, height: box.height };
  }
  function room() {
    const e = edge();
    return [Math.round(e.width), Math.round(e.height - e.top - Math.max(e.bottom, keyboard?.height() || 0))];
  }
  // Đưa ứng dụng lên trước và thu theo khung hiện tại; các lần gọi chồng nhau chạy lần lượt.
  function fitApp() {
    if (!app) return Promise.resolve();
    clearTimeout(fitTimer);
    const a = app, [w, h] = room();
    if (w < 100 || h < 50) return Promise.resolve();
    fitW = w;
    fitH = h;
    const now = (fitting || Promise.resolve()).catch(() => {})
      .then(() => (app === a ? api('/api/apps', 'POST', { do: 'open', id: a.id, w, h, wide: widths[wideOf(a)][1] }) : null))
      .then(() => look());
    fitting = now;
    now.catch(() => {}).then(() => { if (fitting === now) fitting = null; });
    return now;
  }
  // Xoay máy, mở hoặc đóng bàn phím: chờ khung đứng yên rồi mới đổi cỡ cửa sổ.
  function refit() {
    if (!app) return;
    clearTimeout(fitTimer);
    fitTimer = setTimeout(() => {
      const [w, h] = room();
      if (Math.abs(w - fitW) >= 2 || Math.abs(h - fitH) >= 2) fitApp().catch(fail);
    }, 250);
  }
  let shown = '';
  function show(state) {
    const rect = state ? focusOf(state.area, state.screen) : null, e = edge(), key = JSON.stringify([rect, e]);
    if (!rect || key === shown) return;
    shown = key;
    zoom.setFocus(rect, e);
  }
  async function look() {
    const a = app;
    if (!a) return;
    const s = await api('/api/tools?app=' + a.id);
    if (app !== a || s.locked) return;
    if (s.gone) { closeApp(a.app + ' đã đóng hoặc bị thu nhỏ'); return; }
    show(s);
    // Máy đích đã trả cửa sổ về chỗ cũ (mất kết nối lâu): thu lại.
    if (!s.held && !fitting && performance.now() - fitAgain > 3000) { fitAgain = performance.now(); fitApp().catch(fail); }
    front = s.front || null;
    frontNote.hidden = !front;
    if (front && frontNote.dataset.id !== String(front.id)) {
      frontNote.dataset.id = front.id;
      frontNote.replaceChildren(node('span', '', `${front.app} vừa hiện lên trước ${a.app}`),
        button('Mở ' + front.app, () => openApp(front)), button('Quay lại', () => { frontNote.hidden = true; fitApp().catch(fail); }));
    }
  }
  // Hỏi đều đặn, câu sau chỉ gửi khi câu trước đã xong.
  function watch() {
    clearTimeout(poll);
    if (!app) return;
    poll = setTimeout(async () => { try { if (!document.hidden && isConnected()) await look(); } catch {} watch(); }, 1000);
  }
  function setApp(a) {
    app = a;
    front = null;
    shown = '';
    frontNote.hidden = true;
    frontNote.dataset.id = '';
    if (a) writeStorage('sessionStorage', 'hremote4.app', JSON.stringify({ id: a.id, app: a.app, exe: a.exe }));
    else { writeStorage('sessionStorage', 'hremote4.app', ''); zoom.setFocus(null); }
    document.body.classList.toggle('app-mode', Boolean(a));
    appBar.hidden = !a;
    if (a) drawBar();
    watch();
  }
  function drawBar(picks) {
    clearTimeout(picking);
    const list = picks ? [...'123456'].map((n) => act(n, n)).concat(act('Đóng', 'esc')) : actsFor[app.exe] || [];
    const acts = node('div', 'appActs');
    acts.append(...list.map((a) => button(a.name, () => {
      if (keyboard) keyboard.press(...a.keys);
      if (picks || a.picks) drawBar(a.picks);
    })));
    const name = button(app.app, () => openTools(), 'appName');
    const small = button('A−', () => api('/api/apps', 'POST', { do: 'smaller', id: app.id }).catch(fail)), big = button('A+', () => api('/api/apps', 'POST', { do: 'bigger', id: app.id }).catch(fail));
    small.setAttribute('aria-label', 'Chữ nhỏ lại');
    big.setAttribute('aria-label', 'Chữ to ra');
    appBar.replaceChildren(iconButton('menu', 'Hiện thanh điều khiển', () => reveal(6000)), name, acts, small, big, iconButton('close', 'Về cả màn hình', () => closeApp()));
    if (picks) picking = setTimeout(() => { if (app) drawBar(); }, 10000);
  }
  async function openApp(a) {
    const had = app;
    closePanel();
    setApp(a);
    showToast('Đang mở ' + a.app, 1500);
    try { await fitApp(); } catch (e) {
      if (app === a) setApp(null);
      if (had) api('/api/apps', 'POST', { do: 'close' }).catch(() => {});
      fail(e);
    }
  }
  function closeApp(why) {
    if (!app) return;
    const last = fitting || Promise.resolve();
    setApp(null);
    clearTimeout(fitTimer);
    last.catch(() => {}).then(() => { if (!app) return api('/api/apps', 'POST', { do: 'close' }); }).catch(() => {});
    if (why) showToast(why, 4000);
  }
  if (touchViewer) {
    appBar.addEventListener('mousedown', (e) => e.preventDefault());
    new ResizeObserver(refit).observe(stage);
    // Trang tải lại giữa chừng (quét giấy tờ xong quay về) thì vào lại đúng ứng dụng.
    try {
      const a = JSON.parse(readStorage('sessionStorage', 'hremote4.app'));
      if (a?.id) {
        const wait = setInterval(() => { if (isConnected() && zoom.frame) { clearInterval(wait); if (!app) openApp(a); } }, 300);
        setTimeout(() => clearInterval(wait), 60000);
      }
    } catch {}
  }

  /* ---- bảng Công cụ ---- */
  function openTools() {
    const box = node('div', 'toolBox'), grid = node('div', 'toolGrid');
    const tile = (icon, label, run) => { const b = button('', run); b.innerHTML = svg(icons[icon]); b.append(node('span', '', label)); return b; };
    grid.append(tile('photo', 'Gửi ảnh', () => { closePanel(); $('pickPhotos').click(); }),
      tile('clip', 'Gửi tệp', () => { closePanel(); $('pickFiles').click(); }));
    if (touchViewer) grid.append(tile('scan', 'Quét giấy tờ', openScan), tile('mic', 'Giọng nói', () => { closePanel(); keyboard.openVoice(); }));
    box.append(grid);

    if (touchViewer) {
      const list = node('div', 'appList');
      box.append(node('div', 'toolLabel', 'Điều khiển riêng ứng dụng'));
      if (app) {
        const seg = node('div', 'segmented wide');
        seg.setAttribute('role', 'group');
        for (const [k, [name]] of Object.entries(widths)) {
          const b = button(name, () => { writeStorage('localStorage', 'hremote4.wide-' + app.exe, k); closePanel(); fitApp().catch(fail); });
          b.setAttribute('aria-pressed', String(wideOf(app) === k));
          seg.append(b);
        }
        box.append(seg);
      }
      list.append(node('p', 'sub', 'Đang hỏi máy đích'));
      box.append(list);
      fillApps(list);

      const more = node('div', 'toolSettings');
      const flag = (label, on, set) => {
        const row = node('div', 'field'), b = button('', () => { const next = b.getAttribute('aria-checked') !== 'true'; b.setAttribute('aria-checked', String(next)); set(next); }, 'switch');
        b.setAttribute('role', 'switch');
        b.setAttribute('aria-checked', String(on));
        b.setAttribute('aria-label', label);
        row.append(node('span', '', label), b);
        more.append(row);
      };
      const link = (label, run) => { const row = node('div', 'field'); row.append(node('span', '', label), button('Mở', run)); more.append(row); };
      box.append(node('div', 'toolLabel', 'Tùy chỉnh'));
      flag('Tự hiện bàn phím ở ô nhập', pref('autoKeys', '1'), (on) => setPref('autoKeys', on));
      flag('Gõ tiếng Việt (Telex)', keyboard.isViet(), (on) => keyboard.setViet(on));
      flag('Máy đích về 1920 × 1080', pref('fullHd', '1'), (on) => { setPref('fullHd', on); showToast('Áp dụng từ lần kết nối sau', 2500); });
      link('Sắp xếp hàng phím', keyboard.openOrder);
      link('Khóa giọng nói', keyboard.openVoiceSettings);
      box.append(more);
    } else box.append(node('p', 'sub', 'Ảnh và tệp được dán vào ứng dụng đang mở trên máy đích.'));
    openPanel('Công cụ', box, $('toolsButton'));
  }
  async function fillApps(list) {
    try {
      const all = (await api('/api/apps')).sort((a, b) => (b.exe === 'claude') - (a.exe === 'claude'));
      const row = (a, on, run) => {
        const b = button('', run, 'appRow'), text = node('span', 'rowInfo');
        if (a.icon) { const i = node('img'); i.src = a.icon; i.alt = ''; b.append(i); } else if (!a.id) { const i = node('b'); i.innerHTML = svg('M3 5h18v11H3zM8 20h8M12 16v4'); b.append(i); } else b.append(node('b', '', a.app.slice(0, 1).toUpperCase()));
        text.append(node('span', 'rowTitle', a.app), node('span', 'rowMeta', a.title));
        b.append(text);
        b.setAttribute('aria-current', String(on));
        return b;
      };
      list.replaceChildren(row({ app: 'Cả màn hình', title: 'Thấy mọi thứ trên máy đích' }, !app, () => { closePanel(); closeApp(); }),
        ...all.map((a) => row(a, app?.id === a.id, () => openApp(a))));
    } catch (e) { list.replaceChildren(node('p', 'sub', e.message)); }
  }
  $('toolsButton').onclick = openTools;

  return { keyboard, openTools };
}
