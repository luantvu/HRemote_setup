/* Hai worker dùng chung tệp này: "mắt" tìm tờ giấy trong hình, "tay" nắn và làm sạch trang.
   Tách đôi để vẫn nhận diện được trang sau khi trang trước còn đang xử lý. */
import * as S from './core.mjs';

const version = new URL(self.location.href).search;
const file = name => fetch('./' + name + version).then(r => { if (!r.ok) throw new Error('Không tải được ' + name); return r.arrayBuffer(); });

let nets = null;
function wake() {
  return nets ||= (async () => {
    const [ort, wasm, weights, page] = await Promise.all([import('./ort.mjs' + version), file('corner.wasm'), file('corner.bin'), file('page.onnx')]);
    ort.env.wasm.numThreads = 1; ort.env.wasm.wasmPaths = { wasm: new URL('./ort.wasm' + version, self.location.href).href };
    const [side, s] = await Promise.all([S.loadNet(wasm, weights), ort.InferenceSession.create(page, { executionProviders: ['wasm'], graphOptimizationLevel: 'all' })]);
    const heat = async rgba => S.fromHeat((await s.run({ img: new ort.Tensor('float32', S.toInput(rgba), [1, 3, S.HEAT, S.HEAT]) })).heatmap.data);
    return { side, heat };
  })().catch(e => { nets = null; throw e; });
}

const canvases = {};
function sheet(name, w, h) {
  const c = canvases[name] ||= new OffscreenCanvas(w, h);
  if (c.width !== w || c.height !== h) { c.width = w; c.height = h; }
  const x = c.getContext('2d', { willReadFrequently: true });
  x.imageSmoothingEnabled = true; x.imageSmoothingQuality = 'high';
  return [c, x];
}
// Thu hình về cạnh dài most rồi cho các mạng cắt phần cần xem từ đó.
function look(src, most) {
  const k = Math.min(1, most / Math.max(src.width, src.height)), w = Math.round(src.width * k), h = Math.round(src.height * k);
  const [c, x] = sheet('look' + most, w, h); x.drawImage(src, 0, 0, w, h);
  const view = (W, H, a, pad = 0) => {
    const [, y] = sheet('net' + W, W, H);
    y.fillStyle = '#5a5a5a'; y.fillRect(0, 0, W, H);
    if (a) y.drawImage(c, a.x, a.y, a.w, a.h, 0, 0, W, H); else y.drawImage(c, 0, 0, w, h, pad, pad, W - 2 * pad, H - 2 * pad);
    return y.getImageData(0, 0, W, H).data;
  };
  return { w, h, k, view, pixels: () => ({ data: x.getImageData(0, 0, w, h).data, w, h }) };
}
const reach = q => Math.max(4, Math.round(.012 * Math.max(S.dist(q, 0, 2), S.dist(q, 1, 3))));

/* Vài con số nhỏ tả nội dung trong khung giấy, để biết người dùng đã lật sang trang
   khác dù giấy vẫn nằm đúng chỗ cũ. */
function mark(img, q) {
  const n = 20, o = new Float32Array(n * n), P = S.project(q); let sum = 0;
  for (let j = 0; j < n; j++) for (let i = 0; i < n; i++) {
    let s = 0;
    for (let k = 0; k < 9; k++) {
      const u = (i + .2 + (k % 3) * .3) / n, v = (j + .2 + ((k / 3) | 0) * .3) / n, d = P[6] * u + P[7] * v + 1;
      const x = Math.max(0, Math.min(img.w - 1, (P[0] * u + P[1] * v + P[2]) / d | 0)), y = Math.max(0, Math.min(img.h - 1, (P[3] * u + P[4] * v + P[5]) / d | 0));
      s += img.data[(y * img.w + x) * 4 + 1];
    }
    o[j * n + i] = s / 9; sum += s / 9;
  }
  const mean = sum / o.length || 1;
  return o.map(v => v / mean);
}

let half = false; // luân phiên hình thường và hình có lề khi giấy sát mép
const jobs = {
  async wake() { await wake(); return {}; },
  async look({ frame }) {
    const n = await wake(), v = look(frame, 720); frame.close();
    const r = await S.find(n, v.view, v, false, half);
    if (!r) { half = !half; return { quad: null }; }
    if (r.score < .6) half = !half;
    const img = v.pixels(), f = S.refine(img, r.quad, reach(r.quad)), q = f.quad;
    return { quad: q.map((p, i) => p / (i % 2 ? v.h : v.w)), score: r.score, agree: r.agree, held: f.held, share: S.area(q) / (v.w * v.h), mark: mark(img, q) };
  },
  // Tìm kỹ trên ảnh đã chụp. hint là góc theo tỉ lệ, dùng khi không tìm lại được.
  async find({ blob, hint }) {
    const n = await wake(), src = await open(blob), W = src.width, H = src.height;
    const v = look(src, 960), r = await S.find(n, v.view, v, true);
    let q = r && r.quad.map(p => p / v.k), sure = !!r && r.agree;
    if (!r || r.score < .35) { q = hint ? hint.map((p, i) => p * (i % 2 ? H : W)) : null; sure = false; }
    if (!q) { src.close(); return { quad: null, w: W, h: H }; }
    const fine = look(src, 2000), k = fine.k, img = fine.pixels(); src.close(); fold('look2000');
    let p = q.map(x => x * k); p = S.refine(img, p, reach(p)).quad;
    const t = S.trace(img, p);
    return { quad: t.quad.map(x => x / k), bend: t.bend && t.bend.map(c => c.map(x => x / k)), sure, w: W, h: H };
  },
  // Bản của trang chỉ để bộ đọc chữ xem.
  async plain({ blob }) {
    const src = await open(blob), W = src.width, H = src.height, [c, x] = sheet('plain', W, H);
    x.drawImage(src, 0, 0); src.close();
    const d = x.getImageData(0, 0, W, H); S.unrule({ data: d.data, w: W, h: H }); x.putImageData(d, 0, 0);
    const out = await c.convertToBlob({ type: 'image/jpeg', quality: .92 }); fold('plain');
    return { blob: out };
  },
  async make({ blob, quad, bend, mode, turn, snug }) {
    const src = await open(blob), W = src.width, H = src.height, [, x] = sheet('make', W, H);
    x.drawImage(src, 0, 0); src.close();
    // Góc do máy tìm thì thu vào 0,3% để không dính viền bàn; góc người dùng đặt thì giữ đúng chỗ.
    const all = quad && (snug ? S.inset(quad, .003) : quad);
    const from = { data: x.getImageData(0, 0, W, H).data, w: W, h: H }; fold('make');
    const size = quad ? S.plan(all, W, H) : { w: W, h: H, paper: '' };
    // Đầu ra ít nhất 300 dpi với A4: kéo đậm chữ ở cỡ lớn thì mép chữ mịn, không răng cưa.
    const zoom = quad && mode !== 'photo' ? Math.max(1, Math.min(1.7, 3508 / Math.max(size.w, size.h))) : 1; size.w = Math.round(size.w * zoom); size.h = Math.round(size.h * zoom);
    let warp = null;
    if (quad && mode !== 'photo') { const k = Math.min(1, 1400 / Math.max(size.w, size.h)); warp = S.level(S.flatten(from, all, bend, Math.round(size.w * k), Math.round(size.h * k))); }
    let page = quad ? S.flatten(from, all, bend, size.w, size.h, warp) : from;
    from.data = null;
    page = S.turn(S.clean(page, mode, zoom, size.paper === 'Thẻ'), turn || 0);
    const [c, y] = sheet('page', page.w, page.h);
    y.putImageData(new ImageData(page.data, page.w, page.h), 0, 0);
    const jpeg = await c.convertToBlob({ type: 'image/jpeg', quality: .92 });
    const s = Math.min(1, 240 / Math.max(page.w, page.h)), [t, z] = sheet('thumb', Math.max(1, Math.round(page.w * s)), Math.max(1, Math.round(page.h * s)));
    z.drawImage(c, 0, 0, t.width, t.height);
    const thumb = await t.convertToBlob({ type: 'image/jpeg', quality: .8 });
    fold('page');
    return { jpeg, thumb, w: page.w, h: page.h, paper: size.paper };
  },
};
// iPhone giữ rất chặt bộ nhớ dành cho canvas: dùng xong hình lớn thì thu về 1 x 1.
function fold(name) { const c = canvases[name]; if (c) { c.width = c.height = 1; delete canvases[name]; } }
const MOST = 16e6; // iPhone không cho canvas lớn hơn khoảng 16,7 triệu điểm
async function open(blob) {
  const b = await createImageBitmap(blob); if (b.width * b.height <= MOST) return b;
  const k = Math.sqrt(MOST / (b.width * b.height)), w = Math.floor(b.width * k), h = Math.floor(b.height * k); b.close();
  return createImageBitmap(blob, { resizeWidth: w, resizeHeight: h, resizeQuality: 'high' });
}

let line = Promise.resolve();
self.onmessage = ({ data }) => {
  line = line.then(async () => {
    try { self.postMessage({ id: data.id, ...await jobs[data.job](data) }); }
    catch (e) { self.postMessage({ id: data.id, error: e?.message || String(e) }); }
  });
};
