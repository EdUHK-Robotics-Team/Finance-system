//! 凭证图片压缩与 PDF 合并。
use anyhow::{ensure, Context, Result};
use image::{imageops::FilterType, DynamicImage, GenericImageView, ImageDecoder, ImageReader, RgbImage};
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use std::{fmt::Write as _, io::Cursor};

/// 约 3.2MP：A4 满版约 190 dpi，长截图里的小字仍可辨认。
const MAX_PIXELS: f64 = 3_200_000.0;

/// 解码、按 EXIF 摆正、缩放，再选择画质达标的最低 JPEG 质量。
/// 重新编码同时去除 EXIF，手机照片的定位信息不会被上传。
pub fn compress(bytes: &[u8]) -> Result<Vec<u8>> {
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    let mut reader = reader;
    reader.limits(limits);
    let format = reader.format();
    let mut dec = reader.into_decoder().context("无法识别图片，请使用 JPG、PNG 或 WebP（iPhone 的 HEIC 需先转成 JPG）")?;
    let orientation = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(dec).context("图片已损坏或过大")?;
    img.apply_orientation(orientation);
    let (w, h) = img.dimensions();
    let scale = (MAX_PIXELS / (w as f64 * h as f64)).sqrt();
    if scale < 1.0 {
        img = img.resize_exact(((w as f64 * scale) as u32).max(1), ((h as f64 * scale) as u32).max(1), FilterType::Lanczos3);
    }
    let rgb = flatten(img);
    // 截图里的彩色文字不做色度抽样。
    let sampling = if format == Some(image::ImageFormat::Png) { SamplingFactor::R_4_4_4 } else { SamplingFactor::R_4_2_0 };
    let mut best = vec![];
    for q in [55, 65, 74, 82, 88] {
        best = encode(&rgb, q, sampling)?;
        if similarity(&rgb, &image::load_from_memory(&best)?.to_rgb8()) >= 0.965 {
            break;
        }
    }
    Ok(best)
}

/// 确认这是一张完整、打得开的 JPEG。服务器接收和终审时都要检查，不能只看文件头。
pub fn verify(jpeg: &[u8]) -> Result<()> {
    // 解码器会容忍截断的文件并用灰色补齐，所以先确认有结尾标记。
    ensure!(jpeg.starts_with(&[0xFF, 0xD8, 0xFF]) && jpeg.ends_with(&[0xFF, 0xD9]), "图片不完整");
    let mut r = ImageReader::with_format(Cursor::new(jpeg), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(20_000), Some(20_000), Some(64 << 20));
    r.limits(limits);
    let (w, h) = r.decode().context("图片打不开")?.dimensions();
    ensure!(w >= 16 && h >= 16, "图片太小，看不清内容");
    Ok(())
}

fn flatten(img: DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let rgba = img.to_rgba8();
    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let mix = |c: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32)) / 255) as u8;
        image::Rgb([mix(r), mix(g), mix(b)])
    })
}

fn encode(img: &RgbImage, q: u8, sampling: SamplingFactor) -> Result<Vec<u8>> {
    let mut out = vec![];
    let mut e = Encoder::new(&mut out, q);
    e.set_sampling_factor(sampling);
    e.set_progressive(true);
    e.set_optimized_huffman_tables(true);
    e.encode(img, u16::try_from(img.width())?, u16::try_from(img.height())?, ColorType::Rgb)?;
    Ok(out)
}

/// 有内容的 8×8 亮度块的平均 SSIM；忽略纯色块，避免大片白底掩盖文字失真。
fn similarity(a: &RgbImage, b: &RgbImage) -> f64 {
    let luma = |p: &image::Rgb<u8>| 0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64;
    let (mut sum, mut n) = (0.0, 0u32);
    for by in (0..a.height().saturating_sub(7)).step_by(16) {
        for bx in (0..a.width().saturating_sub(7)).step_by(16) {
            let (mut ma, mut mb, mut aa, mut bb, mut ab) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for y in by..by + 8 {
                for x in bx..bx + 8 {
                    let (p, q) = (luma(a.get_pixel(x, y)), luma(b.get_pixel(x, y)));
                    ma += p; mb += q; aa += p * p; bb += q * q; ab += p * q;
                }
            }
            let (ma, mb) = (ma / 64.0, mb / 64.0);
            let (va, vb, cov) = (aa / 64.0 - ma * ma, bb / 64.0 - mb * mb, ab / 64.0 - ma * mb);
            if va < 20.0 { continue; }
            sum += (2.0 * ma * mb + 6.5025) * (2.0 * cov + 58.5225) / ((ma * ma + mb * mb + 6.5025) * (va + vb + 58.5225));
            n += 1;
        }
    }
    if n == 0 { 1.0 } else { sum / n as f64 }
}

/// 每页一张 JPEG，页面固定为 A4 竖排，直接嵌入原始数据流，不再次压缩。caption 只支持 ASCII。
pub fn to_pdf(pages: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut objs: Vec<Vec<u8>> = vec![
        b"<</Type/Catalog/Pages 2 0 R>>".to_vec(),
        vec![],
        b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_vec(),
    ];
    let mut kids = String::new();
    for (caption, jpg) in pages {
        let (w, h) = ImageReader::with_format(Cursor::new(jpg), image::ImageFormat::Jpeg).into_dimensions()?;
        // FO 要求一律 A4 竖排；横图逆时针旋转 90° 铺满页面，不缩小。
        let (pw, ph) = (595.0, 842.0);
        let rotate = w > h;
        let (bw, bh) = if rotate { (h as f64, w as f64) } else { (w as f64, h as f64) };
        let (m, top) = (28.0, 42.0);
        let s = ((pw - 2.0 * m) / bw).min((ph - m - top) / bh);
        let (iw, ih) = (bw * s, bh * s);
        let (x, y) = ((pw - iw) / 2.0, m + (ph - m - top - ih) / 2.0);
        let place = if rotate { format!("0 {ih:.2} -{iw:.2} 0 {:.2} {y:.2}", x + iw) } else { format!("{iw:.2} 0 0 {ih:.2} {x:.2} {y:.2}") };
        let text: String = caption.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').flat_map(|c| {
            matches!(c, '(' | ')' | '\\').then_some('\\').into_iter().chain([c])
        }).collect();
        let content = format!("BT /F 10 Tf {m} {:.1} Td ({text}) Tj ET\nq {place} cm /I Do Q", ph - 28.0);
        let id = objs.len() + 1;
        write!(kids, "{id} 0 R ")?;
        objs.push(format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {pw} {ph}]/Contents {} 0 R/Resources<</Font<</F 3 0 R>>/XObject<</I {} 0 R>>>>>>", id + 1, id + 2).into_bytes());
        objs.push(format!("<</Length {}>>stream\n{content}\nendstream", content.len()).into_bytes());
        let mut o = format!("<</Type/XObject/Subtype/Image/Width {w}/Height {h}/ColorSpace/DeviceRGB/BitsPerComponent 8/Filter/DCTDecode/Length {}>>stream\n", jpg.len()).into_bytes();
        o.extend_from_slice(jpg);
        o.extend_from_slice(b"\nendstream");
        objs.push(o);
    }
    objs[1] = format!("<</Type/Pages/Count {}/Kids[{kids}]>>", pages.len()).into_bytes();
    let mut out = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = vec![];
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    let mut tail = format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1);
    for o in offsets { writeln!(tail, "{o:010} 00000 n ")?; }
    write!(tail, "trailer<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1)?;
    out.extend(tail.bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compresses_and_builds_pdf() {
        let img = RgbImage::from_fn(3000, 2000, |x, y| {
            let t = ((x as f32 / 40.0).sin() * 60.0 + (y as f32 / 55.0).cos() * 60.0 + 128.0) as u8;
            image::Rgb([t, t / 2 + 40, 255 - t])
        });
        let mut png = vec![];
        img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let jpg = compress(&png).unwrap();
        assert!(jpg.len() < png.len() / 2);
        let (w, h) = image::load_from_memory(&jpg).unwrap().dimensions();
        assert!(w * h <= 3_200_000 && w > h);
        let pdf = to_pdf(&[("34 (Delivered)".into(), jpg.clone()), ("34 Photo".into(), jpg)]).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
        let text = String::from_utf8_lossy(&pdf);
        assert_eq!(text.matches("/MediaBox[0 0 595 842]").count(), 2, "横图也必须是 A4 竖排");
        assert_eq!(text.matches("\nq 0 ").count(), 2, "横图需要旋转");
        if let Ok(p) = std::env::var("PDF_OUT") { std::fs::write(p, pdf).unwrap(); }
        assert!(compress(b"not an image").is_err());
    }

    #[test]
    fn only_complete_images_pass() {
        let png = { let mut b = vec![]; RgbImage::from_fn(300, 200, |x, y| image::Rgb([x as u8, y as u8, 90])).write_to(&mut Cursor::new(&mut b), image::ImageFormat::Png).unwrap(); b };
        let good = compress(&png).unwrap();
        verify(&good).unwrap();
        assert!(verify(&[0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3]).is_err(), "只有文件头");
        assert!(verify(&[&[0xFF, 0xD8, 0xFF, 0xE0][..], &[7; 500], &[0xFF, 0xD9]].concat()).is_err(), "头尾正确但内容无效");
        assert!(verify(&good[..good.len() / 2]).is_err(), "截断");
        assert!(verify(&png).is_err(), "不是 JPEG");
    }
}
