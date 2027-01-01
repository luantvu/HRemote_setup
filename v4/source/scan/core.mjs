/* Phần tính toán của trang quét giấy: tìm bốn góc, bám đúng mép giấy.
   Không đụng tới trang hay máy ảnh, nên chạy được trong worker và trong bài thử. */

/* ---- hình học ---- Bốn góc luôn theo thứ tự trên trái, trên phải, dưới phải, dưới trái: [x0,y0,...]. */
const dist = (q, i, j) => Math.hypot(q[2 * i] - q[2 * j], q[2 * i + 1] - q[2 * j + 1]);
function area(q) {
  let a = 0;
  for (let i = 0; i < 4; i++) { const j = (i + 1) % 4; a += q[2 * i] * q[2 * j + 1] - q[2 * j] * q[2 * i + 1]; }
  return a / 2;
}
// Bốn góc hợp lý: lồi, đúng chiều, không góc nào quá nhọn hay quá tù.
function sane(q) {
  for (let i = 0; i < 4; i++) {
    const a = (i + 3) % 4, c = (i + 1) % 4;
    const ux = q[2 * a] - q[2 * i], uy = q[2 * a + 1] - q[2 * i + 1], vx = q[2 * c] - q[2 * i], vy = q[2 * c + 1] - q[2 * i + 1];
    const s = (vx * uy - vy * ux) / (Math.hypot(ux, uy) * Math.hypot(vx, vy) || 1);
    if (!(s > .5)) return false; // góc trong khoảng 30 đến 150 độ
  }
  return area(q) > 0;
}

/* ---- mạng nhận diện ---- DocCornerNet LEAN, chạy bằng WebAssembly; xem README. */
const SIDE = 224;
async function loadNet(wasm, weights) {
  const { instance } = await WebAssembly.instantiate(wasm, {});
  const x = instance.exports, at = x.init();
  if (weights.byteLength !== 4 * x.weights_len()) throw new Error('Tệp nhận diện không khớp');
  new Uint8Array(x.memory.buffer, at, weights.byteLength).set(new Uint8Array(weights));
  // rgba là hình 224 x 224; trả về góc theo tỉ lệ 0 đến 1 và độ tin.
  return rgba => {
    new Uint8Array(x.memory.buffer, x.rgba_ptr(), SIDE * SIDE * 4).set(rgba);
    x.run_rgba();
    const o = Float32Array.from(new Float32Array(x.memory.buffer, x.output_ptr(), 9));
    return { quad: [...o.subarray(0, 8)], score: 1 / (1 + Math.exp(-o[8])) };
  };
}
// Khung cắt quanh giấy để hỏi mạng lần hai: giấy lấp gần đầy khung thì góc chính xác hơn.
function around(q, w, h, pad) {
  let x0 = 1e9, y0 = 1e9, x1 = -1e9, y1 = -1e9;
  for (let i = 0; i < 8; i += 2) { x0 = Math.min(x0, q[i]); x1 = Math.max(x1, q[i]); y0 = Math.min(y0, q[i + 1]); y1 = Math.max(y1, q[i + 1]); }
  const px = (x1 - x0) * pad, py = (y1 - y0) * pad;
  x0 = Math.max(0, x0 - px); y0 = Math.max(0, y0 - py);
  return { x: x0, y: y0, w: Math.min(w, x1 + px) - x0, h: Math.min(h, y1 + py) - y0 };
}

/* ---- bám mép giấy ----
   Mạng chỉ cho góc gần đúng. Mỗi cạnh được dò lại: đo độ đổi màu theo phương
   vuông góc ở nhiều chỗ dọc cạnh, rồi chọn đường thẳng đi qua nhiều chỗ đổi màu
   nhất mà không xa cạnh cũ. */
const SPOTS = 48;
function edgeMap(img, ax, ay, bx, by, D) {
  const { data, w, h } = img, L = Math.hypot(bx - ax, by - ay) || 1;
  const tx = (bx - ax) / L, ty = (by - ay) / L, nx = ty, ny = -tx; // pháp tuyến hướng ra ngoài
  const W = 2 * D + 1, R = 3, row = new Float32Array((W + 2 * R) * 3), map = new Float32Array(SPOTS * W);
  for (let i = 0; i < SPOTS; i++) {
    const t = .03 + .94 * i / (SPOTS - 1), cx = ax + (bx - ax) * t, cy = ay + (by - ay) * t;
    for (let k = 0; k < W + 2 * R; k++) {
      const s = k - D - R; let r = 0, g = 0, b = 0, n = 0;
      for (let m = -2; m <= 2; m++) {
        const x = Math.floor(cx + nx * s + tx * m), y = Math.floor(cy + ny * s + ty * m);
        if (x < 0 || y < 0 || x >= w || y >= h) continue;
        const p = (y * w + x) * 4; r += data[p]; g += data[p + 1]; b += data[p + 2]; n++;
      }
      row[k * 3] = n ? r / n : NaN; row[k * 3 + 1] = n ? g / n : NaN; row[k * 3 + 2] = n ? b / n : NaN;
    }
    for (let k = 0; k < W; k++) {
      let d = 0;
      for (let c = 0; c < 3; c++) {
        const at = j => row[(k + R + j) * 3 + c];
        d += Math.abs(at(1) + at(2) + .5 * at(3) - at(-1) - at(-2) - .5 * at(-3)) / 2.5;
      }
      map[i * W + k] = d >= 0 ? d : 0; // ngoài hình thì coi như không có mép
    }
  }
  return { map, W, D, nx, ny };
}
function fitEdge(img, ax, ay, bx, by, D, sigma) {
  const e = edgeMap(img, ax, ay, bx, by, D), { map, W } = e;
  const sat = new Float32Array(map.length);
  for (let i = 0; i < map.length; i++) sat[i] = map[i] / (map[i] + 24);
  let best = -1, ba = 0, bb = 0;
  const prior = new Float32Array(W);
  for (let k = 0; k < W; k++) prior[k] = Math.exp(-((k - D) ** 2) / (2 * sigma * sigma));
  for (let a = 0; a < W; a++) for (let b = 0; b < W; b++) {
    const step = (b - a) / (SPOTS - 1); let s = 0, at = a + .5;
    for (let i = 0; i < SPOTS; i++, at += step) s += sat[i * W + (at | 0)];
    s *= prior[a] * prior[b];
    if (s > best) { best = s; ba = a; bb = b; }
  }
  // Tinh chỉnh dưới một điểm ảnh bằng bình phương tối thiểu có trọng số.
  let a = ba, b = bb, held = 0;
  for (let turn = 0; turn < 3; turn++) {
    let S = 0, X = 0, Y = 0, XX = 0, XY = 0; held = 0;
    const reach = turn ? 2 : 3;
    for (let i = 0; i < SPOTS; i++) {
      const u = i / (SPOTS - 1), mid = a + (b - a) * u, k0 = Math.round(mid); let top = 0, at = -1;
      for (let k = Math.max(1, k0 - reach); k <= Math.min(W - 2, k0 + reach); k++) if (map[i * W + k] > top) { top = map[i * W + k]; at = k; }
      if (at < 0 || top < 10) continue;
      const l = map[i * W + at - 1], r = map[i * W + at + 1], den = l - 2 * top + r;
      const y = at + (den < -1e-6 ? Math.max(-.5, Math.min(.5, .5 * (l - r) / den)) : 0);
      const wt = top / (top + 24) / (1 + (y - mid) ** 2);
      S += wt; X += wt * u; Y += wt * y; XX += wt * u * u; XY += wt * u * y; held++;
    }
    const den = S * XX - X * X;
    if (held < 8 || den < 1e-6) break;
    const m = (S * XY - X * Y) / den, c = (Y - m * X) / S;
    a = c; b = c + m;
  }
  // Các chỗ đo trải từ .03 đến .97, kéo ra tới hai đầu.
  const m = (b - a) / .94, s0 = a - D - .03 * m, s1 = s0 + m;
  return { x0: ax + e.nx * s0, y0: ay + e.ny * s0, x1: bx + e.nx * s1, y1: by + e.ny * s1, held: held / SPOTS };
}
function meet(p, q) {
  const a = p.x1 - p.x0, b = p.y1 - p.y0, c = q.x1 - q.x0, d = q.y1 - q.y0, den = a * d - b * c;
  if (Math.abs(den) < 1e-9) return null;
  const t = ((q.x0 - p.x0) * d - (q.y0 - p.y0) * c) / den;
  return [p.x0 + a * t, p.y0 + b * t];
}
// img: { data, w, h } RGBA. q theo điểm ảnh. reach là tầm dò, tính theo điểm ảnh.
function refine(img, q, reach) {
  const sides = [];
  for (let i = 0; i < 4; i++) { const j = (i + 1) % 4; sides.push(fitEdge(img, q[2 * i], q[2 * i + 1], q[2 * j], q[2 * j + 1], reach, reach * .6)); }
  const out = [];
  for (let i = 0; i < 4; i++) {
    const p = meet(sides[(i + 3) % 4], sides[i]);
    if (!p || Math.hypot(p[0] - q[2 * i], p[1] - q[2 * i + 1]) > reach * 2.5) return { quad: q, held: 0 };
    out.push(...p);
  }
  return sane(out) ? { quad: out, held: Math.min(...sides.map(s => s.held)) } : { quad: q, held: 0 };
}

/* ---- hai mạng ----
   Mạng góc (DocAligner) chính xác nhất nhưng bỏ cuộc khi góc sát mép hình; mạng
   phụ (DocCornerNet) kém chính xác hơn mà vẫn đoán được. Hỏi cả hai rồi chọn. */
const HEAT = 256, GRID = 128;
// Hình 256 x 256 RGBA thành số liệu vào của mạng góc: ba lớp, thứ tự xanh dương, lá, đỏ.
function toInput(rgba) {
  const n = HEAT * HEAT, x = new Float32Array(3 * n);
  for (let i = 0; i < n; i++) { x[i] = rgba[4 * i + 2] / 255; x[n + i] = rgba[4 * i + 1] / 255; x[2 * n + i] = rgba[4 * i] / 255; }
  return x;
}
// Bốn bản đồ nhiệt thành bốn góc theo tỉ lệ 0 đến 1; tin cậy bằng góc yếu nhất.
function fromHeat(heat) {
  const quad = []; let score = 1;
  for (let c = 0; c < 4; c++) {
    const at = c * GRID * GRID; let k = 0;
    for (let i = 1; i < GRID * GRID; i++) if (heat[at + i] > heat[at + k]) k = i;
    score = Math.min(score, heat[at + k]);
    const x = k % GRID, y = (k / GRID) | 0; let sx = 0, sy = 0, sw = 1e-9;
    for (let j = Math.max(0, y - 3); j <= Math.min(GRID - 1, y + 3); j++) for (let i = Math.max(0, x - 3); i <= Math.min(GRID - 1, x + 3); i++) {
      const v = Math.max(0, heat[at + j * GRID + i]) ** 2; sx += v * (i + .5); sy += v * (j + .5); sw += v;
    }
    quad.push(sx / sw / GRID, sy / sw / GRID);
  }
  return { quad, score };
}
// Phần chu vi nằm đúng trên chỗ đổi màu, 0 đến 1, lấy cạnh yếu nhất làm nặng hơn.
function evidence(img, q) {
  let low = 1, sum = 0;
  for (let i = 0; i < 4; i++) {
    const j = (i + 1) % 4, { map, W } = edgeMap(img, q[2 * i], q[2 * i + 1], q[2 * j], q[2 * j + 1], 3); let s = 0;
    for (let a = 0; a < SPOTS; a++) { let top = 0; for (let k = 0; k < W; k++) top = Math.max(top, map[a * W + k]); s += top / (top + 24); }
    s /= SPOTS; sum += s / 4; low = Math.min(low, s);
  }
  return (sum + low) / 2;
}
// Độ lệch lớn nhất giữa hai bộ góc, so với đường chéo của bộ thứ nhất.
function apart(p, q) {
  let best = 1e9; const size = Math.max(dist(p, 0, 2), dist(p, 1, 3)) || 1;
  for (let r = 0; r < 4; r++) { let m = 0; for (let i = 0; i < 4; i++) { const j = (i + r) % 4; m = Math.max(m, Math.hypot(p[2 * i] - q[2 * j], p[2 * i + 1] - q[2 * j + 1])); } best = Math.min(best, m); }
  return best / size;
}

// Đưa góc gần phía trên trái nhất về đầu, giữ chiều kim đồng hồ.
function upright(q) {
  if (area(q) < 0) q = [q[0], q[1], q[6], q[7], q[4], q[5], q[2], q[3]];
  let k = 0;
  for (let i = 1; i < 4; i++) if (q[2 * i] + q[2 * i + 1] < q[2 * k] + q[2 * k + 1]) k = i;
  return [0, 1, 2, 3].flatMap(i => { const j = (i + k) % 4; return [q[2 * j], q[2 * j + 1]]; });
}

/* ---- giấy cong ----
   Trang sách hay giấy vênh có mép cong. Sau khi có bốn cạnh thẳng, dò lại từng
   mép cho phép lượn nhẹ, rồi mô tả độ lượn bằng đa thức bậc ba theo cạnh nối hai góc. */
const cube = (c, t) => c[0] + t * (c[1] + t * (c[2] + t * c[3]));
function bendOf(img, ax, ay, bx, by, D) {
  const { map, W, nx, ny } = edgeMap(img, ax, ay, bx, by, D), sat = map.map(v => v / (v + 24));
  const STEP = 4, cost = new Float32Array(SPOTS * W), from = new Int16Array(SPOTS * W);
  let flat = 0;
  for (let i = 0; i < SPOTS; i++) {
    let top = 0; for (let k = D - 1; k <= D + 1; k++) top = Math.max(top, sat[i * W + k]); flat += top / SPOTS;
    for (let k = 0; k < W; k++) {
      let best = i ? -1e9 : 0, at = k;
      if (i) for (let j = Math.max(0, k - STEP); j <= Math.min(W - 1, k + STEP); j++) { const v = cost[(i - 1) * W + j] - .012 * (k - j) ** 2; if (v > best) { best = v; at = j; } }
      cost[i * W + k] = best + sat[i * W + k]; from[i * W + k] = at;
    }
  }
  let k = 0; for (let j = 1; j < W; j++) if (cost[(SPOTS - 1) * W + j] > cost[(SPOTS - 1) * W + k]) k = j;
  const y = new Float64Array(SPOTS), wt = new Float64Array(SPOTS); let curved = 0;
  for (let i = SPOTS - 1; i >= 0; i--) { y[i] = k - D; wt[i] = sat[i * W + k]; curved += wt[i] / SPOTS; k = from[i * W + k]; }
  // Bình phương tối thiểu, bớt dần sức nặng của chỗ lệch xa (bị tay hay bút che).
  let c = [0, 0, 0, 0];
  for (let turn = 0; turn < 4; turn++) {
    const M = [0, 1, 2, 3].map(() => new Float64Array(5));
    for (let i = 0; i < SPOTS; i++) {
      const t = .03 + .94 * i / (SPOTS - 1), r = turn ? y[i] - cube(c, t) : 0, w = wt[i] / (1 + (r / 1.5) ** 2), p = [1, t, t * t, t ** 3];
      for (let a = 0; a < 4; a++) { for (let b = 0; b < 4; b++) M[a][b] += w * p[a] * p[b]; M[a][4] += w * p[a] * y[i]; }
    }
    const s = solve(M); if (!s) return null; c = s;
  }
  let near = 0; for (let i = 0; i < SPOTS; i++) if (Math.abs(y[i] - cube(c, .03 + .94 * i / (SPOTS - 1))) < 2) near++;
  let sag = 0; for (let t = 0; t <= 1; t += .05) { const v = cube(c, t) - cube(c, 0) * (1 - t) - cube(c, 1) * t; if (Math.abs(v) > Math.abs(sag)) sag = v; }
  return { c, nx, ny, gain: curved - flat, near: near / SPOTS, sag };
}
function solve(M) {
  const n = M.length;
  for (let i = 0; i < n; i++) {
    let p = i; for (let r = i + 1; r < n; r++) if (Math.abs(M[r][i]) > Math.abs(M[p][i])) p = r;
    if (Math.abs(M[p][i]) < 1e-9) return null;
    [M[i], M[p]] = [M[p], M[i]];
    for (let r = 0; r < n; r++) if (r !== i) { const f = M[r][i] / M[i][i]; for (let k = i; k <= n; k++) M[r][k] -= f * M[i][k]; }
  }
  return M.map((r, i) => r[n] / r[i]);
}
// Trả về góc đã sửa và bốn độ lượn (theo điểm ảnh, vuông góc với cạnh, hướng ra ngoài), hoặc bend null nếu giấy phẳng.
function trace(img, q) {
  const size = Math.max(dist(q, 0, 2), dist(q, 1, 3)), D = Math.max(8, Math.min(48, Math.round(size * .028)));
  const all = [0, 1, 2, 3].map(i => {
    const j = (i + 1) % 4, s = bendOf(img, q[2 * i], q[2 * i + 1], q[2 * j], q[2 * j + 1], D);
    return s && { ...s, rel: s.sag / dist(q, i, j) };
  });
  /* Giấy cong thật thì hai mép đối diện cùng lượn và khớp gần như mọi chỗ
     đo. Thiếu một điều là đang bám nhầm vào chữ, đường kẻ hay tờ giấy bên dưới. */
  const b = [null, null, null, null];
  for (const i of [0, 1]) {
    const x = all[i], y = all[i + 2]; if (!x || !y || x.near < .9 || y.near < .9) continue;
    const [lead, other] = Math.abs(x.rel) > Math.abs(y.rel) ? [x, y] : [y, x];
    if (lead.gain > .14 && Math.abs(lead.rel) > .01 && Math.abs(other.rel) > .1 * Math.abs(lead.rel)) { b[i] = x; b[i + 2] = y; }
  }
  if (!b[0] && !b[1]) return { quad: q, bend: null };
  // Mép cong thì góc cũng lệch: giao hai tiếp tuyến ở đầu mút.
  const ends = b.map((s, i) => {
    const j = (i + 1) % 4, ax = q[2 * i], ay = q[2 * i + 1], bx = q[2 * j], by = q[2 * j + 1];
    const line = (t0, t1) => { const p = t => { const o = s ? cube(s.c, t) : 0; return [ax + (bx - ax) * t + (s ? s.nx * o : 0), ay + (by - ay) * t + (s ? s.ny * o : 0)]; }; const [x0, y0] = p(t0), [x1, y1] = p(t1); return { x0, y0, x1, y1 }; };
    return [line(0, .04), line(.96, 1)];
  });
  const out = [];
  for (let i = 0; i < 4; i++) { const p = meet(ends[(i + 3) % 4][1], ends[i][0]); if (!p || Math.hypot(p[0] - q[2 * i], p[1] - q[2 * i + 1]) > D * 1.5) return { quad: q, bend: null }; out.push(...p); }
  if (!sane(out)) return { quad: q, bend: null };
  // Viết lại độ lượn theo cạnh nối hai góc mới, bằng 0 ở hai đầu.
  const bend = b.map(s => { if (!s) return [0, 0, 0, 0]; const c = [...s.c], e = cube(c, 1) - c[0]; c[1] -= e; c[0] = 0; return c; });
  return { quad: out, bend };
}

/* ---- nắn phẳng ---- */
// Phép chiếu từ hình vuông đơn vị sang bốn góc.
function project(q) {
  const [x0, y0, x1, y1, x2, y2, x3, y3] = q;
  const dx1 = x1 - x2, dx2 = x3 - x2, sx = x0 - x1 + x2 - x3, dy1 = y1 - y2, dy2 = y3 - y2, sy = y0 - y1 + y2 - y3, den = dx1 * dy2 - dx2 * dy1;
  const g = (sx * dy2 - dx2 * sy) / den, h = (dx1 * sy - sx * dy1) / den;
  return [x1 - x0 + g * x1, x3 - x0 + h * x3, x0, y1 - y0 + g * y1, y3 - y0 + h * y3, y0, g, h, 1];
}
const at = (H, u, v) => { const w = H[6] * u + H[7] * v + 1; return [(H[0] * u + H[1] * v + H[2]) / w, (H[3] * u + H[4] * v + H[5]) / w]; };
const inset = (q, d) => { const H = project(q); return [[d, d], [1 - d, d], [1 - d, 1 - d], [d, 1 - d]].flatMap(([u, v]) => at(H, u, v)); };
/* Tỉ lệ ngang trên dọc thật của tờ giấy, dù chụp nghiêng. Tâm hình coi là trục
   ống kính. Tiêu cự suy từ chính phối cảnh khi đủ rõ, không thì lấy của camera chính iPhone. */
function shape(q, w, h) {
  const p = q.map((v, i) => i % 2 ? v - h / 2 : v - w / 2), diag = Math.hypot(w, h), H = project(p);
  const [a, b, , d, e, , g, i] = H; let f2 = (.62 * diag) ** 2;
  const own = -(a * b + d * e) / (g * i);
  if (Math.abs(g) > .12 && Math.abs(i) > .12 && own > (.4 * diag) ** 2 && own < (1.4 * diag) ** 2) f2 = own;
  return Math.sqrt((a * a + d * d + g * g * f2) / (b * b + e * e + i * i * f2));
}
const PAPERS = [[Math.SQRT1_2, 'A4', 210, 297], [215.9 / 279.4, 'Letter', 215.9, 279.4], [215.9 / 355.6, 'Legal', 215.9, 355.6], [53.98 / 85.6, 'Thẻ', 53.98, 85.6]];
// Kích thước hình ra: tỉ lệ rất gần một cỡ giấy quen thuộc thì lấy đúng cỡ đó.
function plan(q, w, h, most = 4200) {
  let r = shape(q, w, h), paper = '';
  const wide = Math.max(dist(q, 0, 1), dist(q, 3, 2)), tall = Math.max(dist(q, 1, 2), dist(q, 0, 3));
  const long = r > 1, s = long ? 1 / r : r;
  const best = PAPERS.reduce((x, y) => Math.abs(y[0] - s) < Math.abs(x[0] - s) ? y : x);
  if (Math.abs(best[0] / s - 1) < .025) { r = long ? 1 / best[0] : best[0]; paper = best[1]; }
  let W = Math.max(wide, tall * r), H = W / r;
  const k = Math.min(1, most / Math.max(W, H)); W = Math.max(16, Math.round(W * k)); H = Math.max(16, Math.round(H * k));
  return { w: W, h: H, paper };
}
/* Lấy mẫu bậc ba (Catmull-Rom) để chữ không bị nhòe. Toạ độ nguồn chỉ tính ở
   lưới thưa rồi nội suy, sai số dưới 0,05 điểm ảnh. */
function flatten(src, q, bend, W, H, warp) {
  const out = new Uint8ClampedArray(W * H * 4), { data, w, h } = src, P = project(q), CELL = 16;
  const nx = Math.ceil(W / CELL) + 1, ny = Math.ceil(H / CELL) + 1, gx = new Float32Array(nx * ny), gy = new Float32Array(nx * ny);
  const side = bend && [0, 1, 2, 3].map(i => {
    const j = (i + 1) % 4, ax = q[2 * i], ay = q[2 * i + 1], L = dist(q, i, j) || 1, tx = (q[2 * j] - ax) / L, ty = (q[2 * j + 1] - ay) / L;
    return (x, y) => { const t = Math.max(0, Math.min(1, ((x - ax) * tx + (y - ay) * ty) / L)), o = cube(bend[i], t); return [ty * o, -tx * o]; };
  });
  for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) {
    let u = i * CELL / W, v = j * CELL / H;
    if (warp) { const [a, b] = warp(u, v); u = Math.max(0, Math.min(1, u + a)); v = Math.max(0, Math.min(1, v + b)); } // không lấy lấn ra ngoài tờ giấy
    let [x, y] = at(P, u, v);
    if (side) { // mỗi mép kéo phần giấy gần nó theo, giảm dần về mép đối diện
      const t = side[0](...at(P, u, 0)), r = side[1](...at(P, 1, v)), b = side[2](...at(P, u, 1)), l = side[3](...at(P, 0, v));
      x += t[0] * (1 - v) + b[0] * v + l[0] * (1 - u) + r[0] * u; y += t[1] * (1 - v) + b[1] * v + l[1] * (1 - u) + r[1] * u;
    }
    gx[j * nx + i] = x - .5; gy[j * nx + i] = y - .5;
  }
  const T = 256, tab = new Float32Array((T + 1) * 4);
  for (let i = 0; i <= T; i++) { const t = i / T; tab.set([((-.5 * t + 1) * t - .5) * t, (1.5 * t - 2.5) * t * t + 1, ((-1.5 * t + 2) * t + .5) * t, (.5 * t - .5) * t * t], i * 4); }
  for (let y = 0, o = 0; y < H; y++) {
    const cj = ((y + .5) / CELL) | 0, fy = (y + .5) / CELL - cj;
    for (let x = 0; x < W; x++, o += 4) {
      const ci = ((x + .5) / CELL) | 0, fx = (x + .5) / CELL - ci, k = cj * nx + ci;
      const sx = (gx[k] * (1 - fx) + gx[k + 1] * fx) * (1 - fy) + (gx[k + nx] * (1 - fx) + gx[k + nx + 1] * fx) * fy;
      const sy = (gy[k] * (1 - fx) + gy[k + 1] * fx) * (1 - fy) + (gy[k + nx] * (1 - fx) + gy[k + nx + 1] * fx) * fy;
      const ix = Math.floor(sx), iy = Math.floor(sy), a = ((sx - ix) * T + .5 | 0) * 4, b = ((sy - iy) * T + .5 | 0) * 4;
      let R = 0, G = 0, B = 0;
      for (let m = 0; m < 4; m++) {
        let yy = iy + m - 1; yy = yy < 0 ? 0 : yy >= h ? h - 1 : yy; const wy = tab[b + m], row = yy * w; let r = 0, g = 0, bl = 0;
        for (let n = 0; n < 4; n++) { let xx = ix + n - 1; xx = xx < 0 ? 0 : xx >= w ? w - 1 : xx; const p = (row + xx) * 4, wx = tab[a + n]; r += wx * data[p]; g += wx * data[p + 1]; bl += wx * data[p + 2]; }
        R += wy * r; G += wy * g; B += wy * bl;
      }
      out[o] = R; out[o + 1] = G; out[o + 2] = B; out[o + 3] = 255;
    }
  }
  return { data: out, w: W, h: H };
}

/* ---- làm sạch ----
   Đo màu nền giấy ở từng ô, chia cả trang cho nền đó: bóng tay, bóng điện thoại và
   ánh vàng của đèn biến mất, giấy thành trắng mà màu mực, con dấu vẫn đúng. */
function paper(img) {
  const { data, w, h } = img, B = Math.max(8, Math.round(Math.max(w, h) / 128)), nx = Math.ceil(w / B), ny = Math.ceil(h / B);
  let bg = [0, 1, 2].map(() => new Float32Array(nx * ny)); const hist = new Uint16Array(256);
  for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) for (let c = 0; c < 3; c++) {
    hist.fill(0); let n = 0;
    for (let y = j * B; y < Math.min(h, (j + 1) * B); y += 2) for (let x = i * B; x < Math.min(w, (i + 1) * B); x += 2) { hist[data[(y * w + x) * 4 + c]]++; n++; }
    let left = n * .2, v = 255; while (v > 0 && (left -= hist[v]) > 0) v--;
    bg[c][j * nx + i] = v;
  }
  // Ô nằm trong hình in hay mảng mực tối không phải nền: lấy nền của giấy quanh đó (giãn rồi co).
  const R = 9;
  const run = (a, pick) => { // trượt cửa sổ theo hàng rồi theo cột
    const t = new Float32Array(a.length), o = new Float32Array(a.length);
    for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) { let v = a[j * nx + i]; for (let k = Math.max(0, i - R); k <= Math.min(nx - 1, i + R); k++) v = pick(v, a[j * nx + k]); t[j * nx + i] = v; }
    for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) { let v = t[j * nx + i]; for (let k = Math.max(0, j - R); k <= Math.min(ny - 1, j + R); k++) v = pick(v, t[k * nx + i]); o[j * nx + i] = v; }
    return o;
  };
  const smooth = a => { for (let n = 0; n < 2; n++) { const t = new Float32Array(a.length); for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) { let s = 0, m = 0; for (let y = Math.max(0, j - 1); y <= Math.min(ny - 1, j + 1); y++) for (let x = Math.max(0, i - 1); x <= Math.min(nx - 1, i + 1); x++) { s += a[y * nx + x]; m++; } t[j * nx + i] = s / m; } a = t; } return a; };
  bg = bg.map(a => smooth(run(run(a, Math.max), Math.min)));
  return { bg, nx, ny, B };
}
const MODES = ['color', 'gray', 'bw', 'photo'];
/* Độ đậm của mực ở từng ô, so với nền giấy. Đèn hắt làm chữ một góc trang bạc đi dù
   giấy vẫn trắng, nên mức đen phải đo tại chỗ. Chỉ tính điểm không màu, để con dấu
   và chữ ký xanh không bị coi là mực đen nhạt. */
function ink(lum, tint, w, h) {
  const B = Math.max(24, Math.round(Math.max(w, h) / 36)), nx = Math.ceil(w / B), ny = Math.ceil(h / B), hist = new Uint32Array(256);
  let v = new Float32Array(nx * ny), k = new Float32Array(nx * ny), sum = 0, all = 0;
  for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) {
    hist.fill(0); let n = 0;
    for (let y = j * B; y < Math.min(h, (j + 1) * B); y++) for (let x = i * B, p = y * w + x; x < Math.min(w, (i + 1) * B); x++, p++) if (lum[p] < 150 && tint[p] < 36) { hist[lum[p]]++; n++; }
    if (n < B * B * .012) continue;
    let left = n * .3, l = 0; while (l < 255 && (left -= hist[l]) > 0) l++;
    const m = j * nx + i; v[m] = l * n; k[m] = n; sum += l * n; all += n;
  }
  const mid = all ? sum / all : 50, few = B * B * .004;
  for (let m = 0; m < v.length; m++) { v[m] += mid * few; k[m] += few; }
  for (let n = 0; n < 3; n++) { // loang sang ô không có chữ
    const a = new Float32Array(v.length), b = new Float32Array(v.length);
    for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) for (let y = Math.max(0, j - 1); y <= Math.min(ny - 1, j + 1); y++) for (let x = Math.max(0, i - 1); x <= Math.min(nx - 1, i + 1); x++) { a[j * nx + i] += v[y * nx + x]; b[j * nx + i] += k[y * nx + x]; }
    v = a; k = b;
  }
  return { nx, ny, B, v: v.map((x, m) => Math.max(8, Math.min(118, x / k[m]))) };
}
// Giá trị của lưới ô tại một hàng điểm ảnh, nội suy đều.
function row(a, nx, ny, B, y, w, out) {
  const v = Math.max(0, Math.min(ny - 1, (y + .5) / B - .5)), j = v | 0, fy = v - j, j2 = Math.min(ny - 1, j + 1);
  for (let x = 0; x < w; x++) { const u = Math.max(0, Math.min(nx - 1, (x + .5) / B - .5)), i = u | 0, fx = u - i, i2 = Math.min(nx - 1, i + 1); out[x] = (a[j * nx + i] * (1 - fx) + a[j * nx + i2] * fx) * (1 - fy) + (a[j2 * nx + i] * (1 - fx) + a[j2 * nx + i2] * fx) * fy; }
}
// Lấy số lớn nhất (up) hoặc nhỏ nhất trong cửa sổ 2R + 1 dọc theo từng hàng; mỗi ô chỉ tốn ba phép so dù R bao nhiêu.
function spread(a, n, lines, step, next, R, up) {
  const o = new Float32Array(a.length), D = 2 * R + 1, m = Math.ceil((n + 2 * R) / D) * D, v = new Float32Array(m), f = new Float32Array(m), g = new Float32Array(m), s = up ? 1 : -1;
  for (let l = 0; l < lines; l++) {
    v.fill(-9); for (let i = 0, k = l * next; i < n; i++, k += step) v[i + R] = a[k] * s;
    for (let i = 0; i < m; i++) f[i] = i % D && f[i - 1] > v[i] ? f[i - 1] : v[i];
    for (let i = m - 1; i >= 0; i--) g[i] = (i + 1) % D && g[i + 1] > v[i] ? g[i + 1] : v[i];
    for (let i = 0, k = l * next; i < n; i++, k += step) o[k] = Math.max(g[i], f[i + 2 * R]) * s;
  }
  return o;
}
/* Bóng đổ, chỗ nám và mẩu bàn lọt vào mép: nền chung ở trên bám quá chậm nên chúng còn lại
   thành mảng xám. Tìm riêng từng mảng, chỉ mảng đó được đo nền sát hơn, chỗ khác giữ nguyên
   từng điểm ảnh. Hình in, ô bảng tô xám và mảng màu không phải bóng nên không đụng tới.
   Trả về lưới hệ số nhân vào nền (dưới 1 trong các mảng cần sửa), hoặc null. */
function shade(img, { bg, nx, ny, B }) {
  const { data, w, h } = img, F = Math.max(2, Math.round(Math.max(w, h) / 900)), W = Math.floor(w / F), H = Math.floor(h / F), N = W * H;
  const q = [0, 1, 2].map(() => new Float32Array(N)), wide = new Float32Array(W * F);
  for (let c = 0; c < 3; c++) for (let j = 0; j < H; j++) {
    row(bg[c], nx, ny, B, j * F + (F >> 1), W * F, wide);
    for (let i = 0; i < W; i++) { let t = 0; for (let y = 0; y < F; y++) for (let x = 0, k = ((j * F + y) * w + i * F) * 4 + c; x < F; x++, k += 4) t += data[k]; q[c][j * W + i] = Math.min(1.1, t / F / F / Math.max(40, wide[i * F + (F >> 1)])); }
  }
  // Giãn rồi co với cửa sổ chỉ rộng hơn nét chữ: chữ biến mất, mép bóng vẫn đúng chỗ.
  const R = Math.max(2, Math.round(14 / F * Math.max(w, h) / 3508));
  const run = (a, R, up) => spread(spread(a, W, H, 1, W, R, up), H, W, W, 1, R, up);
  const near = q.map(a => run(run(a, R, true), R, false)), lum = new Float32Array(N);
  for (let k = 0; k < N; k++) lum[k] = near[0][k] * .3 + near[1][k] * .59 + near[2][k] * .11;
  // Mép gắt chia các mảng ra: ô bảng tô xám nằm trong bóng vẫn là một mảng riêng. Chỗ tối hẳn hay có màu rõ là vật khác, không phải giấy bị bóng.
  const tinted = k => Math.max(near[0][k], near[1][k], near[2][k]) - Math.min(near[0][k], near[1][k], near[2][k]), other = k => lum[k] < .3 || tinted(k) > .25;
  const hard = new Uint8Array(N); for (let j = 0, k = 0; j < H; j++) for (let i = 0; i < W; i++, k++) hard[k] = i && j && i < W - 1 && j < H - 1 && Math.abs(lum[k + 1] - lum[k - 1]) + Math.abs(lum[k + W] - lum[k - W]) > .055 ? 1 : other(k) ? 2 : 0;
  const mark = new Int32Array(N), take = new Uint8Array(N), stack = []; let id = 0, any = false;
  for (let s = 0; s < N; s++) {
    if (mark[s] || hard[s] || lum[s] > .955) continue;
    const cells = []; mark[s] = ++id; stack.push(s); let sum = 0, tint = 0, border = 0, rim = 0, sharp = 0, dyed = 0;
    while (stack.length) {
      const k = stack.pop(), x = k % W, y = (k / W) | 0; cells.push(k); sum += lum[k]; tint += tinted(k);
      if (x < 2 || y < 2 || x > W - 3 || y > H - 3) border++;
      for (const m of [x ? k - 1 : -1, x < W - 1 ? k + 1 : -1, k - W, k + W]) if (m >= 0 && m < N && mark[m] !== id) { if (hard[m]) { rim++; sharp++; if (hard[m] === 2 && lum[m] > .3) dyed++; } else if (lum[m] > .955) rim++; else { mark[m] = id; stack.push(m); } }
    }
    const n = cells.length; if (n < 40) continue;
    // Bóng: gần như không màu, không đen hẳn; viền nhòe dần, hoặc tràn ra tận mép giấy; không chuyển dần sang màu rõ (giấy màu, hình in).
    if (tint / n < .13 && dyed < 12 && sum / n > .42 && (sharp < rim * .35 || border > 5)) { for (const k of cells) take[k] = 1; any = true; } else for (const k of cells) take[k] = 2;
  }
  if (!any) return null;
  // Dải mỏng dọc mép bóng cũng là bóng, chỉ mảng đủ dày mới giữ. Lấy thêm một vòng quanh mảng, và nghiêng về phía tối ở mép để không còn viền xám.
  const least = run(lum.map((v, k) => take[k] === 1 ? v : 9), 5, false); // nơi nới ra mà tối hơn chính bóng thì là nét đậm
  const kept = run(run(Float32Array.from(take, v => v === 2 ? 1 : 0), 3, false), 4, true), grown = run(Float32Array.from(take, v => v === 1 ? 1 : 0), 5, true).map((v, k) => v && !kept[k] && !other(k) && lum[k] > least[k] * .9 ? 1 : 0), low = near.map(a => run(a, 1, false));
  return { W, H, F, fix: low.map(a => a.map((v, k) => grown[k] ? Math.min(1, Math.max(.2, v)) : 1)), rows: Uint8Array.from({ length: H }, (_, j) => grown.subarray(j * W, j * W + W).some(v => v)) };
}
// Dải tối mỏng chạy dọc mép là mặt bàn lọt vào khung: tô thành nền giấy.
function trim({ data, w, h }, { bg, nx, ny, B }) {
  const deep = Math.round(Math.min(w, h) * .014), g = (x, y) => bg[1][Math.min(ny - 1, (y / B) | 0) * nx + Math.min(nx - 1, (x / B) | 0)];
  for (const [n, spot] of [[w, (i, d) => [i, d]], [w, (i, d) => [i, h - 1 - d]], [h, (i, d) => [d, i]], [h, (i, d) => [w - 1 - d, i]]]) {
    const to = new Int32Array(n);
    for (let i = 0; i < n; i++) { let last = 0, miss = 0; for (let d = 0; d < deep + 4 && miss < 3; d++) { const [x, y] = spot(i, d); if (data[(y * w + x) * 4 + 1] < g(x, y) * .72) { last = d + 1; miss = 0; } else miss++; } to[i] = last > deep ? 0 : last; }
    for (let i = 0; i < n; i++) {
      if (!to[i]) continue; let j = i; while (j < n && (to[j] || to[j + 1] || to[j + 2])) j++;
      if (j - i > n * .03) for (let a = Math.max(0, i - 3); a < Math.min(n, j + 3); a++) { const end = Math.max(...to.subarray(Math.max(0, a - 3), a + 4)) + 4; for (let d = 0; d < end; d++) { const [x, y] = spot(a, d), m = Math.min(ny - 1, (y / B) | 0) * nx + Math.min(nx - 1, (x / B) | 0), p = (y * w + x) * 4; for (let c = 0; c < 3; c++) data[p + c] = bg[c][m]; } }
      i = j;
    }
  }
}
/* Thẻ in màu kín mặt (căn cước, bằng lái, thẻ ngân hàng) không có nền giấy trắng: chia nền rồi kéo đậm
   mực thì hoa văn cháy sáng, mặt người gắt. Chỉ cân sáng cả thẻ và tăng nét nhẹ.
   Trả về false, không đụng tới ảnh, nếu thẻ gần như không màu (danh thiếp trắng). */
function gentle({ data, w, h }) {
  const hist = [0, 1, 2, 3].map(() => new Uint32Array(256)), step = Math.max(1, Math.round(Math.sqrt(w * h / 250000))); let n = 0, dyed = 0;
  const mx = Math.round(w * .04), my = Math.round(h * .04); // góc bo tròn để lộ mặt bàn
  for (let y = my; y < h - my; y += step) for (let x = mx; x < w - mx; x += step, n++) { const p = (y * w + x) * 4; for (let c = 0; c < 3; c++) hist[c][data[p + c]]++; hist[3][(data[p] * 77 + data[p + 1] * 150 + data[p + 2] * 29) >> 8]++; }
  const at = (t, q) => { let s = 0; for (let i = 0; i < 256; i++) if ((s += t[i]) >= n * q) return i; return 255; };
  const white = at(hist[3], .985), black = Math.min(60, at(hist[3], .004)), k = 246 / Math.max(90, white);
  // Bù ám màu của đèn, có chừng: chỗ sáng nhất của thẻ có thể vốn mang màu.
  const gain = [0, 1, 2].map(c => k * Math.max(.93, Math.min(1.08, white / Math.max(1, at(hist[c], .985)))));
  for (let y = my; y < h - my; y += step) for (let x = mx; x < w - mx; x += step) { const p = (y * w + x) * 4, r = data[p] * gain[0], g = data[p + 1] * gain[1], b = data[p + 2] * gain[2]; if (Math.max(r, g, b) - Math.min(r, g, b) > 22) dyed++; }
  if (dyed < n * .2) return false;
  const lum = new Uint8Array(w * h); for (let i = 0, p = 0; i < lum.length; i++, p += 4) lum[i] = (data[p] * 77 + data[p + 1] * 150 + data[p + 2] * 29) >> 8;
  const soft = blur(lum, w, h), cut = black * k * .8, s = 246 / (246 - cut);
  for (let i = 0, p = 0; i < lum.length; i++, p += 4) { let d = lum[i] - soft[i]; d = (d > 2 ? d - 2 : d < -2 ? d + 2 : 0) * .8; for (let c = 0; c < 3; c++) data[p + c] = ((data[p + c] + d) * gain[c] - cut) * s; }
  return true;
}
const FULL = 200; // giấy trắng sau khi chia nền; phần trên đó để dành cho chỗ sáng hơn giấy
// zoom là số lần hình đã được phóng to khi nắn: nét chữ to ra thì vòng tăng nét cũng phải rộng ra.
function clean(img, mode, zoom = 1, card = false) {
  if (mode === 'photo' || card && mode === 'color' && gentle(img)) return img;
  const { data, w, h } = img, base = paper(img), { bg, nx, ny, B } = base; trim(img, base);
  const dim = shade(img, base), part = new Float32Array(w), lum = new Uint8Array(w * h), tint = new Uint8Array(w * h), n = [0, 1, 2].map(() => new Float32Array(w));
  for (let y = 0, k = 0, p = 0; y < h; y++) {
    for (let c = 0; c < 3; c++) {
      row(bg[c], nx, ny, B, y, w, n[c]); for (let x = 0; x < w; x++) if (n[c][x] < 40) n[c][x] = 40; if (!dim) continue;
      const j = Math.min(dim.H - 1, (y / dim.F) | 0); if (!dim.rows[j] && !dim.rows[j + 1] && !dim.rows[Math.max(0, j - 1)]) continue;
      row(dim.fix[c], dim.W, dim.H, dim.F, y, w, part); for (let x = 0; x < w; x++) n[c][x] *= part[x];
    }
    for (let x = 0; x < w; x++, k++, p += 4) {
      const r = data[p] = data[p] * FULL / n[0][x], g = data[p + 1] = data[p + 1] * FULL / n[1][x], b = data[p + 2] = data[p + 2] * FULL / n[2][x];
      lum[k] = Math.min(255, (r * 77 + g * 150 + b * 29) / 256); tint[k] = Math.min(255, Math.max(r, g, b) - Math.min(r, g, b));
    }
  }
  const black = ink(lum, tint, w, h), low = new Float32Array(w), soft = zoom > 1.25 ? blur(blur(lum, w, h), w, h) : blur(lum, w, h), bw = mode === 'bw';
  // Từ mức mực tới mức giấy trải ra hết thang đen trắng, dốc hơn ở giữa cho mép chữ gọn.
  const S = new Uint8ClampedArray(1025); for (let i = 0; i <= 1024; i++) { const t = i / 1024, x = bw ? Math.max(0, Math.min(1, (t - .32) / .36)) : t, e = x * x * (3 - 2 * x); S[i] = 255 * (bw ? e : .75 * x + .25 * e); }
  for (let y = 0, k = 0, p = 0; y < h; y++) {
    row(black.v, black.nx, black.ny, black.B, y, w, low);
    for (let x = 0; x < w; x++, k++, p += 4) {
      // Tăng nét trước khi kéo thang: quầng sáng quanh chữ rơi vào vùng trắng nên không lộ.
      let d = lum[k] - soft[k]; d = (d > 3 ? d - 3 : d < -3 ? d + 3 : 0) * 1.1;
      const a = low[x], white = FULL * (.88 + .05 * a / 118), s = 1024 / (white - a), f = v => S[Math.max(0, Math.min(1024, (v + d - a) * s)) | 0];
      if (mode === 'color' && tint[k] > 14) { data[p] = f(data[p]); data[p + 1] = f(data[p + 1]); data[p + 2] = f(data[p + 2]); }
      else { // gần như không màu thì bỏ hẳn ám màu quanh nét chữ
        const o = f(lum[k]), z = mode === 'color' ? Math.max(0, tint[k] - 7) / 7 : 0;
        for (let c = 0; c < 3; c++) data[p + c] = z ? o + (f(data[p + c]) - o) * z : o;
      }
    }
  }
  return img;
}
// Làm mờ 1 4 6 4 1 theo hai chiều.
function blur(l, w, h) {
  const t = new Uint8Array(w * h), o = new Uint8Array(w * h);
  for (let y = 0; y < h; y++) for (let x = 0, k = y * w; x < w; x++, k++) { const a = x > 1 ? k - 2 : y * w, b = x ? k - 1 : k, c = x < w - 1 ? k + 1 : k, d = x < w - 2 ? k + 2 : y * w + w - 1; t[k] = (l[a] + 4 * l[b] + 6 * l[k] + 4 * l[c] + l[d] + 8) >> 4; }
  for (let y = 0, k = 0; y < h; y++) { const a = (y > 1 ? -2 : -y) * w, b = y ? -w : 0, c = y < h - 1 ? w : 0, d = (y < h - 2 ? 2 : h - 1 - y) * w; for (let x = 0; x < w; x++, k++) o[k] = (t[k + a] + 4 * t[k + b] + 6 * t[k] + 4 * t[k + c] + t[k + d] + 8) >> 4; }
  return o;
}

/* ---- nắn theo dòng chữ ----
   Bốn góc đúng mà tờ giấy hơi vênh thì dòng chữ vẫn xiên hoặc lượn. Lần theo chân các
   dòng chữ, đường kẻ và hai lề, rồi tìm độ dời trơn (đa thức bậc ba) làm chúng thẳng.
   img là bản đã nắn theo góc, thu nhỏ. Trả về hàm (u, v) -> độ dời theo tỉ lệ, hoặc null. */
function level(img) {
  const { data, w, h } = img, { bg, nx, ny, B } = paper(img), n = new Float32Array(w), dark = new Uint8Array(w * h), M = Math.round(w * .02);
  for (let y = M; y < h - M; y++) { row(bg[1], nx, ny, B, y, w, n); for (let x = M; x < w - M; x++) dark[y * w + x] = data[(y * w + x) * 4 + 1] < n[x] * .75 ? 1 : 0; }
  // Nối các điểm cùng nằm trên một nét qua từng dải; drift là độ lệch cho phép giữa hai dải kề.
  const chain = (strips, drift, least) => {
    let live = []; const done = [];
    strips.forEach((list, s) => {
      const next = [], used = new Set();
      for (const c of live) {
        const e = c.at(-1), far = c[Math.max(0, c.length - 5)], tilt = c.length > 3 ? (e.v - far.v) / (e.s - far.s) : 0, want = e.v + tilt * (s - e.s);
        let best = null; for (const p of list) if (!used.has(p) && Math.abs(p.v - want) <= drift && (!best || Math.abs(p.v - want) < Math.abs(best.v - want))) best = p;
        if (best) { used.add(best); c.push({ ...best, s }); next.push(c); } else if (s - e.s < 4) next.push(c); else done.push(c);
      }
      for (const p of list) if (!used.has(p)) next.push([{ ...p, s }]);
      live = next;
    });
    return done.concat(live).filter(c => c.length >= least);
  };
  // Chân dòng: nơi mực dày ngay trên và thưa ngay dưới.
  const wide = Math.max(12, Math.round(w / 36)), step = wide >> 1, strips = [], sum = new Float32Array(h + 1), R = 5;
  for (let x0 = M; x0 + wide < w - M; x0 += step) {
    for (let y = 0; y < h; y++) { let c = 0; for (let x = x0, k = y * w + x0; x < x0 + wide; x++, k++) c += dark[k]; sum[y + 1] = sum[y] + c; }
    const D = y => (sum[y + 1] - sum[y - 2]) - (sum[y + 4] - sum[y + 1]), list = [];
    for (let y = M + R; y < h - M - R; y++) {
      const d = D(y); if (d < wide * .3) continue; let top = true; for (let k = 1; k <= R && top; k++) top = d > D(y - k) && d >= D(y + k); if (!top) continue;
      const a = D(y - 1), b = D(y + 1); list.push({ v: y + (a - b) / (2 * (a - 2 * d + b) || 1), x: x0 + wide / 2 });
    }
    strips.push(list);
  }
  const rows = chain(strips, 2.2, 7).map(c => c.map(p => [p.x, p.v]));
  // Đường kẻ dọc.
  const tall = Math.round(h / 70), cuts = [];
  for (let y0 = M; y0 + tall < h - M; y0 += tall) {
    const c = new Uint16Array(w), list = []; for (let y = y0; y < y0 + tall; y++) for (let x = M, k = y * w + M; x < w - M; x++, k++) c[x] += dark[k];
    for (let x = M; x < w - M; x++) { let m = 0, t = 0, z = x; while (c[z] > tall * .3 && z < w - M) { t += c[z] * z; m += c[z]; z++; } if (m) { if (m > tall * .75 && z - x < 7) list.push({ v: t / m, y: y0 + tall / 2 }); x = z; } }
    cuts.push(list);
  }
  const cols = chain(cuts, 1.6, 5).map(c => c.map(p => [p.v, p.y]));
  // Lề trái và lề phải: đầu và cuối của những dòng dài liền nhau.
  const ends = left => {
    const list = []; const far = Math.round(w * .05);
    for (const r of rows) {
      if (r.length < 14) continue; const [x0, y0] = left ? r[0] : r.at(-1), size = Math.round(h * .006); let last = -1;
      for (let i = 0, x = Math.round(x0 + (left ? 1 : -1) * wide), gap = 0; gap < far && x > M && x < w - M; i++, x += left ? -1 : 1) { let on = 0; for (let y = Math.max(0, Math.round(y0) - size); y < y0; y++) on |= dark[y * w + x]; if (on) { last = x; gap = 0; } else gap++; }
      if (last > 0) list.push([last, y0]);
    }
    list.sort((a, b) => a[1] - b[1]); const out = []; let c = [];
    for (const p of list) { const e = c.at(-1); if (e && Math.abs(p[0] - e[0]) > w * .005) { const near = out.find(o => Math.abs(o.at(-1)[0] - p[0]) < w * .006 && p[1] - o.at(-1)[1] < h * .15); if (c.length) out.push(c); if (near) { out.splice(out.indexOf(near), 1); c = near; } else c = []; } c.push(p); }
    out.push(c); return out.filter(o => o.length > 4);
  };
  const DOWN = [(x, y) => x, (x, y) => x * x, (x, y) => x * y, (x, y) => x * x * y, (x, y) => x * x * x, (x, y) => x * y * y, (x, y) => x * x * y * y, (x, y) => x * y * y * y, (x, y) => x * x * x * y];
  const SIDE = [(x, y) => y, (x, y) => x * y, (x, y) => y * y, (x, y) => y * y * x, (x, y) => y * y * y];
  const a = straighten(rows, DOWN, 1, w, h, 5), b = straighten([...cols, ...ends(true), ...ends(false)], SIDE, 0, w, h, 2);
  if (!a && !b) return null;
  const warp = (u, v) => [b ? b.at(u, v) / w : 0, a ? a.at(u, v) / h : 0];
  warp.fit = [a, b].map(f => f && [f.before, f.after]); return warp;
}
/* Mỗi nét là danh sách điểm đáng lẽ có cùng tọa độ axis. Bình phương tối thiểu với một
   hằng số riêng cho từng nét, vài vòng giảm dần trọng số của điểm lệch xa. */
function straighten(lines, T, axis, w, h, least) {
  if (lines.length < least) return null;
  const pts = [], N = T.length, unit = (x, y) => [x / w * 2 - 1, y / h * 2 - 1]; let lo = [1, 1], hi = [-1, -1];
  lines.forEach((l, id) => { for (const [x, y] of l) { const [a, b] = unit(x, y); lo = [Math.min(lo[0], a), Math.min(lo[1], b)]; hi = [Math.max(hi[0], a), Math.max(hi[1], b)]; pts.push({ id, f: T.map(t => t(a, b)), v: axis ? y : x, k: 1 }); } });
  let c = new Array(N).fill(0), before = 0, after = 0;
  for (let round = 0; round < 9; round++) {
    const S = lines.map(() => ({ k: 0, v: 0, f: new Float64Array(N) }));
    for (const p of pts) { const s = S[p.id]; s.k += p.k; s.v += p.k * p.v; for (let i = 0; i < N; i++) s.f[i] += p.k * p.f[i]; }
    const A = Array.from({ length: N }, () => new Float64Array(N + 1)); let all = 0;
    for (const p of pts) { const s = S[p.id]; if (s.k < 1e-6) continue; all += p.k; const g = p.f.map((v, i) => v - s.f[i] / s.k), v = p.v - s.v / s.k; for (let i = 0; i < N; i++) { for (let j = 0; j < N; j++) A[i][j] += p.k * g[i] * g[j]; A[i][N] += p.k * g[i] * v; } }
    for (let i = 0; i < N; i++) A[i][i] += all * (i < 3 ? 2e-5 : 4e-4); // số hạng bậc cao chỉ dùng khi thật cần
    for (let i = 0; i < N; i++) { let m = i; for (let j = i + 1; j < N; j++) if (Math.abs(A[j][i]) > Math.abs(A[m][i])) m = j; [A[i], A[m]] = [A[m], A[i]]; for (let j = 0; j < N; j++) if (j !== i) { const q = A[j][i] / A[i][i]; for (let k = i; k <= N; k++) A[j][k] -= q * A[i][k]; } }
    c = A.map((r, i) => r[N] / r[i]);
    // Phần dư quanh trung vị của từng nét.
    const by = lines.map(() => []), mid = l => { const s = [...l].sort((a, b) => a - b); return s[s.length >> 1]; };
    for (const p of pts) { p.r = p.v - p.f.reduce((s, v, i) => s + v * c[i], 0); by[p.id].push(p); }
    const loose = [2.5, 2, 1.6, 1.3][round] || 1; let e0 = 0, e1 = 0;
    for (const l of by) { const m = mid(l.map(p => p.r)), m0 = mid(l.map(p => p.v)); for (const p of l) { const d = Math.abs(p.r - m); e1 += Math.min(d, 6); e0 += Math.min(Math.abs(p.v - m0), 6); p.k = d < 3 * loose ? (1 - (d / (3 * loose)) ** 2) ** 2 : 0; } }
    before = e0 / pts.length; after = e1 / pts.length;
  }
  // Ngoài vùng có chữ thì giữ nguyên độ dời ở mép vùng đó, không để đa thức văng xa.
  const at = (u, v) => { const x = Math.max(lo[0], Math.min(hi[0], 2 * u - 1)), y = Math.max(lo[1], Math.min(hi[1], 2 * v - 1)); return T.reduce((s, t, i) => s + c[i] * t(x, y), 0); };
  const size = axis ? h : w; let most = 0, mean = 0; for (let j = 0; j <= 8; j++) for (let i = 0; i <= 8; i++) mean += at(i / 8, j / 8) / 81;
  for (let j = 0; j <= 8; j++) for (let i = 0; i <= 8; i++) most = Math.max(most, Math.abs(at(i / 8, j / 8) - mean));
  if (before - after < .15 || after > before * .8 || most > size * .04) return null; // không rõ ràng thì để yên
  return { at: (u, v) => at(u, v) - mean, before, after };
}
function turn(img, quarter) {
  quarter = (quarter % 4 + 4) % 4; if (!quarter) return img;
  const { w, h } = img, a = new Uint32Array(img.data.buffer, img.data.byteOffset, w * h), W = quarter % 2 ? h : w, H = quarter % 2 ? w : h, o = new Uint32Array(W * H);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) o[quarter === 1 ? x * W + W - 1 - y : quarter === 2 ? (H - 1 - y) * W + W - 1 - x : (H - 1 - x) * W + y] = a[y * w + x];
  return { data: new Uint8ClampedArray(o.buffer), w: W, h: H };
}

/* Xóa đường kẻ dài trước khi nhận dạng chữ: bộ đọc chữ coi khung bảng là hình vẽ và
   bỏ qua cả bảng. Chỉ dùng cho bản đưa vào bộ đọc, ảnh lưu lại vẫn còn đường kẻ. */
function unrule(img) {
  const { data, w, h } = img, least = Math.round(Math.min(w, h) * .06), dark = new Uint8Array(w * h), kill = new Uint8Array(w * h);
  for (let i = 0; i < w * h; i++) dark[i] = data[4 * i + 1] < 150 ? 1 : 0;
  // n đường, mỗi đường dài m; đi dọc đường cách nhau a, sang đường kế cách nhau b. Đứt tới 2 điểm vẫn là một đường.
  const sweep = (n, m, a, b) => {
    for (let j = 0; j < n; j++) {
      let from = -1, miss = 0;
      for (let i = 0; i <= m; i++) {
        const k = j * b + i * a, on = i < m && (dark[k] || j > 0 && dark[k - b] || j < n - 1 && dark[k + b]);
        if (on) { if (from < 0) from = i; miss = 0; }
        else if (from >= 0 && (++miss > 2 || i === m)) { if (i - miss - from >= least) for (let x = from; x <= i - miss; x++) kill[j * b + x * a] = 1; from = -1; miss = 0; }
      }
    }
  };
  sweep(h, w, 1, w); sweep(w, h, w, 1);
  for (let i = 0; i < w * h; i++) if (kill[i]) data[4 * i] = data[4 * i + 1] = data[4 * i + 2] = 255;
  return img;
}

/* ---- tìm giấy ----
   nets: { heat(rgba256) -> {quad, score}, side(rgba224) -> {quad, score} }
   view: (w, h, khung, lề) -> RGBA của phần hình đó, thu về w x h; lề là phần viền xám thêm quanh hình.
   Trả về góc theo điểm ảnh của hình size, độ tin 0 đến 1, và hai mạng có khớp nhau không. */
const PAD = 36;
async function find(nets, view, size, thorough, half) {
  const px = q => q.map((v, i) => v * (i % 2 ? size.h : size.w)), good = o => sane(px(o.quad)) ? o.score : 0;
  const list = [], add = (o, w) => { const s = good(o) * w; if (s > 0) list.push({ quad: px(o.quad), score: s }); return s; };
  const side = nets.side(view(SIDE, SIDE)), sq = px(side.quad), firm = good(side);
  if (firm > .3) { // hỏi mạng phụ lần nữa ở khung sát tờ giấy
    const c = around(sq, size.w, size.h, .12), o = nets.side(view(SIDE, SIDE, c));
    add({ quad: o.quad.map((v, i) => i % 2 ? (c.y + v * c.h) / size.h : (c.x + v * c.w) / size.w), score: Math.min(o.score, side.score) }, .75);
  }
  let first = 0;
  if (thorough || !half) first = add(await nets.heat(view(HEAT, HEAT)), 1);
  if (thorough || half) {
    const o = await nets.heat(view(HEAT, HEAT, null, PAD)), k = HEAT / (HEAT - 2 * PAD);
    if (first < .6 || thorough) add({ quad: o.quad.map(v => (v * HEAT - PAD) / HEAT * k), score: o.score }, .97);
  }
  if (!list.length) return null;
  // Mỗi bộ góc được cộng điểm khi bộ khác cũng nói như vậy.
  for (const a of list) a.votes = a.score + list.reduce((s, b) => s + (b !== a && apart(a.quad, b.quad) < .03 ? b.score * .6 : 0), 0);
  const best = list.reduce((a, b) => b.votes > a.votes + 1e-6 ? b : a);
  return { quad: upright(best.quad), score: best.score, agree: list.some(b => b !== best && apart(best.quad, b.quad) < .04) };
}

export { HEAT, GRID, SIDE, PAD, MODES, PAPERS, dist, area, sane, upright, loadNet, toInput, fromHeat, around, refine, trace, evidence, apart, find, shape, plan, project, inset, flatten, level, clean, turn, unrule };
