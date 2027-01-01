/* Thao tác ở màn hình khóa. Phần công cụ chạy dưới quyền người dùng nên không với tới màn hình đó;
   nhân thì có, khi máy đích đã cài phần Mở khóa. Ở đây đổi thao tác của trang sang lệnh của nhân. */
const named = {
  backspace: 'Backspace', tab: 'Tab', enter: 'Enter', shift: 'ShiftLeft', ctrl: 'ControlLeft', alt: 'AltLeft', capslock: 'CapsLock', esc: 'Escape',
  space: 'Space', pageup: 'PageUp', pagedown: 'PageDown', end: 'End', home: 'Home', left: 'ArrowLeft', up: 'ArrowUp', right: 'ArrowRight',
  down: 'ArrowDown', insert: 'Insert', delete: 'Delete', win: 'MetaLeft', menu: 'ContextMenu', ';': 'Semicolon', '=': 'Equal', ',': 'Comma', '-': 'Minus',
  '.': 'Period', '/': 'Slash', '`': 'Backquote', '[': 'BracketLeft', '\\': 'Backslash', ']': 'BracketRight', "'": 'Quote',
  'num*': 'NumpadMultiply', 'num+': 'NumpadAdd', 'num-': 'NumpadSubtract', 'num.': 'NumpadDecimal', 'num/': 'NumpadDivide',
};
export const codeOf = (k) => named[k] || (/^[a-z]$/.test(k) ? 'Key' + k.toUpperCase() : /^\d$/.test(k) ? 'Digit' + k : /^num\d$/.test(k) ? 'Numpad' + k.slice(3) : /^f([1-9]|1\d|2[0-4])$/.test(k) ? k.toUpperCase() : '');
const bits = [1, 4, 2];

/** send(lệnh) trả về false khi kênh chưa mở. Hàm trả về nhận một loạt thao tác và cho biết đã gửi hết chưa. */
export function atLockScreen(send) {
  let x = 0.5, y = 0.5, buttons = 0;
  const held = new Set();
  const key = (k, down) => {
    const code = codeOf(k);
    if (!code) return true;
    if (down) held.add(k); else held.delete(k);
    return send({ type: 'key', action: down ? 'down' : 'up', code });
  };
  const button = (b, down) => {
    buttons = down ? buttons | bits[b] : buttons & ~bits[b];
    return send({ type: 'pointer', action: down ? 'down' : 'up', x, y, button: b, buttons });
  };
  const press = (keys) => {
    if (keys.includes('ctrl') && keys.includes('alt') && keys.includes('delete')) return send({ type: 'sas' });
    const down = keys.map((k) => key(k, true)), up = [...keys].reverse().map((k) => key(k, false));
    return [...down, ...up].every(Boolean);
  };
  const text = (s) => s.split(/(\r?\n)/).every((part) => (!part ? true : /\n/.test(part) ? press(['enter']) : send({ type: 'text', text: part })));
  function one(e) {
    if (Number.isFinite(e.x) && Number.isFinite(e.y)) { x = Math.min(1, Math.max(0, e.x)); y = Math.min(1, Math.max(0, e.y)); }
    switch (e.t) {
      case 'move': return send({ type: 'pointer', action: 'move', x, y, buttons });
      case 'down': case 'up': return e.b in bits ? button(e.b, e.t === 'down') : true;
      // Phần công cụ dùng đơn vị của Windows (120 một nấc, lên là dương); nhân nhận điểm ảnh, xuống là dương.
      case 'wheel': return send({ type: 'wheel', x, y, dx: (e.dx || 0) / 1.2, dy: -(e.dy || 0) / 1.2 });
      case 'keydown': case 'keyup': return key(e.k, e.t === 'keydown');
      case 'press': return Array.from({ length: Math.min(200, e.n || 1) }, () => press(e.keys)).every(Boolean);
      case 'text': return text(e.s);
      case 'release': release(); return true;
      default: return true;
    }
  }
  function release() {
    for (const k of [...held]) key(k, false);
    for (const b of [0, 1, 2]) if (buttons & bits[b]) button(b, false);
  }
  const run = (events) => events.map(one).every((ok) => ok !== false);
  run.release = release;
  return run;
}
