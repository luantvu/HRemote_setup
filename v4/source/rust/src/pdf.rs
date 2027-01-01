//! PDF của trang quét: mỗi trang là một ảnh JPEG giữ nguyên, trên đó có lớp chữ không
//! nhìn thấy để tìm và chép được. Phông blank.ttf không có nét, lấy từ Tesseract; mã chữ
//! chính là UTF-16 nên mọi chữ tiếng Việt đều chép ra đúng.

use crate::server::VERSION;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::fmt::Write as _;
use std::io::{self, Write};

const BLANK_FONT: &[u8] = include_bytes!("../../scan/blank.ttf");

/// Một từ nhận dạng được; x, y, w, h tính theo tỉ lệ trang, 0 đến 1.
#[derive(Clone, Debug, Default)]
pub struct ScanWord {
    pub t: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub struct Pdf<W: Write> {
    w: W,
    at: u64,
    fault: Option<io::Error>,
    xref: Vec<u64>, // vị trí của từng đối tượng, đối tượng 1 ở ô 0
    kids: Vec<usize>,
    pub shot: String, // cách chụp, ghi vào thông tin tệp
}

// Bốn đối tượng đầu có số cố định vì trang nào cũng nhắc tới.
const CATALOG: usize = 1;
const PAGES: usize = 2;
const FONT: usize = 3;
const INFO: usize = 4;

/// Khổ trang tính bằng point. Cỡ giấy nhận ra được thì dùng đúng cỡ đó, không thì đặt vừa
/// trong khổ A4.
pub fn page_size(paper: &str, w: u32, h: u32) -> (f64, f64) {
    const MM: f64 = 72.0 / 25.4;
    let known = match paper {
        "A4" => Some((210.0, 297.0)),
        "Letter" => Some((215.9, 279.4)),
        "Legal" => Some((215.9, 355.6)),
        "Thẻ" => Some((53.98, 85.6)),
        _ => None,
    };
    if let Some((a, b)) = known {
        return if w > h { (b * MM, a * MM) } else { (a * MM, b * MM) };
    }
    let (mut pw, mut ph) = (210.0 * MM, 297.0 * MM);
    if w > h {
        std::mem::swap(&mut pw, &mut ph);
    }
    let k = (pw / w as f64).min(ph / h as f64);
    (w as f64 * k, h as f64 * k)
}

fn deflate(b: &[u8]) -> Vec<u8> {
    let mut z = ZlibEncoder::new(vec![], Compression::default());
    let _ = z.write_all(b);
    z.finish().unwrap_or_default()
}

impl<W: Write> Pdf<W> {
    pub fn new(w: W) -> Pdf<W> {
        let mut d = Pdf { w, at: 0, fault: None, xref: vec![0; INFO], kids: vec![], shot: String::new() };
        d.raw(b"%PDF-1.5\n%\xe2\xe3\xcf\xd3\n");
        d
    }

    fn raw(&mut self, b: &[u8]) {
        if self.fault.is_none() {
            self.fault = self.w.write_all(b).err();
            self.at += b.len() as u64;
        }
    }

    fn put(&mut self, s: &str) {
        self.raw(s.as_bytes());
    }

    fn next(&mut self) -> usize {
        self.xref.push(0);
        self.xref.len()
    }

    fn object(&mut self, id: usize, dict: &str, stream: Option<&[u8]>) {
        self.xref[id - 1] = self.at;
        self.put(&format!("{id} 0 obj\n"));
        match stream {
            None => self.put(&format!("{dict}\nendobj\n")),
            Some(s) => {
                self.put(&format!("<< {dict} /Length {} >>\nstream\n", s.len()));
                self.raw(s);
                self.put("\nendstream\nendobj\n");
            }
        }
    }

    /// parts là số thành phần màu của ảnh JPEG.
    pub fn page(&mut self, jpeg: &[u8], iw: u32, ih: u32, parts: u8, paper: &str, words: &[ScanWord]) {
        let (pw, ph) = page_size(paper, iw, ih);
        let (img, text, page) = (self.next(), self.next(), self.next());
        let space = match parts {
            1 => "/DeviceGray",
            4 => "/DeviceCMYK",
            _ => "/DeviceRGB",
        };
        self.object(
            img,
            &format!("/Type /XObject /Subtype /Image /Width {iw} /Height {ih} /ColorSpace {space} /BitsPerComponent 8 /Filter /DCTDecode"),
            Some(jpeg),
        );
        let mut b = format!("q {pw:.3} 0 0 {ph:.3} 0 0 cm /P Do Q\n");
        if !words.is_empty() {
            b.push_str("BT 3 Tr\n");
            for x in words {
                let mut code: Vec<u16> = x.t.trim().encode_utf16().collect();
                let ok = !code.is_empty() && code.len() < 500 && [x.x, x.y, x.w, x.h].iter().all(|v| (0.0..=1.001).contains(v));
                if !ok || x.w <= 0.0 || x.h <= 0.0 {
                    continue;
                }
                let n = code.len() as f64;
                code.push(b' ' as u16);
                // Mỗi chữ rộng nửa cỡ chữ; co giãn ngang cho vừa khít từ trên ảnh.
                let size = (x.h * ph).max(1.0);
                let stretch = x.w * pw / (n * size / 2.0) * 100.0;
                let _ = write!(b, "/F {size:.2} Tf {stretch:.2} Tz 1 0 0 1 {:.2} {:.2} Tm <", x.x * pw, ph - (x.y + x.h * 0.8) * ph);
                for c in code {
                    let _ = write!(b, "{c:04X}");
                }
                b.push_str("> Tj\n");
            }
            b.push_str("ET\n");
        }
        self.object(text, "/Filter /FlateDecode", Some(&deflate(b.as_bytes())));
        self.object(
            page,
            &format!("<< /Type /Page /Parent {PAGES} 0 R /MediaBox [0 0 {pw:.3} {ph:.3}] /Contents {text} 0 R /Resources << /XObject << /P {img} 0 R >> /Font << /F {FONT} 0 R >> >> >>"),
            None,
        );
        self.kids.push(page);
    }

    pub fn close(mut self) -> io::Result<()> {
        let (cid, about, file, glyphs, words) = (self.next(), self.next(), self.next(), self.next(), self.next());
        self.object(CATALOG, &format!("<< /Type /Catalog /Pages {PAGES} 0 R /Lang (vi) >>"), None);
        let kids: String = self.kids.iter().map(|k| format!("{k} 0 R ")).collect();
        self.object(PAGES, &format!("<< /Type /Pages /Count {} /Kids [{kids}] >>", self.kids.len()), None);
        self.object(FONT, &format!("<< /Type /Font /Subtype /Type0 /BaseFont /GlyphLessFont /Encoding /Identity-H /DescendantFonts [{cid} 0 R] /ToUnicode {words} 0 R >>"), None);
        let made = format!("HRemote {VERSION} {}", self.shot);
        self.object(INFO, &format!("<< /Producer ({}) /CreationDate (D:{}) >>", made.trim(), chrono::Utc::now().format("%Y%m%d%H%M%SZ")), None);
        self.object(cid, &format!("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /GlyphLessFont /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {about} 0 R /CIDToGIDMap {glyphs} 0 R /DW 500 >>"), None);
        self.object(about, &format!("<< /Type /FontDescriptor /FontName /GlyphLessFont /Flags 5 /FontBBox [0 0 500 1000] /ItalicAngle 0 /Ascent 1000 /Descent -1 /CapHeight 1000 /StemV 80 /FontFile2 {file} 0 R >>"), None);
        self.object(file, &format!("/Length1 {} /Filter /FlateDecode", BLANK_FONT.len()), Some(&deflate(BLANK_FONT)));
        self.object(glyphs, "/Filter /FlateDecode", Some(&deflate(&[0u8, 1].repeat(1 << 16)))); // mọi mã đều trỏ tới một chữ trống
        self.object(words, "/Filter /FlateDecode", Some(&deflate(TO_UNICODE.as_bytes())));
        let at = self.at;
        let n = self.xref.len() + 1;
        self.put(&format!("xref\n0 {n}\n0000000000 65535 f \n"));
        for x in std::mem::take(&mut self.xref) {
            self.put(&format!("{x:010} 00000 n \n"));
        }
        self.put(&format!("trailer\n<< /Size {n} /Root {CATALOG} 0 R /Info {INFO} 0 R >>\nstartxref\n{at}\n%%EOF\n"));
        match self.fault.take() {
            Some(e) => Err(e),
            None => self.w.flush(),
        }
    }
}

const TO_UNICODE: &str = "/CIDInit /ProcSet findresource begin
12 dict begin
begincmap
/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def
/CMapName /Adobe-Identity-UCS def
/CMapType 2 def
1 begincodespacerange
<0000> <FFFF>
endcodespacerange
1 beginbfrange
<0000> <FFFF> <0000>
endbfrange
endcmap
CMapName currentdict /CMap defineresource pop
end
end
";
