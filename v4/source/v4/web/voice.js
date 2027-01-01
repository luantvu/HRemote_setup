// Nhập bằng giọng nói: ghi âm ở đây, máy đích gửi sang Google rồi trả chữ về. Chữ được gõ như
// gõ phím nên xóa lùi được; sửa bằng lời thì chỉ gõ lại từ chỗ khác đi.
import { api, readStorage, writeStorage } from './api.js';

const LONGEST = 5 * 60; // giây
const KEPT = 'Đoạn vừa đọc chưa gửi xong. Bấm Thử lại để gõ nó vào chỗ con trỏ đang đứng.';

/* Mỗi trình duyệt ghi một kiểu tệp; đổi hết về WAV 16 kHz một kênh, kiểu Google chắc chắn đọc
   được. Không giải mã được thì gửi nguyên tệp. */
async function toWav(raw) {
  let sound, all;
  try {
    sound = new (window.AudioContext || window.webkitAudioContext)();
    all = await sound.decodeAudioData(await raw.arrayBuffer());
  } catch {
    return { file: new Blob([raw], { type: /webm/.test(raw.type) ? 'audio/webm' : 'audio/m4a' }), loud: true };
  } finally { sound?.close().catch(() => {}); }
  const rate = 16000, room = new OfflineAudioContext(1, Math.max(1, Math.ceil(all.duration * rate)), rate), from = room.createBufferSource();
  from.buffer = all;
  from.connect(room.destination);
  from.start();
  const pcm = (await room.startRendering()).getChannelData(0), out = new DataView(new ArrayBuffer(44 + pcm.length * 2));
  const put = (at, s) => [...s].forEach((c, i) => out.setUint8(at + i, c.charCodeAt(0)));
  put(0, 'RIFF'); out.setUint32(4, 36 + pcm.length * 2, true); put(8, 'WAVEfmt '); out.setUint32(16, 16, true);
  out.setUint16(20, 1, true); out.setUint16(22, 1, true); out.setUint32(24, rate, true); out.setUint32(28, rate * 2, true);
  out.setUint16(32, 2, true); out.setUint16(34, 16, true); put(36, 'data'); out.setUint32(40, pcm.length * 2, true);
  let peak = 0;
  for (let i = 0; i < pcm.length; i++) {
    const v = Math.max(-1, Math.min(1, pcm[i]));
    peak = Math.max(peak, Math.abs(v));
    out.setInt16(44 + i * 2, v * 32767, true);
  }
  return { file: new Blob([out], { type: 'audio/wav' }), loud: peak > 0.004 };
}

export function installVoice({ kb, typist, showToast, openPanel, closePanel, dropMods, show, leave, active, enter }) {
  // step: '' chưa làm gì, ask đang mở micro, rec đang ghi, work chờ Google, done đã gõ, fail chưa được.
  const talk = { step: '', edit: false, text: '', why: '', clip: null, turn: 0, rec: null, ask: null };
  let ready = readStorage('localStorage', 'hremote4.voice') === '1';
  const canEdit = () => Boolean(talk.text) && typist.endsWith(talk.text);
  function setTalk(step, why = '') { talk.step = step; talk.why = why; if (active()) draw(); }

  function draw() {
    const box = document.createElement('div'), say = document.createElement('div'), acts = document.createElement('div');
    box.id = 'okVoice'; say.className = 'say'; acts.className = 'acts';
    const line = (tag, text) => { const x = document.createElement(tag); x.textContent = text; say.append(x); return x; };
    const act = (label, run, cls = '') => { const b = document.createElement('button'); b.type = 'button'; b.textContent = label; b.className = cls; b.onclick = run; acts.append(b); };
    if (talk.step === 'ask') { line('h3', 'Đang mở micro'); act('Hủy', drop); }
    if (talk.step === 'rec') {
      const clock = line('h3', ''), wave = document.createElement('canvas');
      say.append(wave);
      line('p', talk.edit ? 'Nói cần sửa gì, ví dụ: đổi thứ hai thành thứ ba' : 'Cứ nói tự nhiên, nói nhầm thì đính chính luôn');
      act('Hủy', drop); act('Xong', () => talk.rec?.finish(), 'primary');
      talk.rec.show(clock, wave);
    }
    if (talk.step === 'work') { line('h3', talk.edit ? 'Đang sửa câu' : 'Đang nhận chữ'); say.append(document.createElement('progress')); act('Hủy', drop); }
    if (talk.step === 'done') {
      say.classList.add('text'); line('p', talk.text || 'Đã xóa đoạn vừa đọc.');
      act('ABC', leave);
      if (talk.text) { act('Bỏ', undo); act('Sửa câu', () => listen(true)); }
      act('Nói tiếp', () => listen(false), 'primary');
      act('Enter', () => { enter(); talk.text = ''; leave(); });
    }
    if (talk.step === 'fail') {
      say.setAttribute('role', 'alert'); line('p', talk.why);
      act('ABC', leave);
      if (talk.clip) { act('Bỏ', drop); act('Thử lại', send, 'primary'); } else act('Đọc lại', () => listen(talk.edit), 'primary');
    }
    box.append(say, acts);
    kb.replaceChildren(box);
    if (say.classList.contains('text')) say.scrollTop = say.scrollHeight;
  }
  function drop() {
    talk.turn++; talk.clip = null; talk.rec?.close(); talk.ask?.abort(); talk.rec = talk.ask = null;
    if (canEdit()) setTalk('done'); else { talk.step = ''; leave(); }
  }
  // Rời khung giữa chừng: giữ đoạn đã đọc, lần sau mở lại còn gửi được.
  function leaveView() {
    if (talk.step === 'ask') { talk.turn++; talk.step = ''; }
    if (talk.step === 'rec') { talk.step = 'fail'; talk.why = KEPT; talk.rec.finish(); }
    if (talk.step === 'work') { talk.turn++; talk.ask?.abort(); talk.step = 'fail'; talk.why = KEPT; }
  }
  function open() {
    if (active() && talk.step && talk.step !== 'done') return;
    if (talk.step === 'fail' && talk.clip) { show(); return; }
    listen(false);
  }
  async function listen(edit) {
    if (!ready) { // cài khóa ở thiết bị khác thì ở đây cũng dùng được
      try { setReady((await api('/api/voice')).ready); } catch (e) { showToast(e.message, 4000); return; }
      if (!ready) { settings(); return; }
    }
    if (edit && !canEdit()) { showToast('Đoạn vừa đọc không còn ngay trước con trỏ nên không sửa bằng lời được.', 4000); return; }
    if (!edit && !canEdit()) talk.text = '';
    const turn = ++talk.turn;
    talk.edit = edit; talk.clip = null; talk.step = 'ask';
    show();
    let stream, sound;
    try {
      if (!navigator.mediaDevices?.getUserMedia || !window.MediaRecorder) throw new Error('Trình duyệt này không ghi âm được.');
      sound = new (window.AudioContext || window.webkitAudioContext)();
      stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true } });
      if (turn !== talk.turn) throw new Error();
      talk.rec = record(stream, sound, turn);
    } catch (e) {
      stream?.getTracks().forEach((t) => t.stop());
      sound?.close().catch(() => {});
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
    meter.fftSize = 1024;
    sound.createMediaStreamSource(stream).connect(meter);
    sound.resume().catch(() => {});
    let clock, canvas, raf = 0, at = 0, closed = false;
    const finish = () => { if (mic.state !== 'inactive') mic.stop(); };
    const limit = setTimeout(finish, LONGEST * 1000);
    const close = () => {
      if (closed) return;
      closed = true;
      cancelAnimationFrame(raf); clearTimeout(limit); finish();
      stream.getTracks().forEach((t) => t.stop());
      sound.close().catch(() => {});
    };
    mic.ondataavailable = (e) => { if (e.data.size) parts.push(e.data); };
    mic.onstop = () => {
      close();
      if (turn !== talk.turn) return;
      talk.rec = null;
      talk.clip = parts.length ? { raw: new Blob(parts, { type: mic.mimeType }) } : null;
      if (talk.step === 'rec') send(); else if (active()) draw();
    };
    stream.getTracks()[0].onended = finish; // cuộc gọi đến hoặc iPhone lấy lại micro
    const tick = (now) => {
      raf = requestAnimationFrame(tick);
      if (now - at < 60) return;
      at = now;
      meter.getFloatTimeDomainData(wave);
      bars.push(Math.min(1, Math.sqrt(wave.reduce((sum, v) => sum + v * v, 0) / wave.length) * 7));
      const secs = Math.floor((now - from) / 1000), left = LONGEST - secs;
      clock.textContent = left <= 30 ? `Còn ${Math.max(0, left)} giây` : `${talk.edit ? 'Đang nghe lời sửa' : 'Đang nghe'} ${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, '0')}`;
      const k = devicePixelRatio, w = canvas.clientWidth, h = canvas.clientHeight, c = canvas.getContext('2d');
      if (canvas.width !== Math.round(w * k)) { canvas.width = Math.round(w * k); canvas.height = Math.round(h * k); }
      c.setTransform(k, 0, 0, k, 0, 0); c.clearRect(0, 0, w, h); c.fillStyle = '#60a5fa';
      const n = Math.floor(w / 6);
      if (bars.length > n) bars.splice(0, bars.length - n);
      bars.forEach((v, i) => { const tall = Math.max(3, v * h); c.fillRect(w - (bars.length - i) * 6, (h - tall) / 2, 3, tall); });
    };
    mic.start();
    return { finish, close, show(a, b) { clock = a; canvas = b; cancelAnimationFrame(raf); raf = requestAnimationFrame(tick); } };
  }
  async function send() {
    if (talk.edit && !canEdit()) { talk.clip = null; talk.edit = false; setTalk('fail', 'Con trỏ đã rời đoạn vừa đọc nên không sửa bằng lời được nữa.'); return; }
    const turn = ++talk.turn, edit = talk.edit, old = talk.text;
    setTalk('work');
    try {
      talk.clip.wav ||= await toWav(talk.clip.raw);
      if (turn !== talk.turn) return;
      // Im lặng mà gửi đi thì máy nhận diện có thể tự bịa ra chữ.
      if (!talk.clip.wav.loud) { talk.clip = null; setTalk('fail', 'Không nghe thấy tiếng nói. Hãy kiểm tra micro rồi đọc lại.'); return; }
      const body = new FormData(), stop = talk.ask = new AbortController(), late = setTimeout(() => stop.abort(), 130000);
      body.append('audio', talk.clip.wav.file, 'voice');
      if (edit) body.append('source', old);
      let r;
      try { r = await fetch('/api/voice', { method: 'POST', body, signal: stop.signal }); } finally { clearTimeout(late); }
      const got = await r.json().catch(() => ({}));
      if (!r.ok) throw new Error(got.error || 'Đoạn đọc chưa tới máy đích. Hãy thử lại.');
      if (turn !== talk.turn) return;
      if (edit && !canEdit()) throw new Error('Con trỏ đã rời đoạn vừa đọc nên chưa sửa được.');
      talk.clip = null;
      type(got.text, edit);
      setTalk('done');
    } catch (e) {
      if (turn === talk.turn) setTalk('fail', e.name === 'Error' && e.message ? e.message : 'Đoạn đọc chưa tới máy đích. Hãy thử lại.');
    }
  }
  function type(text, edit) {
    dropMods();
    if (edit) { typist.insert(text, talk.text); talk.text = text; return; }
    const before = typist.now(), joined = canEdit(), gap = before && !/\s$/.test(before) ? ' ' : '';
    typist.insert(gap + text);
    talk.text = joined ? talk.text + gap + text : text;
  }
  function undo() {
    if (!canEdit()) { showToast('Đoạn vừa đọc không còn ngay trước con trỏ. Hãy dùng Hoàn tác.', 4000); return; }
    type('', true);
    leave();
  }
  document.addEventListener('visibilitychange', () => { if (document.hidden) leaveView(); else if (active()) draw(); });

  function setReady(on) { ready = Boolean(on); writeStorage('localStorage', 'hremote4.voice', on ? '1' : '0'); }
  async function settings() {
    const f = document.createElement('form');
    f.className = 'toolForm';
    f.innerHTML = `<label>Khóa Google AI<input name="key" type="password" autocomplete="off" spellcheck="false" placeholder="Đang hỏi máy đích"></label>
      <label>Từ hay dùng, cách nhau bằng dấu phẩy<textarea name="words" rows="3"></textarea></label>
      <p class="authError" role="alert" hidden></p>
      <div class="toolEnd"><button type="button" class="danger" data-forget hidden>Gỡ khóa</button><button class="primary" disabled>Lưu</button></div>`;
    const key = f.elements.key, words = f.elements.words, err = f.querySelector('.authError'), forget = f.querySelector('[data-forget]'), save = f.querySelector('.primary');
    const fail = (m) => { err.textContent = m; err.hidden = !m; };
    const put = async (body, said) => {
      fail(''); save.disabled = forget.disabled = true;
      try { setReady((await api('/api/voice/setup', 'POST', body)).ready); closePanel(); showToast(said, 3000); } catch (e) { fail(e.message); }
      save.disabled = forget.disabled = false;
    };
    forget.onclick = () => put({ forget: true }, 'Đã gỡ khóa Google');
    f.onsubmit = (e) => {
      e.preventDefault();
      if (!key.value.trim() && !ready) { fail('Hãy dán khóa Google.'); return; }
      put({ key: key.value.trim(), words: words.value.split(/[,\n]/) }, key.value.trim() ? 'Đã lưu khóa. Bấm micro trên bàn phím để đọc.' : 'Đã lưu');
    };
    openPanel('Nhập bằng giọng nói', f);
    try {
      const v = await api('/api/voice');
      setReady(v.ready);
      words.value = (v.words || []).join(', ');
      forget.hidden = !v.ready;
      key.placeholder = v.ready ? 'Đã có khóa, để trống nếu không đổi' : 'Dán khóa vào đây';
      save.disabled = false;
    } catch (e) { fail(e.message); }
  }
  return { open, draw, leaveView, settings };
}
