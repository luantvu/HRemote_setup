// Bàn phím riêng của HRemote trên iPhone, iPad: bố trí như iPhone, gõ Telex, hàng phím phía
// trên, phím tắt nhanh, giọng nói. Chữ gửi thẳng sang máy đích nên không cần Unikey ở đó.
import { api, readStorage, writeStorage } from './api.js';
import { createTypist } from './telex.js';
import { installVoice } from './voice.js';

const $ = (id) => document.getElementById(id);

export const svg = (d) =>
  `<svg class="okIcon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${d}"/></svg>`;
export const icons = {
  photo: 'M4 5h16v14H4zM4 16l5-5 4 4 2-2 5 5M15.5 9h.01',
  scan: 'M4 8V4h4M16 4h4v4M20 16v4h-4M8 20H4v-4M4 12h16',
  clip: 'M19 11l-7.5 7.5a4.6 4.6 0 0 1-6.5-6.5L13 4a3.1 3.1 0 0 1 4.4 4.4L9.5 16.3a1.5 1.5 0 0 1-2.2-2.2L14 7.5',
  mic: 'M12 3a3 3 0 0 1 3 3v5a3 3 0 0 1-6 0V6a3 3 0 0 1 3-3zM5.5 11a6.5 6.5 0 0 0 13 0M12 17.5V21',
  keys: 'M3 6h18v12H3zM7 10h.01M11 10h.01M15 10h.01M8 14h8',
  hide: 'M6 9l6 6 6-6',
  bolt: 'M13 3L5 13.5h6L10 21l8-10.5h-6z',
  enter: 'M20 5v6a3 3 0 0 1-3 3H5M9 10l-4 4 4 4',
  back: 'M9 5h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H9l-6-7zM12 9.5l5 5M17 9.5l-5 5',
  shift: 'M12 4l8 9h-4v6H8v-6H4z',
  left: 'M19 12H5M11 6l-6 6 6 6',
  right: 'M5 12h14M13 6l6 6-6 6',
  up: 'M12 19V5M6 11l6-6 6 6',
  down: 'M12 5v14M6 13l6 6 6-6',
  close: 'M6 6l12 12M18 6L6 18',
  menu: 'M5 12h.01M12 12h.01M19 12h.01',
};

const codeOf = {
  ctrl: 'ControlLeft', shift: 'ShiftLeft', alt: 'AltLeft', win: 'MetaLeft', enter: 'Enter', tab: 'Tab', esc: 'Escape',
  space: 'Space', backspace: 'Backspace', delete: 'Delete', insert: 'Insert', left: 'ArrowLeft', right: 'ArrowRight',
  up: 'ArrowUp', down: 'ArrowDown', home: 'Home', end: 'End', pageup: 'PageUp', pagedown: 'PageDown', capslock: 'CapsLock',
  ';': 'Semicolon', '=': 'Equal', ',': 'Comma', '-': 'Minus', '.': 'Period', '/': 'Slash', '`': 'Backquote',
  '[': 'BracketLeft', '\\': 'Backslash', ']': 'BracketRight', "'": 'Quote',
};
// Tên phím dùng chung với máy đích (phím tắt đã lưu) sang mã phím của trình duyệt.
export const keyCode = (k) =>
  codeOf[k] || (/^[a-z]$/.test(k) ? 'Key' + k.toUpperCase() : /^\d$/.test(k) ? 'Digit' + k : k.toUpperCase());

const LAYERS = {
  abc: ['qwertyuiop', 'asdfghjkl', 'zxcvbnm'],
  num: ['1234567890', '-/:;()&@"', ".,?!'"],
  sym: ['[]{}#%^*+=', '_\\|~<>$€•', ".,?!'"],
};
const keyNames = {
  ctrl: 'Ctrl', shift: 'Shift', alt: 'Alt', win: 'Win', enter: 'Enter', tab: 'Tab', esc: 'Esc', space: 'Dấu cách',
  backspace: 'Xóa lùi', delete: 'Delete', insert: 'Insert', left: '←', right: '→', up: '↑', down: '↓', home: 'Home',
  end: 'End', pageup: 'Page Up', pagedown: 'Page Down',
};
const showKey = (k) => keyNames[k] || k.toUpperCase();
const combo = (keys) => keys.map(showKey).join(' + ');

// Thứ tự mặc định do người dùng chọn ngày 24/12/2026.
const STRIP = [
  ['tab', 'Tab', 'tab'], ['copy', 'Chép', 'ctrl', 'c'], ['paste', 'Dán', 'ctrl', 'v'], ['all', 'Chọn hết', 'ctrl', 'a'],
  ['mod-win', 'Win'], ['mod-ctrl', 'Ctrl'], ['mod-shift', 'Shift'], ['mod-alt', 'Alt'],
  ['esc', 'Esc', 'esc'], ['left', 'Sang trái', 'left'], ['right', 'Sang phải', 'right'], ['up', 'Lên', 'up'], ['down', 'Xuống', 'down'],
  ['phone', 'Dán từ máy này'], ['cut', 'Cắt', 'ctrl', 'x'], ['undo', 'Hoàn tác', 'ctrl', 'z'], ['swap', 'Đổi cửa sổ', 'alt', 'tab'],
  ['line', 'Xuống dòng', 'shift', 'enter'],
];
const ORDER_KEY = 'hremote4.strip';

export function installOwnKeyboard({ input, zoom, touchViewer, showToast, openPanel, closePanel, onToggle, actions }) {
  const root = $('ownKeys'), kb = $('okBoard'), strip = $('okStrip'), tools = $('okTools');
  let open = false, layer = 'abc', shift = 0, lastShift = 0, lastSpace = 0, quick = [], editing = false;
  let viet = readStorage('localStorage', 'hremote4.viet') !== '0';
  let hard = touchViewer && matchMedia('(any-hover: hover)').matches;
  const modCodes = ['MetaLeft', 'ControlLeft', 'ShiftLeft', 'AltLeft'];
  const anyMod = () => modCodes.some((c) => input.hasModifier(c));

  const typist = createTypist({
    viet: () => viet,
    text: (s) => input.sendText(s),
    back: (n) => { for (let i = 0; i < n; i++) input.keyTap('Backspace'); },
  });
  const voice = installVoice({
    kb, typist, showToast, openPanel, closePanel,
    dropMods: () => dropMods(),
    show: () => { if (!open) setOpen(true, 'voice'); else { layer = 'voice'; draw(); } },
    leave: () => { layer = 'abc'; draw(); },
    active: () => open && layer === 'voice',
    enter: () => enterKey(),
  });

  function press(...keys) {
    typist.reset();
    if (keys.length === 1) input.keyTap(keyCode(keys[0]));
    else if (keys.length === 2 && keys[0] === 'ctrl' && 'cx'.includes(keys[1])) input.keyCombo('ControlLeft', keyCode(keys[1]));
    else input.pressKeys(keys.map(keyCode));
  }
  function dropMods() {
    for (const c of modCodes) if (input.hasModifier(c)) input.toggleModifier(c);
  }

  /* ---- hàng phím ---- */
  const stripButtons = new Map();
  for (const [id, label, ...keys] of STRIP) {
    const b = document.createElement('button');
    b.type = 'button';
    b.tabIndex = -1;
    if (icons[id]) { b.innerHTML = svg(icons[id]); b.setAttribute('aria-label', label); b.className = 'sq'; } else b.textContent = label;
    if (id.startsWith('mod-')) {
      const code = codeOf[id.slice(4)];
      b.dataset.mod = code;
      b.setAttribute('aria-pressed', 'false');
      b.onclick = () => { typist.endWord(); input.toggleModifier(code); };
    } else if (id === 'phone') b.onclick = () => { typist.reset(); input.keyCombo('ControlLeft', 'KeyV'); };
    else if (icons[id]) repeats(b, () => press(...keys));
    else b.onclick = () => press(...keys);
    stripButtons.set(id, b);
  }
  // Mũi tên: giữ thì lặp lại.
  function repeats(b, run) {
    let timer, repeated = false;
    b.onclick = () => { if (!repeated) run(); repeated = false; };
    b.addEventListener('pointerdown', () => {
      repeated = false;
      timer = setTimeout(function again() { repeated = true; run(); timer = setTimeout(again, 70); }, 420);
    });
    for (const t of ['pointerup', 'pointercancel', 'pointerleave']) b.addEventListener(t, () => clearTimeout(timer));
  }
  function order() {
    let saved = null;
    try { saved = JSON.parse(readStorage('localStorage', ORDER_KEY)); } catch {}
    const known = Array.isArray(saved) ? saved.filter((id) => stripButtons.has(id)) : [];
    return [...new Set([...known, ...stripButtons.keys()])];
  }
  const layStrip = () => strip.replaceChildren(...order().map((id) => stripButtons.get(id)));
  layStrip();
  input.onModifiersChange = () => {
    for (const b of strip.querySelectorAll('[data-mod]')) b.setAttribute('aria-pressed', String(input.hasModifier(b.dataset.mod)));
    actions.onModifiers?.();
  };

  /* ---- phím chữ ---- */
  function keyButton(html, cls, run, name) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = cls;
    b.innerHTML = `<b>${html}</b>`;
    b.tabIndex = -1;
    if (name) b.setAttribute('aria-label', name);
    b.run = run;
    return b;
  }
  function draw() {
    if (layer === 'voice') { voice.draw(); return; }
    voice.leaveView();
    const abc = layer === 'abc';
    const row = (...x) => { const d = document.createElement('div'); d.className = 'r'; d.append(...x); return d; };
    const gap = () => { const d = document.createElement('i'); d.className = 'gap'; return d; };
    const keys = (str) => [...str].map((c) => {
      const s = abc && shift ? c.toUpperCase() : c, b = keyButton('', 'letter', () => typeKey(s));
      b.firstChild.textContent = b.firstChild.dataset.k = s;
      return b;
    });
    const back = keyButton(svg(icons.back), 'fn w15 e', backKey, 'Xóa lùi');
    back.repeat = true;
    // Giữ phím cách để đổi giữa gõ dấu (VI) và không dấu (EN).
    const space = (cls) => {
      const b = keyButton(`<small>${viet ? 'VI' : 'EN'}</small>`, cls, spaceKey, `Dấu cách, giữ để chuyển sang ${viet ? 'EN' : 'VI'}`);
      b.hold = () => setViet(!viet);
      return b;
    };
    const enter = keyButton(svg(icons.enter), 'fn go w25', enterKey, 'Enter');
    if (layer === 'quick') {
      kb.replaceChildren(quickPanel(), row(
        keyButton('ABC', 'fn w12', () => setLayer('abc')),
        keyButton(editing ? 'Xong' : 'Sửa', 'fn w25', () => { editing = !editing; draw(); }),
        space('w25'), back, enter));
      return;
    }
    const left = abc
      ? keyButton(svg(icons.shift), 'fn w15 l' + (shift === 2 ? ' lock' : ''), tapShift, shift === 2 ? 'Đang khóa chữ hoa' : 'Chữ hoa')
      : keyButton(layer === 'num' ? '#+=' : '123', 'fn w15 l', () => setLayer(layer === 'num' ? 'sym' : 'num'));
    if (abc) left.setAttribute('aria-pressed', String(shift > 0));
    const rows = LAYERS[layer];
    kb.replaceChildren(
      row(...keys(rows[0])),
      abc ? row(gap(), ...keys(rows[1]), gap()) : row(...keys(rows[1])),
      row(left, ...keys(rows[2]), back),
      row(keyButton(abc ? '123' : 'ABC', 'fn w12', () => setLayer(abc ? 'num' : 'abc')),
        keyButton(svg(icons.bolt), 'fn w12', () => setLayer('quick'), 'Phím tắt nhanh'), space('w50'), enter));
  }
  function setLayer(l) { layer = l; editing = false; draw(); }
  function setShift(n) { if (n !== shift) { shift = n; if (layer === 'abc') draw(); } }
  function tapShift() {
    const at = performance.now(), twice = at - lastShift < 350;
    lastShift = at;
    setShift(shift === 2 ? 0 : twice ? 2 : shift ? 0 : 1);
  }
  function setViet(on) {
    typist.endWord();
    viet = on;
    writeStorage('localStorage', 'hremote4.viet', on ? '1' : '0');
    if (open) draw();
    showToast(on ? 'VI: gõ dấu tiếng Việt kiểu Telex' : 'EN: gõ không dấu', 1800);
  }
  function typeKey(c) {
    actions.onTyping?.();
    if (anyMod()) {
      typist.reset();
      if (!input.sendShortcut(c)) showToast('Phím này không dùng được với Ctrl, Alt, Shift.', 2500);
    } else typist.type(c);
    if (shift === 1) setShift(0);
  }
  function spaceKey() {
    if (anyMod()) { typist.reset(); input.keyTap('Space'); return; }
    const at = performance.now(), dot = typist.space(at - lastSpace < 350);
    lastSpace = dot ? 0 : at;
    if (/[.!?] $/.test(typist.now())) setShift(1);
    if (layer === 'num' || layer === 'sym') setLayer('abc');
  }
  function enterKey() { typist.reset(); input.keyTap('Enter'); setShift(1); }
  function backKey() {
    if (!anyMod() && typist.erase()) return;
    typist.reset();
    input.keyTap('Backspace');
  }

  /* Gõ ngay khi chạm, không chờ nhấc tay, để hai ngón cái gõ xen nhau vẫn đủ chữ. */
  kb.addEventListener('touchstart', (e) => { if (!e.target.closest('#okQuick, #okVoice')) e.preventDefault(); }, { passive: false });
  let waiting = null; // phím cách đang chờ biết là bấm hay giữ
  kb.addEventListener('pointerdown', (e) => {
    const b = e.target.closest('button');
    if (!b?.run) return;
    e.preventDefault();
    waiting?.(); // gõ phím khác khi chưa nhấc phím cách thì dấu cách vào trước
    let timer;
    const face = b.firstChild.dataset.k;
    const release = (up) => { removeEventListener('pointerup', up); removeEventListener('pointercancel', up); };
    if (b.hold) {
      const tap = waiting = () => { clearTimeout(timer); if (waiting === tap) waiting = null; b.run(); };
      timer = setTimeout(() => { waiting = null; b.hold(); }, 450);
      b.classList.add('down');
      const up = (x) => {
        if (x.pointerId !== e.pointerId) return;
        if (waiting === tap) { if (x.type === 'pointerup') tap(); else { clearTimeout(timer); waiting = null; } }
        b.classList.remove('down');
        release(up);
      };
      addEventListener('pointerup', up);
      addEventListener('pointercancel', up);
      return;
    }
    b.run();
    // Bấm phím có thể làm bàn phím vẽ lại; tìm phím mới ở cùng chỗ để tô sáng.
    const lit = b.isConnected ? b : document.elementFromPoint(e.clientX, e.clientY)?.closest('#okBoard button') || b;
    lit.classList.add('down');
    if (face && lit !== b && lit.firstChild) lit.firstChild.dataset.k = face;
    if (b.repeat) timer = setTimeout(function again() { b.run(); timer = setTimeout(again, 65); }, 420);
    const up = (x) => {
      if (x.pointerId !== e.pointerId) return;
      clearTimeout(timer);
      lit.classList.remove('down');
      release(up);
    };
    addEventListener('pointerup', up);
    addEventListener('pointercancel', up);
  });
  // Bấm vào bàn phím không được lấy mất chỗ nhận phím của hình.
  root.addEventListener('mousedown', (e) => e.preventDefault());
  root.addEventListener('contextmenu', (e) => e.preventDefault());

  /* ---- phím tắt nhanh, lưu trên máy đích nên iPhone và iPad dùng chung ---- */
  async function loadQuick() {
    try { quick = await api('/api/shortcuts'); if (layer === 'quick') draw(); } catch {}
  }
  async function saveQuick(list) {
    try { await api('/api/shortcuts', 'POST', list); quick = list; return true; } catch (e) { showToast(e.message, 4000); return false; }
  }
  function quickPanel() {
    const box = document.createElement('div');
    box.id = 'okQuick';
    box.classList.toggle('editing', editing);
    const tile = (top, sub, run, cls = '') => {
      const b = document.createElement('button'), a = document.createElement('span');
      b.type = 'button';
      b.className = cls;
      a.textContent = top;
      b.append(a);
      if (sub) { const c = document.createElement('span'); c.textContent = sub; b.append(c); }
      b.onclick = run;
      return b;
    };
    quick.forEach((q, i) => box.append(tile(q.name || combo(q.keys), q.name && combo(q.keys), () => { if (editing) editQuick(i); else press(...q.keys); })));
    box.append(tile('+ Thêm', '', () => editQuick(-1), 'add'));
    return box;
  }
  function editQuick(i) {
    const f = document.createElement('form'), q = quick[i] || { name: '', keys: ['ctrl', 'c'] }, mods = ['ctrl', 'shift', 'alt', 'win'];
    const main = q.keys.find((k) => !mods.includes(k)) || '';
    const opt = (k) => `<option value="${k}"${k === main ? ' selected' : ''}>${k ? showKey(k) : 'Không có'}</option>`;
    const set = (name, list) => `<optgroup label="${name}">${list.map(opt).join('')}</optgroup>`;
    f.className = 'toolForm';
    f.innerHTML = `<div class="segmented wide">${mods.map((k) => `<button type="button" data-hold="${k}" aria-pressed="${q.keys.includes(k)}">${showKey(k)}</button>`).join('')}</div>
      <label>Phím chính<select>${opt('')}${set('Chữ', [...'abcdefghijklmnopqrstuvwxyz'])}${set('Số', [...'0123456789'])}${set('Phím khác', Object.keys(keyNames).slice(4))}${set('Phím F', Array.from({ length: 12 }, (_, n) => 'f' + (n + 1)))}${set('Dấu', [...'-=[];,./`\\'])}</select></label>
      <label>Tên hiển thị, có thể bỏ trống<input maxlength="24" autocomplete="off" placeholder="Ví dụ: Lưu"></label>
      <div class="toolEnd">${i < 0 ? '' : '<button type="button" class="danger" data-del>Xóa</button>'}<button class="primary">Lưu</button></div>`;
    f.querySelector('input').value = q.name;
    for (const b of f.querySelectorAll('[data-hold]')) b.onclick = () => b.setAttribute('aria-pressed', String(b.getAttribute('aria-pressed') !== 'true'));
    const store = async (list) => { if (await saveQuick(list)) { closePanel(); draw(); } };
    if (i >= 0) f.querySelector('[data-del]').onclick = () => store(quick.filter((_, n) => n !== i));
    f.onsubmit = (e) => {
      e.preventDefault();
      const keys = [...f.querySelectorAll('[data-hold][aria-pressed=true]')].map((b) => b.dataset.hold), last = f.querySelector('select').value;
      if (last) keys.push(last);
      if (!keys.length) { showToast('Hãy chọn ít nhất một phím.', 2500); return; }
      const item = { name: f.querySelector('input').value.trim(), keys };
      store(i < 0 ? [...quick, item] : quick.map((x, n) => (n === i ? item : x)));
    };
    openPanel(i < 0 ? 'Thêm phím tắt' : 'Sửa phím tắt', f);
  }
  function openOrder() {
    const box = document.createElement('div');
    box.className = 'orderList';
    const fill = () => box.replaceChildren(...order().map((id, at, all) => {
      const row = document.createElement('div'), name = document.createElement('span');
      row.className = 'field';
      name.textContent = STRIP.find((s) => s[0] === id)[1];
      const move = (by, icon, label) => {
        const b = document.createElement('button');
        b.type = 'button'; b.className = 'rowIconBtn'; b.innerHTML = svg(icons[icon]); b.setAttribute('aria-label', label + ' ' + name.textContent);
        b.disabled = !all[at + by];
        b.onclick = () => {
          const next = [...all];
          [next[at], next[at + by]] = [next[at + by], next[at]];
          writeStorage('localStorage', ORDER_KEY, JSON.stringify(next));
          layStrip();
          fill();
        };
        return b;
      };
      const pair = document.createElement('div');
      pair.className = 'displayRowActions';
      pair.append(move(-1, 'up', 'Đưa lên'), move(1, 'down', 'Đưa xuống'));
      row.append(name, pair);
      return row;
    }));
    fill();
    openPanel('Sắp xếp hàng phím', box);
  }

  /* ---- hàng nút dưới cùng ---- */
  const toolButton = (icon, label, run) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.tabIndex = -1;
    b.innerHTML = svg(icons[icon]);
    b.setAttribute('aria-label', label);
    b.onclick = run;
    return b;
  };
  tools.append(
    toolButton('photo', 'Gửi ảnh', () => actions.pickPhotos()),
    toolButton('scan', 'Quét giấy tờ', () => actions.scan()),
    toolButton('mic', 'Nhập bằng giọng nói', () => voice.open()),
    toolButton('keys', 'Dùng bàn phím của iPhone', () => { setOpen(false); input.openSoftKeyboard(); }),
    toolButton('hide', 'Ẩn bàn phím', () => setOpen(false)),
  );

  function place() {
    zoom?.setKeyboardInset?.(open ? root.offsetHeight : 0, open ? input.getAnchorClientY?.() : undefined, open ? 40 : 0);
  }
  function setOpen(on, first = 'abc') {
    if (on === open || (on && !touchViewer)) return;
    open = on;
    root.hidden = !on;
    typist.reset();
    if (on) { layer = first; shift = 0; draw(); loadQuick(); } else { voice.leaveView(); dropMods(); }
    onToggle?.();
    place();
  }
  if (touchViewer) new ResizeObserver(() => { if (open) { onToggle?.(); place(); } }).observe(root);

  /* ---- bàn phím rời của iPad ----
     Đang ở VI thì chữ đi qua Telex của trang; phím khác gửi nguyên sang máy đích. */
  const swallowed = new Set();
  function filterKey(e) {
    if (!touchViewer) return false;
    if (e.type === 'keyup') return swallowed.delete(e.code);
    if (!hard) { hard = true; if (open) { setOpen(false); showToast('Đang dùng bàn phím rời', 1800); } }
    const plain = !e.ctrlKey && !e.metaKey && !e.altKey && !anyMod();
    if (/^(Shift|CapsLock)/.test(e.code)) return false;
    if (viet && plain) {
      let used = true;
      if (/^[a-z]$/i.test(e.key)) typist.type(e.key);
      else if (e.key === ' ') typist.space(false);
      else if (e.key === 'Backspace') used = typist.erase();
      else used = false;
      if (used) { swallowed.add(e.code); return true; }
    }
    typist.reset();
    return false;
  }
  input.keyFilter = filterKey;

  return {
    isOpen: () => open,
    height: () => (open ? root.offsetHeight : 0),
    open: () => { hard = false; setOpen(true); },
    close: () => setOpen(false),
    // Tự hiện theo ô nhập trên máy đích; đang có bàn phím rời thì thôi.
    autoShow: () => { if (!hard) setOpen(true); },
    clicked: () => typist.reset(),
    press,
    openOrder,
    openVoice: () => voice.open(),
    openVoiceSettings: () => voice.settings(),
    isViet: () => viet,
    setViet,
  };
}
