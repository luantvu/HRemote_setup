import test from 'node:test';
import assert from 'node:assert/strict';
import { SUPPORTED_LOCALES, normalizeLanguage, setLocale, t } from '../web/i18n.js';
import { VI_DICT } from '../web/i18n-vi.js';

test('Vietnamese is bundled, complete and the default', () => {
  assert.deepEqual([...SUPPORTED_LOCALES].sort(), ['en', 'vi']);
  assert.equal(normalizeLanguage('vi-VN'), 'vi');
  assert.ok(Object.keys(VI_DICT).length > 100);
  for (const [key, value] of Object.entries(VI_DICT)) {
    assert.equal(typeof value, 'string', key);
    assert.ok(value.trim(), key);
  }
  setLocale('vi');
  assert.equal(t('conn.connect'), VI_DICT['conn.connect']);
});
