//! Pure-Rust image scaling and PNG encoding for window-scoped screenshots.

use crate::{CapturedImage, Rect};
use anyhow::{bail, Context, Result};
use std::io::Cursor;

pub const DEFAULT_MAX_WIDTH: u32 = 1280;
pub const MIN_MAX_WIDTH: u32 = 64;
pub const MAX_MAX_WIDTH: u32 = 2560;

/// Clamp a requested screenshot max width into the safe range `64..=2560`,
/// using `1280` when `0` is passed.
pub fn clamp_max_width(max_width: u32) -> u32 {
    if max_width == 0 {
        DEFAULT_MAX_WIDTH
    } else {
        max_width.clamp(MIN_MAX_WIDTH, MAX_MAX_WIDTH)
    }
}

/// Compute scaled `(width, height)` preserving aspect ratio when `orig_w`
/// exceeds the clamped `max_width`.
pub fn scaled_dimensions(orig_w: u32, orig_h: u32, max_width: u32) -> (u32, u32) {
    let cap = clamp_max_width(max_width);
    if orig_w == 0 || orig_h == 0 || orig_w <= cap {
        return (orig_w, orig_h);
    }
    let dst_w = cap;
    let dst_h = ((orig_h as u64 * dst_w as u64 + (orig_w as u64 / 2)) / orig_w as u64).max(1) as u32;
    (dst_w, dst_h)
}

/// Convert packed 4-byte BGRA pixels (e.g. from Windows GDI) into RGBA.
pub fn bgra_to_rgba(bgra: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bgra.len());
    for px in bgra.as_chunks::<4>().0 {
        out.push(px[2]);
        out.push(px[1]);
        out.push(px[0]);
        out.push(px[3]);
    }
    out
}

/// Pure-Rust area/box downscaler for RGBA8 images.
///
/// Averages every source pixel overlapping each destination pixel box so UI
/// text and thin control borders stay legible after downscaling.
pub fn downscale_rgba(rgba: &[u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Vec<u8> {
    if src_w == dst_w && src_h == dst_h {
        return rgba.to_vec();
    }
    let mut out = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
    let sw = src_w as u64;
    let sh = src_h as u64;
    let dw = dst_w as u64;
    let dh = dst_h as u64;

    for dy in 0..dh {
        let sy0 = (dy * sh / dh) as usize;
        let sy1 = (((dy + 1) * sh / dh) as usize).max(sy0 + 1).min(src_h as usize);
        for dx in 0..dw {
            let sx0 = (dx * sw / dw) as usize;
            let sx1 = (((dx + 1) * sw / dw) as usize).max(sx0 + 1).min(src_w as usize);
            let mut r = 0u64;
            let mut g = 0u64;
            let mut b = 0u64;
            let mut a = 0u64;
            let mut count = 0u64;
            for sy in sy0..sy1 {
                let row = sy * (src_w as usize) * 4;
                for sx in sx0..sx1 {
                    let i = row + sx * 4;
                    r += rgba[i] as u64;
                    g += rgba[i + 1] as u64;
                    b += rgba[i + 2] as u64;
                    a += rgba[i + 3] as u64;
                    count += 1;
                }
            }
            let dst_i = ((dy as usize) * (dst_w as usize) + (dx as usize)) * 4;
            let half = count / 2;
            out[dst_i] = ((r + half) / count) as u8;
            out[dst_i + 1] = ((g + half) / count) as u8;
            out[dst_i + 2] = ((b + half) / count) as u8;
            out[dst_i + 3] = ((a + half) / count) as u8;
        }
    }
    out
}

/// Downscale (when `width > clamp_max_width(max_width)`) and encode an RGBA8
/// buffer into a valid PNG `CapturedImage`.
pub fn encode_rgba_png(rgba: &[u8], width: u32, height: u32, max_width: u32) -> Result<CapturedImage> {
    if width == 0 || height == 0 {
        bail!("cannot encode empty image ({width}x{height})");
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| anyhow::anyhow!("image dimensions overflow ({width}x{height})"))?;
    if rgba.len() != expected {
        bail!("RGBA buffer length {} does not match {}x{}x4 ({expected})", rgba.len(), width, height);
    }

    let (dst_w, dst_h) = scaled_dimensions(width, height, max_width);
    let scaled;
    let pixels = if dst_w == width && dst_h == height {
        rgba
    } else {
        scaled = downscale_rgba(rgba, width, height, dst_w, dst_h);
        &scaled
    };

    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, dst_w, dst_h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().context("write PNG header")?;
        writer.write_image_data(pixels).context("write PNG image data")?;
    }

    Ok(CapturedImage {
        width: dst_w,
        height: dst_h,
        orig_width: width,
        orig_height: height,
        mime: "image/png".to_string(),
        png_bytes,
    })
}

/// Black out screen-space rectangles (such as password managers or user-excluded
/// windows) inside an RGBA8 buffer whose top-left pixel sits at `origin`.
/// Returns how many rectangles overlapped the buffer.
pub fn mask_rgba_rects(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    origin: (i32, i32),
    rects: &[Rect],
) -> usize {
    if width == 0 || height == 0 || rects.is_empty() {
        return 0;
    }
    let w = width as i64;
    let h = height as i64;
    let mut masked = 0usize;
    for rect in rects {
        if rect.width == 0 || rect.height == 0 {
            continue;
        }
        let x0 = ((rect.x as i64) - (origin.0 as i64)).clamp(0, w) as usize;
        let y0 = ((rect.y as i64) - (origin.1 as i64)).clamp(0, h) as usize;
        let x1 = ((rect.x as i64) + (rect.width as i64) - (origin.0 as i64)).clamp(0, w) as usize;
        let y1 = ((rect.y as i64) + (rect.height as i64) - (origin.1 as i64)).clamp(0, h) as usize;
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        masked += 1;
        for y in y0..y1 {
            let row = y * (width as usize) * 4;
            for x in x0..x1 {
                let i = row + x * 4;
                rgba[i] = 16;
                rgba[i + 1] = 18;
                rgba[i + 2] = 24;
                rgba[i + 3] = 255;
            }
        }
    }
    masked
}

/// Composite a monochrome AND/XOR cursor (such as the Windows I-beam text
/// cursor, whose `hbmMask` has top half = AND mask and bottom half = XOR mask)
/// directly onto an opaque RGBA8 desktop buffer.
///
/// Using pure-Rust compositing avoids GDI `DrawIconEx` painting a solid white
/// 32×32 box over dark surfaces when drawing monochrome cursors onto offscreen
/// 32-bit DIBs.
#[allow(clippy::too_many_arguments)]
pub fn composite_monochrome_cursor_rgba(
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    draw_x: i32,
    draw_y: i32,
    cur_w: u32,
    cur_h: u32,
    and_bgra: &[u8],
    xor_bgra: &[u8],
) {
    let needed = (cur_w as usize).saturating_mul(cur_h as usize).saturating_mul(4);
    if cur_w == 0
        || cur_h == 0
        || dst_w == 0
        || dst_h == 0
        || and_bgra.len() < needed
        || xor_bgra.len() < needed
    {
        return;
    }
    for cy in 0..cur_h {
        let dy = draw_y.saturating_add(cy as i32);
        if dy < 0 || (dy as u32) >= dst_h {
            continue;
        }
        let dst_row = (dy as usize) * (dst_w as usize) * 4;
        let src_row = (cy as usize) * (cur_w as usize) * 4;
        for cx in 0..cur_w {
            let dx = draw_x.saturating_add(cx as i32);
            if dx < 0 || (dx as u32) >= dst_w {
                continue;
            }
            let si = src_row + (cx as usize) * 4;
            let and_on = and_bgra[si] > 127 || and_bgra[si + 1] > 127 || and_bgra[si + 2] > 127;
            let xor_on = xor_bgra[si] > 127 || xor_bgra[si + 1] > 127 || xor_bgra[si + 2] > 127;
            let di = dst_row + (dx as usize) * 4;
            match (and_on, xor_on) {
                // Transparent pixel: leave desktop untouched.
                (true, false) => {}
                // Opaque black pixel.
                (false, false) => {
                    dst[di] = 0;
                    dst[di + 1] = 0;
                    dst[di + 2] = 0;
                    dst[di + 3] = 255;
                }
                // Opaque white pixel.
                (false, true) => {
                    dst[di] = 255;
                    dst[di + 1] = 255;
                    dst[di + 2] = 255;
                    dst[di + 3] = 255;
                }
                // XOR-inverted pixel (standard I-beam / crosshair visibility on any background).
                (true, true) => {
                    dst[di] = 255 - dst[di];
                    dst[di + 1] = 255 - dst[di + 1];
                    dst[di + 2] = 255 - dst[di + 2];
                    dst[di + 3] = 255;
                }
            }
        }
    }
}

/// Composite a 32-bit color cursor (either alpha-blended BGRA or legacy masked
/// color BGRA) directly onto an opaque RGBA8 desktop buffer.
#[allow(clippy::too_many_arguments)]
pub fn composite_color_cursor_rgba(
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    draw_x: i32,
    draw_y: i32,
    cur_w: u32,
    cur_h: u32,
    color_bgra: &[u8],
    mask_bgra: Option<&[u8]>,
) {
    let needed = (cur_w as usize).saturating_mul(cur_h as usize).saturating_mul(4);
    if cur_w == 0 || cur_h == 0 || dst_w == 0 || dst_h == 0 || color_bgra.len() < needed {
        return;
    }
    let has_alpha = color_bgra[..needed].as_chunks::<4>().0.iter().any(|px| px[3] != 0);
    let mask = mask_bgra.filter(|m| m.len() >= needed);

    for cy in 0..cur_h {
        let dy = draw_y.saturating_add(cy as i32);
        if dy < 0 || (dy as u32) >= dst_h {
            continue;
        }
        let dst_row = (dy as usize) * (dst_w as usize) * 4;
        let src_row = (cy as usize) * (cur_w as usize) * 4;
        for cx in 0..cur_w {
            let dx = draw_x.saturating_add(cx as i32);
            if dx < 0 || (dx as u32) >= dst_w {
                continue;
            }
            let si = src_row + (cx as usize) * 4;
            let sb = color_bgra[si];
            let sg = color_bgra[si + 1];
            let sr = color_bgra[si + 2];
            let sa = color_bgra[si + 3];
            let di = dst_row + (dx as usize) * 4;

            if has_alpha {
                if sa == 0 {
                    continue;
                }
                if sa == 255 {
                    dst[di] = sr;
                    dst[di + 1] = sg;
                    dst[di + 2] = sb;
                    dst[di + 3] = 255;
                } else {
                    let a = sa as u32;
                    let inv = 255 - a;
                    dst[di] = ((sr as u32 * a + dst[di] as u32 * inv + 127) / 255) as u8;
                    dst[di + 1] = ((sg as u32 * a + dst[di + 1] as u32 * inv + 127) / 255) as u8;
                    dst[di + 2] = ((sb as u32 * a + dst[di + 2] as u32 * inv + 127) / 255) as u8;
                    dst[di + 3] = 255;
                }
            } else if let Some(m) = mask {
                let transparent = m[si] > 127 || m[si + 1] > 127 || m[si + 2] > 127;
                if !transparent {
                    dst[di] = sr;
                    dst[di + 1] = sg;
                    dst[di + 2] = sb;
                    dst[di + 3] = 255;
                } else if sr != 0 || sg != 0 || sb != 0 {
                    dst[di] ^= sr;
                    dst[di + 1] ^= sg;
                    dst[di + 2] ^= sb;
                    dst[di + 3] = 255;
                }
            } else if sr != 0 || sg != 0 || sb != 0 {
                dst[di] = sr;
                dst[di + 1] = sg;
                dst[di + 2] = sb;
                dst[di + 3] = 255;
            }
        }
    }
}

/// Detect an all-black (or nearly all-black) RGBA frame — a reliable sentinel
/// that `PrintWindow` failed to read a GPU/DirectComposition UWP surface.
pub fn is_mostly_black_rgba(rgba: &[u8]) -> bool {
    let pixels = rgba.as_chunks::<4>().0;
    if pixels.is_empty() {
        return true;
    }
    let step = (pixels.len() / 2048).max(1);
    let mut sampled = 0usize;
    let mut non_black = 0usize;
    for px in pixels.iter().step_by(step) {
        sampled += 1;
        if px[0] > 4 || px[1] > 4 || px[2] > 4 {
            non_black += 1;
            if non_black * 100 >= sampled.max(1) && non_black >= 8 {
                return false;
            }
        }
    }
    non_black == 0
}

/// Decode an already-encoded PNG, optionally black out screen-space rectangles
/// mapped onto the image's pixel space (`origin` and `logical_bounds`), and
/// downscale when wider than `max_width`.
pub fn reencode_png_with_masks(
    raw_png: &[u8],
    max_width: u32,
    logical_bounds: &Rect,
    rects: &[Rect],
) -> Result<(CapturedImage, usize)> {
    let mut decoder = png::Decoder::new(Cursor::new(raw_png));
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().context("decode PNG header")?;
    let buf_len = reader.output_buffer_size().ok_or_else(|| anyhow::anyhow!("PNG output size overflow"))?;
    let mut buf = vec![0u8; buf_len];
    let info = reader.next_frame(&mut buf).context("decode PNG frame")?;
    let orig_w = info.width;
    let orig_h = info.height;
    let cap = clamp_max_width(max_width);

    if rects.is_empty() && orig_w <= cap {
        return Ok((
            CapturedImage {
                width: orig_w,
                height: orig_h,
                orig_width: orig_w,
                orig_height: orig_h,
                mime: "image/png".to_string(),
                png_bytes: raw_png.to_vec(),
            },
            0,
        ));
    }

    let raw = &buf[..info.buffer_size()];
    let mut rgba = match info.color_type {
        png::ColorType::Rgba => raw.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((orig_w as usize) * (orig_h as usize) * 4);
            for px in raw.as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((orig_w as usize) * (orig_h as usize) * 4);
            for px in raw.as_chunks::<2>().0 {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((orig_w as usize) * (orig_h as usize) * 4);
            for &g in raw {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        other => bail!("unsupported decoded PNG color type: {other:?}"),
    };

    let masked = if !rects.is_empty() && logical_bounds.width > 0 && logical_bounds.height > 0 {
        // Scale logical coordinates (e.g. macOS Retina points) into captured pixel space.
        let sx = orig_w as f64 / logical_bounds.width as f64;
        let sy = orig_h as f64 / logical_bounds.height as f64;
        let pixel_rects: Vec<Rect> = rects
            .iter()
            .filter_map(|r| {
                let rx = ((r.x - logical_bounds.x) as f64 * sx).floor() as i32;
                let ry = ((r.y - logical_bounds.y) as f64 * sy).floor() as i32;
                let rw = (r.width as f64 * sx).ceil().max(0.0) as u32;
                let rh = (r.height as f64 * sy).ceil().max(0.0) as u32;
                (rw > 0 && rh > 0).then_some(Rect { x: rx, y: ry, width: rw, height: rh })
            })
            .collect();
        mask_rgba_rects(&mut rgba, orig_w, orig_h, (0, 0), &pixel_rects)
    } else {
        0
    };

    let img = encode_rgba_png(&rgba, orig_w, orig_h, max_width)?;
    Ok((img, masked))
}

/// Decode an already-encoded PNG (such as from macOS `screencapture` or Linux
/// `import` / `scrot`) and downscale it when wider than `max_width`.
pub fn reencode_png_capped(raw_png: &[u8], max_width: u32) -> Result<CapturedImage> {
    let (img, _) = reencode_png_with_masks(raw_png, max_width, &Rect::default(), &[])?;
    Ok(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

    #[test]
    fn converts_bgra_to_rgba() {
        let bgra = [10u8, 20, 30, 255, 1, 2, 3, 128];
        assert_eq!(bgra_to_rgba(&bgra), vec![30, 20, 10, 255, 3, 2, 1, 128]);
    }

    #[test]
    fn encodes_and_downscales_valid_png() {
        let w = 2000u32;
        let h = 1000u32;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for (i, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px[0] = (i % 251) as u8;
            px[1] = ((i / 7) % 251) as u8;
            px[2] = 180;
            px[3] = 255;
        }

        let captured = encode_rgba_png(&rgba, w, h, 1000).unwrap();
        assert_eq!(captured.orig_width, 2000);
        assert_eq!(captured.orig_height, 1000);
        assert_eq!(captured.width, 1000);
        assert_eq!(captured.height, 500);
        assert_eq!(captured.mime, "image/png");
        assert!(captured.png_bytes.starts_with(PNG_SIGNATURE));

        // Verify the encoded bytes decode back to exact scaled dimensions.
        let decoder = png::Decoder::new(Cursor::new(&captured.png_bytes));
        let reader = decoder.read_info().unwrap();
        assert_eq!(reader.info().width, 1000);
        assert_eq!(reader.info().height, 500);
    }

    #[test]
    fn clamps_max_width_and_handles_reencode_cap() {
        assert_eq!(clamp_max_width(0), DEFAULT_MAX_WIDTH);
        assert_eq!(clamp_max_width(10), MIN_MAX_WIDTH);
        assert_eq!(clamp_max_width(9999), MAX_MAX_WIDTH);

        let rgba = vec![120u8; 400 * 200 * 4];
        let full = encode_rgba_png(&rgba, 400, 200, 1280).unwrap();
        let capped = reencode_png_capped(&full.png_bytes, 200).unwrap();
        assert_eq!(capped.orig_width, 400);
        assert_eq!(capped.orig_height, 200);
        assert_eq!(capped.width, 200);
        assert_eq!(capped.height, 100);
        assert!(capped.png_bytes.starts_with(PNG_SIGNATURE));
    }

    #[test]
    fn rejects_invalid_buffer_sizes() {
        assert!(encode_rgba_png(&[0; 12], 2, 2, 1280).is_err());
        assert!(encode_rgba_png(&[], 0, 10, 1280).is_err());
    }

    #[test]
    fn masks_excluded_rects_and_detects_black_frames() {
        let mut rgba = vec![200u8; 10 * 10 * 4];
        assert!(!is_mostly_black_rgba(&rgba));
        let masked = mask_rgba_rects(
            &mut rgba,
            10,
            10,
            (100, 100),
            &[Rect { x: 102, y: 103, width: 4, height: 3 }, Rect { x: 500, y: 500, width: 20, height: 20 }],
        );
        assert_eq!(masked, 1);
        // Inside masked region -> dark mask color
        let inside = (3 * 10 + 2) * 4;
        assert_eq!(&rgba[inside..inside + 4], &[16, 18, 24, 255]);
        // Outside masked region -> untouched
        assert_eq!(&rgba[0..4], &[200, 200, 200, 200]);

        let black = vec![0u8; 16 * 16 * 4];
        assert!(is_mostly_black_rgba(&black));
    }

    #[test]
    fn composites_monochrome_and_color_cursors_without_white_box() {
        // 4x4 dark desktop surface (30, 30, 30, 255).
        let mut dst = Vec::new();
        for _ in 0..16 {
            dst.extend_from_slice(&[30, 30, 30, 255]);
        }
        // 2x2 monochrome cursor:
        // (0,0): transparent (and=255, xor=0)
        // (1,0): XOR-inverted (and=255, xor=255) -> (225,225,225,255)
        // (0,1): black (and=0, xor=0)
        // (1,1): white (and=0, xor=255)
        let and_bgra = [
            255, 255, 255, 0, 255, 255, 255, 0, // row 0
            0, 0, 0, 0, 0, 0, 0, 0, // row 1
        ];
        let xor_bgra = [
            0, 0, 0, 0, 255, 255, 255, 0, // row 0
            0, 0, 0, 0, 255, 255, 255, 0, // row 1
        ];
        composite_monochrome_cursor_rgba(&mut dst, 4, 4, 1, 1, 2, 2, &and_bgra, &xor_bgra);
        let px = |x: usize, y: usize| &dst[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4];
        assert_eq!(px(1, 1), &[30, 30, 30, 255], "transparent pixel must stay dark");
        assert_eq!(px(2, 1), &[225, 225, 225, 255], "XOR pixel must invert background");
        assert_eq!(px(1, 2), &[0, 0, 0, 255], "black pixel");
        assert_eq!(px(2, 2), &[255, 255, 255, 255], "white pixel");

        // 1x1 alpha-blended red color cursor (BGRA = 0,0,255,255) at (0,0).
        let color_bgra = [0, 0, 255, 255];
        composite_color_cursor_rgba(&mut dst, 4, 4, 0, 0, 1, 1, &color_bgra, None);
        assert_eq!(&dst[0..4], &[255, 0, 0, 255]);
    }
}
