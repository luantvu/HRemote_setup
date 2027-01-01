// Bộ gõ tiếng Việt và phần theo dõi chữ đã gửi, lấy từ HRemote.

const cutter = globalThis.Intl?.Segmenter ? new Intl.Segmenter('vi', { granularity: 'grapheme' }) : null;
export const letters = s => cutter ? [...cutter.segment(s)].map(x => x.segment) : [...s];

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
export function telex(raw) {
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
export function untelex(s) {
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

/* Theo dõi chữ vừa gõ ở chỗ con trỏ của máy đích. Mỗi lần chữ thay đổi thì so với phần đã
   gửi, xóa chỗ khác rồi gõ lại. done là phần đã xong, word là các phím của từ đang gõ. */
export function createTypist({ text, back, viet }) {
  let sent = '', done = '', word = '';
  const now = () => done + (viet() ? telex(word) : word);
  function sync() {
    const v = now(), a = letters(sent), b = letters(v);
    let i = 0;
    while (i < a.length && i < b.length && a[i] === b[i]) i++;
    sent = v;
    if (a.length > i) back(a.length - i);
    if (b.length > i) text(b.slice(i).join(''));
  }
  function endWord() {
    done = now();
    word = '';
    if (done.length > 2000) { done = letters(done).slice(-200).join(''); sent = done; }
  }
  return {
    now,
    endWord,
    reset() { sent = done = word = ''; },
    type(c) {
      if (/^[a-z]$/i.test(c)) word += c;
      else { endWord(); done += c; }
      sync();
    },
    // Hai dấu cách liền nhau sau một chữ thành dấu chấm, như iPhone. Trả về true nếu đã đổi.
    space(twice) {
      endWord();
      const dot = twice && /[\p{L}\p{N}] $/u.test(done);
      done = dot ? done.slice(0, -1) + '. ' : done + ' ';
      sync();
      return dot;
    },
    // Trả về false khi không còn chữ nào của trang ở trước con trỏ.
    erase() {
      if (!now()) return false;
      done = letters(now()).slice(0, -1).join('');
      // Đưa từ còn lại về các phím Telex để sửa dấu tiếp được.
      const tail = /\p{L}*$/u.exec(done)[0], raw = viet() ? untelex(tail) : tail;
      word = '';
      if (tail && (viet() ? telex(raw) : raw) === tail) { word = raw; done = done.slice(0, done.length - tail.length); }
      sync();
      return true;
    },
    // Đoạn đọc bằng giọng nói: chèn vào, hoặc thay đoạn old đang đứng ngay trước con trỏ.
    insert(s, old = '') {
      endWord();
      done = done.slice(0, done.length - old.length) + s;
      sync();
    },
    endsWith: (s) => !word && done.endsWith(s),
  };
}
