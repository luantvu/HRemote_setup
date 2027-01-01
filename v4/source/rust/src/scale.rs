//! Co giãn ảnh màn hình cho cửa sổ điều khiển.

use crate::desktop::{Frame, Rect};

/// Các điểm nguồn góp vào một điểm đích, trọng số cộng lại bằng 1<<14.
pub struct Taps {
    pub from: usize,
    pub weight: Vec<i32>,
}

pub const WEIGHT_BITS: i32 = 14;

/// Tính Taps cho các điểm đích từ lo tới trước hi khi co giãn src điểm thành dst điểm. Khi
/// thu nhỏ, mọi điểm nguồn đều được tính nên chữ không vỡ nét.
pub fn spread(src: i32, dst: i32, lo: i32, hi: i32) -> Vec<Taps> {
    let ratio = src as f64 / dst as f64;
    let reach = ratio.max(1.0);
    (lo..hi)
        .map(|i| {
            let mid = (i as f64 + 0.5) * ratio - 0.5;
            let mut from = ((mid - reach) as i32 + 1).max(0);
            let mut to = ((mid + reach) as i32 + 1).min(src);
            if to <= from {
                from = from.min(src - 1);
                to = from + 1;
            }
            let mut w: Vec<f64> = (from..to).map(|j| (1.0 - (j as f64 - mid).abs() / reach).max(0.0)).collect();
            let mut sum: f64 = w.iter().sum();
            if sum == 0.0 {
                w[0] = 1.0;
                sum = 1.0;
            }
            let mut weight: Vec<i32> = w.iter().map(|x| (x / sum * (1 << WEIGHT_BITS) as f64) as i32).collect();
            let best = (0..w.len()).fold(0, |b, j| if w[j] > w[b] { j } else { b });
            weight[best] += (1 << WEIGHT_BITS) - weight.iter().sum::<i32>(); // làm tròn không được làm hình tối đi
            Taps { from: from as usize, weight }
        })
        .collect()
}

fn shade(v: i32) -> u32 {
    ((v + (1 << (WEIGHT_BITS - 1))) >> WEIGHT_BITS).clamp(0, 255) as u32
}

/// Vẽ phần clip của ảnh f, khi cả ảnh được co giãn thành w x h, vào pix. pix có đúng
/// clip.w x clip.h điểm.
pub fn scale(pix: &mut [u32], clip: Rect, f: &Frame, w: i32, h: i32) {
    if clip.w <= 0 || clip.h <= 0 || f.w <= 0 || f.h <= 0 {
        return;
    }
    let (cw, fw) = (clip.w as usize, f.w as usize);
    if w == f.w && h == f.h {
        for (y, out) in pix.chunks_exact_mut(cw).enumerate() {
            let row = &f.pix[((clip.y as usize + y) * fw + clip.x as usize) * 4..];
            for (d, p) in out.iter_mut().zip(row.chunks_exact(4)) {
                *d = (p[2] as u32) << 16 | (p[1] as u32) << 8 | p[0] as u32;
            }
        }
        return;
    }
    let cols = spread(f.w, w, clip.x, clip.x + clip.w);
    let rows = spread(f.h, h, clip.y, clip.y + clip.h);
    let last = cols.last().map_or(0, |c| c.from + c.weight.len());
    let first = cols[0].from;
    let workers = cores().min(clip.h as usize);
    let part = (clip.h as usize).div_ceil(workers);
    std::thread::scope(|sc| {
        for (n, (out, rows)) in pix.chunks_mut(part * cw).zip(rows.chunks(part)).enumerate() {
            let cols = &cols;
            let mut work = move || {
                let mut sum = vec![[0i32; 3]; last - first];
                for (out, t) in out.chunks_exact_mut(cw).zip(rows) {
                    sum.fill([0; 3]);
                    for (j, &k) in t.weight.iter().enumerate() {
                        let row = &f.pix[((t.from + j) * fw + first) * 4..];
                        for (s, p) in sum.iter_mut().zip(row.chunks_exact(4)) {
                            s[0] += p[0] as i32 * k;
                            s[1] += p[1] as i32 * k;
                            s[2] += p[2] as i32 * k;
                        }
                    }
                    for (d, t) in out.iter_mut().zip(cols) {
                        let mut c = [0i32; 3];
                        for (&k, s) in t.weight.iter().zip(&sum[t.from - first..]) {
                            for i in 0..3 {
                                c[i] += ((s[i] >> 7) * k) >> 7;
                            }
                        }
                        *d = shade(c[2]) << 16 | shade(c[1]) << 8 | shade(c[0]);
                    }
                }
            };
            if n + 1 == workers { work() } else { drop(sc.spawn(work)) }
        }
    });
}

pub fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// Ảnh có đen hoàn toàn không, bỏ qua sai số nhỏ của JPEG.
pub fn all_black(f: &Frame) -> bool {
    !f.pix.is_empty() && f.pix.chunks_exact(4).all(|p| p[0] <= 8 && p[1] <= 8 && p[2] <= 8)
}
