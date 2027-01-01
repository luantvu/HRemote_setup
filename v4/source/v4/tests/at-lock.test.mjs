import test from 'node:test';
import assert from 'node:assert/strict';
import { atLockScreen } from '../web/at-lock.js';

const rec = () => { const out = []; return [out, atLockScreen((e) => { out.push(e); return true; })]; };
test('gõ mật khẩu rồi Enter', () => {
  const [out, run] = rec();
  assert.equal(run([{ t: 'text', s: 'mat11ss\n' }, { t: 'press', keys: ['shift', 'a'], n: 1 }]), true);
  assert.deepEqual(out.map((e) => e.text || e.action + e.code), ['mat11ss', 'downEnter', 'upEnter', 'downShiftLeft', 'downKeyA', 'upKeyA', 'upShiftLeft']);
});
test('chạm, rê, cuộn', () => {
  const [out, run] = rec();
  run([{ t: 'move', x: 0.25, y: 2 }, { t: 'down', b: 0 }, { t: 'move', x: 0.5, y: 0.5 }, { t: 'up', b: 0 }, { t: 'wheel', dx: 0, dy: -120 }]);
  assert.deepEqual(out.map((e) => [e.action || e.type, e.x, e.y, e.buttons, e.dy]), [['move', 0.25, 1, 0, undefined], ['down', 0.25, 1, 1, undefined], ['move', 0.5, 0.5, 1, undefined], ['up', 0.5, 0.5, 0, undefined], ['wheel', 0.5, 0.5, undefined, 100]]);
});
test('Ctrl Alt Delete, nhả phím còn giữ, kênh đóng', () => {
  const [out, run] = rec();
  run([{ t: 'press', keys: ['ctrl', 'alt', 'delete'] }, { t: 'keydown', k: 'shift' }, { t: 'release' }]);
  assert.deepEqual(out.map((e) => e.type + (e.action || '')), ['sas', 'keydown', 'keyup']);
  assert.equal(atLockScreen(() => false)([{ t: 'text', s: 'a' }]), false);
});
