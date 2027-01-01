/* Nối trang điều khiển với máy đích: hình và thao tác đi qua nhân mới (WebRTC), còn việc đang
   xem khung nào, con trỏ ở đâu, ứng dụng nào che lên thì hỏi phần công cụ (/api/view). */
import { api } from './api.js';
import { initSession } from './session.js';
import { atLockScreen } from './at-lock.js';

const FPS = 60;
// Kênh dữ liệu nhận mỗi tin tối đa 64 KB; đoạn chữ dài hơn đi đường thường.
const LONGEST = 48000;
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

/** Lý do máy đích trả lời, dù là JSON {"error": …} hay chữ thường. */
export function saidIn(text) {
  const s = (text || '').trim();
  try {
    const e = JSON.parse(s).error;
    if (typeof e === 'string') return e;
  } catch {}
  return s;
}
export const said = async (r) => saidIn(await r.text());

/** Đúng màn hình mà /api/view đang nói tới không; khung là [x, y, rộng, cao] theo điểm ảnh. */
export const sameScreen = (d, s) => Boolean(d && s) && d.x === s[0] && d.y === s[1] && (d.pixelWidth || d.width) === s[2] && (d.pixelHeight || d.height) === s[3];

/* session.js dùng chung với trang cho máy tính nên tìm vài nút của trang đó; ở đây chúng chỉ là
   chỗ giữ trạng thái, không hiện ra. */
function standIns() {
  const box = document.createElement('div');
  box.hidden = true;
  box.innerHTML = '<details id="panel" open></details><div id="connection" hidden></div>' +
    ['connectionSub', 'sound', 'reconnect', 'addVirtualButton', 'switchDirection', 'keepDirection', 'dataSaverButton', 'fallbackH264Button'].map((id) => `<button id="${id}"></button>`).join('');
  document.body.append(box);
}

/**
 * touch: điện thoại, máy tính bảng. full(): có mượn cỡ 1920 × 1080 không. quality(): { fast, sound }.
 * onState(kind, text): 'load', 'ok', 'retry', 'lost', 'locked', 'tap'. onRefused(text): máy đích
 * không làm được thao tác vừa gửi. onUpdate(update): tình trạng bản mới trên máy đích.
 */
export function openLink({ touch, full, quality, onState, onRefused, onUpdate }) {
  standIns();
  const video = document.getElementById('screen'), connection = document.getElementById('connection');
  let host = null, display = null, resume = null, updating = false, version = '', tries = 0;
  let busy = null, stale = true, size = null, away = 0, turn = 0, posting = null;
  let failed = false, atLock = null, direct = null, directUntil = 0;
  const sent = []; // vài loạt thao tác vừa gửi, để gửi lại đường khác nếu bị từ chối

  const overlay = {
    get hostUpdating() { return updating; },
    completedUpdateVersion: null,
    clearCompletedUpdateVersion() {},
    resetHud() {},
    clearSlowConnect() {},
    startSlowConnectDiag() {},
    clearPlaybackResume() { const had = Boolean(resume); resume = null; return had; },
    showPlaybackResume(go) { resume = go; connection.hidden = false; onState('tap'); },
    showConnection(title, final) {
      connection.hidden = false;
      stale = true;
      failed ||= final || tries > 0;
      if (final) onState('lost', title);
      else if (tries++) onState('retry', '');
      else onState('load');
    },
    showAuth() { connection.hidden = false; onState('lost', 'Hãy mở HRemote bằng địa chỉ Tailscale của máy đích.'); },
    showLocked() {
      connection.hidden = false; stale = true; onState('locked');
      // Có phần Mở khóa thì màn hình khóa cũng xem được; chỉ hụt lúc máy đang chuyển màn.
      const mine = turn;
      if (host?.remoteUnlock) setTimeout(() => { if (mine === turn && !document.hidden) start(); }, 1500);
    },
    receiveHostUpdate: sawUpdate,
  };
  const session = initSession({
    touchViewer: touch,
    getHost: () => host,
    getDisplay: () => display,
    getPrefs: () => ({ codec: 'auto', fps: FPS, audio: quality().sound, dataSaver: quality().fast }),
    getOfferFps: () => FPS,
    refreshSound() {},
    scheduleHide() {},
    onFirstFrame: shown,
    onDisplayChange: (mine) => async () => { if (session.current === mine) await refresh().catch(() => {}); },
    onSessionReady: () => { checkVersion(); },
    onHostText: (text) => { if (text.startsWith('hr-error:')) onRefused(text.slice(9)); },
    getInput: () => ({ releaseAll() {} }),
    getTransfer: () => ({ handleRemoteMessage() {}, showToast() {}, resetSession() {} }),
    overlay,
  });
  function shown() {
    tries = 0;
    connection.hidden = true;
    onState('ok');
    if (failed) { failed = false; one(lend).catch(() => {}); }
  }

  /* ---- màn hình đang xem ---- */
  const choose = (s) => host.displays.find((d) => sameScreen(d, s));
  // Xếp các lần đổi màn hình thành hàng, để lần sau thấy kết quả của lần trước.
  function one(run) {
    const mine = (busy || Promise.resolve()).catch(() => {}).then(run);
    busy = mine;
    mine.catch(() => {}).then(() => { if (busy === mine) busy = null; });
    return mine;
  }
  async function status() {
    host = await api('/api/status');
    version ||= host.update?.current || '';
    sawUpdate(host.update);
    return host;
  }
  /* Máy đích tự trả về cỡ cũ khi không còn ai điều khiển. Vẫn báo khi đã đúng cỡ, vì có thể nó
     sắp trả về cỡ cũ của lần điều khiển trước. Lần nối trước hỏng thì chờ có hình đã, kẻo mỗi lần
     thử lại màn hình máy đích lại nháy một cái. */
  async function lend() {
    if (failed || !full() || !display || display.isVirtual) return;
    const want = size || { w: 1920, h: 1080 }, path = '/api/displays/' + encodeURIComponent(display.id);
    const now = { w: display.pixelWidth || display.width, h: display.pixelHeight || display.height };
    try {
      if (now.w !== want.w || now.h !== want.h) {
        const modes = await api(path + '/modes');
        if (!Array.isArray(modes) || !modes.some((m) => m.width === want.w && m.height === want.h)) return;
      }
      await mode(want);
    } catch {}
  }
  async function mode({ w, h }) {
    const was = session.current?.id, next = await api('/api/displays/' + encodeURIComponent(display.id) + '/mode', 'POST', { width: w, height: h, hiDPI: false, ...(was && { sessionID: was }) });
    const old = display.id;
    display = { ...display, ...next };
    host.displays = host.displays.map((d) => (d.id === old ? display : d));
    if (next.reconnectRequired && session.current?.id === was) session.connect();
  }
  // Chuyển luồng đang chạy sang màn khác; không được thì nối lại từ đầu.
  async function show(next) {
    display = next;
    const now = session.current;
    if (now?.id && now.pc.connectionState === 'connected') {
      try {
        await api('/api/sessions/' + encodeURIComponent(now.id) + '/display', 'POST', { displayId: next.id, ...stream(), showCursor: false });
        now.sendRaw('request-keyframe');
        return;
      } catch {}
    }
    session.stopSession();
    await session.connect();
  }
  const stream = () => ({ fps: FPS, ...(host?.supportsQualityMode ? { dataSaver: quality().fast } : { updateBitrate: true, maxBitrateMbps: quality().fast ? 3 : null }) });

  /** Máy đích vừa đổi cỡ hoặc cắm, rút màn hình. */
  function refresh() {
    return one(async () => {
      await status();
      const same = host.displays.find((d) => d.id === display?.id), next = same || host.displays.find((d) => d.primary) || host.displays[0];
      if (!next) { session.stopSession(); overlay.showConnection('Máy đích không có màn hình nào đang bật.', true); return; }
      if (same && sameScreen(same, [display.x, display.y, display.pixelWidth, display.pixelHeight])) { display = same; return; }
      await show(next);
    });
  }
  /** Xem đúng màn hình mà trang đang hiện (s). */
  let followed = 0;
  function follow(s) {
    if (!s || !host || busy || updating || sameScreen(display, s) || performance.now() - followed < 1000) return;
    followed = performance.now();
    one(async () => {
      if (!choose(s)) await status();
      const next = choose(s);
      if (!next) return;
      const other = next.id !== display?.id;
      if (other || session.current?.pc.connectionState !== 'connected') await show(next); else display = next;
      if (other || stale) { stale = false; await lend(); }
    }).catch(() => {});
  }

  /** Nối từ đầu: lần mở trang, bấm Thử lại, hoặc quay lại sau khi rời đi. */
  function start() {
    const mine = ++turn;
    tries = 0;
    updating = false;
    onState('load');
    return one(async () => {
      try {
        await status();
        if (mine !== turn) return;
        const next = host.displays.find((d) => d.id === display?.id) || host.displays.find((d) => d.primary) || host.displays[0];
        if (!next) throw new Error('Máy đích không có màn hình nào đang bật.');
        display = next;
        stale = false;
        await lend();
        if (mine === turn) await session.connect();
      } catch (e) {
        if (mine !== turn) return;
        stale = true;
        onState('lost', e.status || e.detail ? '' : e.message);
        setTimeout(() => { if (mine === turn && !document.hidden) start(); }, 2500);
      }
    });
  }

  /* ---- bản mới trên máy đích ---- */
  function sawUpdate(u) {
    if (!u) return;
    onUpdate(u);
    if (u.current && version && u.current !== version) { location.reload(); return; } // máy đích vừa cập nhật, trang này đã cũ
    if (u.state === 'installing' && !updating) { updating = true; waitForUpdate(); }
  }
  async function waitForUpdate() {
    for (const end = Date.now() + 180e3; updating && Date.now() < end;) {
      await wait(1000);
      try {
        const s = await api('/api/status');
        if (s.update && s.update.state !== 'installing') { updating = false; sawUpdate(s.update); break; }
      } catch {}
    }
    updating = false;
    if (session.current?.pc.connectionState !== 'connected') start();
  }
  const checkVersion = () => { if (stale) status().catch(() => {}); };

  /* ---- rời trang: máy đích về cỡ cũ ngay, chứ không chờ hết hạn kết nối ---- */
  let leaving = 0;
  const leave = () => {
    if (!document.hidden || !session.current) return;
    away = 1;
    ++turn;
    session.stopSession();
    session.setSuppressAutoReconnect(true); // quay lại thì start lo việc nối
  };
  if (touch) document.addEventListener('visibilitychange', () => {
    clearTimeout(leaving);
    if (document.hidden) leaving = setTimeout(leave, link.stay());
    else if (away) { away = 0; start(); }
    else if (display && session.current?.pc.connectionState !== 'connected') { stale = false; one(lend).catch(() => {}); }
  });
  window.addEventListener('pagehide', () => { away = 1; ++turn; session.retireOnPageHide(); });
  window.addEventListener('pageshow', (e) => { if (e.persisted && away) { away = 0; start(); } });

  const toCore = () => atLockScreen((e) => Boolean(session.current?.sendInput?.(e)));
  // Vị trí trong khung đang xem (cửa sổ ứng dụng) đổi thành vị trí trên cả màn hình.
  function whole({ area, events }) {
    const at = (area || '').split(',').map(Number), s = link.screen;
    if (at.length !== 4 || !s || !at.every(Number.isFinite)) return events;
    return events.map((e) => (Number.isFinite(e.x) ? { ...e, x: (at[0] + e.x * at[2] - s[0]) / s[2], y: (at[1] + e.y * at[3] - s[1]) / s[3] } : e));
  }
  const link = {
    stay: () => 1000, // ms trang được che đi mà vẫn giữ kết nối
    start,
    follow,
    get ready() { return session.current?.pc.connectionState === 'connected' && connection.hidden; },
    get version() { return version; },
    /** Máy đích có phần Mở khóa: màn hình khóa vẫn xem và gõ được. */
    get unlocks() { return Boolean(host?.remoteUnlock); },
    get screen() { return display && [display.x || 0, display.y || 0, display.pixelWidth || display.width, display.pixelHeight || display.height]; },
    /** Đang ở màn hình khóa: thao tác đi thẳng vào nhân, vì phần công cụ không với tới màn hình đó. */
    lockScreen(on) {
      atLock?.release();
      atLock = on ? toCore() : null;
    },
    /** Người dùng chạm vào lời mời khi trình duyệt không cho tự phát hình. */
    tap() { const go = resume; resume = null; if (go) { onState('load'); go(); } else start(); },
    /** Gửi một loạt thao tác, đúng thứ tự. Kênh đang nối lại, hoặc đoạn chữ quá dài, thì đi đường thường. */
    send(body) {
      if (atLock) return atLock(body.events) ? Promise.resolve() : Promise.reject(new Error('Thao tác chưa tới máy đích. Hãy thử lại.'));
      const now = performance.now();
      if (now < directUntil) { if (direct(whole(body))) return Promise.resolve(); directUntil = 0; }
      while (sent.length && now - sent[0].at > 1500) sent.shift();
      const text = JSON.stringify(body), short = text.length < LONGEST / 3 || new TextEncoder().encode(text).length < LONGEST;
      if (short && !posting && session.current?.sendRaw('hr:' + text)) { sent.push({ at: now, body }); return Promise.resolve(); }
      const mine = (posting || Promise.resolve()).catch(() => {}).then(async () => {
        const r = await fetch('/api/input', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: text, signal: AbortSignal.timeout(10000) })
          .catch(() => { throw new Error('Thao tác chưa tới máy đích. Hãy thử lại.'); });
        if (!r.ok) throw new Error(await said(r));
      });
      posting = mine;
      mine.catch(() => {}).then(() => { if (posting === mine) posting = null; });
      return mine;
    },
    /** Phần công cụ không chạy nên thao tác vừa gửi chưa tới nơi: gửi lại qua nhân. Cửa sổ
        quyền quản trị thì chỉ nhân chạy như dịch vụ (máy có phần Mở khóa từ xa) bấm được. */
    retry(why) {
      if (!(/quyền quản trị/.test(why) && link.unlocks) && !/^Phần công cụ/.test(why)) return false;
      if (performance.now() < directUntil) return true;
      const again = sent.splice(0);
      direct = toCore();
      directUntil = performance.now() + 5000;
      // Chỉ gửi lại từ lần chạm gần nhất; những lần trước có thể đã tới nơi.
      const from = again.findLastIndex(({ body }) => body.events.some((e) => e.t === 'down' || e.t === 'press' || e.t === 'text' || e.t === 'keydown'));
      for (const { body } of again.slice(Math.max(0, from))) direct(whole(body));
      return true;
    },
    /** Đổi độ nét của luồng đang chạy. */
    async tune() {
      const now = session.current;
      if (!now?.id) return;
      try { await api('/api/sessions/' + encodeURIComponent(now.id) + '/stream', 'POST', stream()); } catch { session.connect(); }
    },
    /** Bật, tắt tiếng. Luồng đang chạy không có tiếng thì phải nối lại. */
    sound() {
      const now = session.current;
      if (now && quality().sound && !now.audio) session.connect(); else now?.applyAudio?.();
    },
    /** Đổi cỡ màn hình cho riêng lần điều khiển này; xong thì máy đích tự về cỡ gốc. */
    resize(m) { size = m; return one(() => mode(m)); },
    /** Người dùng vừa bật mượn cỡ: về 1920 × 1080 ngay. */
    lend() { size = null; return one(lend); },
    /** Trả máy đích về cỡ gốc của nó. */
    giveBack() { size = null; return one(async () => { await api('/api/displays/' + encodeURIComponent(display.id) + '/mode', 'POST', { restore: true }).catch(() => {}); }); },
    async install() {
      const r = await api('/api/update/install', 'POST');
      sawUpdate(r.update);
      return r;
    },
    status,
    /** Số đo cho mục Đo độ mượt: ms một vòng đi về. */
    async trip() {
      try {
        for (const s of (await session.current.pc.getStats()).values()) if (s.type === 'candidate-pair' && s.nominated && s.currentRoundTripTime) return s.currentRoundTripTime * 1000;
      } catch {}
      return 0;
    },
  };
  return link;
}
