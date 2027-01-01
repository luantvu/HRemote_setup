import test from 'node:test';
import assert from 'node:assert/strict';
import { createTypist, telex, untelex } from '../web/telex.js';

test('Telex ghép dấu và giữ nguyên từ không phải tiếng Việt', () => {
  for (const [raw, want] of [
    ['tieesng', 'tiếng'], ['Vieejt', 'Việt'], ['dduwowngf', 'đường'], ['nguwowif', 'người'], ['hoaf', 'hòa'],
    ['ddaats', 'đất'], ['Quarng', 'Quảng'], ['Trij', 'Trị'], ['claude', 'claude'], ['windows', 'windows'], ['chuyeenr', 'chuyển'],
  ]) assert.equal(telex(raw), want);
  for (const s of ['tiếng', 'đường', 'người', 'chuyển']) assert.equal(telex(untelex(s)), s);
});

// Máy đích giả: chỉ biết nhận chữ và xóa lùi.
function target(viet = true) {
  let s = '';
  const t = createTypist({ viet: () => viet, text: (x) => { s += x; }, back: (n) => { s = [...s].slice(0, -n).join(''); } });
  const press = (keys) => { for (const k of keys) k === ' ' ? t.space(false) : t.type(k); };
  return { t, press, get s() { return s; } };
}

test('chữ trên máy đích đúng sau khi gõ, xóa lùi và sửa dấu', () => {
  const m = target();
  m.press('Coongj hoaf xax hooij');
  assert.equal(m.s, 'Cộng hòa xã hội');
  m.t.erase(); m.t.erase();
  assert.equal(m.s, 'Cộng hòa xã h');
  m.press('oojp');
  assert.equal(m.s, 'Cộng hòa xã hộp');
});

test('hai dấu cách thành dấu chấm, chữ đọc thay đúng đoạn cũ', () => {
  const m = target();
  m.press('xong');
  m.t.space(false);
  assert.equal(m.t.space(true), true);
  assert.equal(m.s, 'xong. ');
  m.t.insert('họp thứ hai');
  assert.ok(m.t.endsWith('họp thứ hai'));
  m.t.insert('họp thứ ba', 'họp thứ hai');
  assert.equal(m.s, 'xong. họp thứ ba');
  m.t.reset();
  assert.equal(m.t.erase(), false);
});

test('đoạn dài không làm gửi lại chữ cũ', () => {
  const m = target(false);
  const text = 'abc '.repeat(700);
  m.press(text);
  assert.equal(m.s, text);
});
