//! GIF export of a move: frames read back from the viewport (render::Viewport::read_pixels), scaled down and encoded
//! with a palette per frame (the gif crate's NeuQuant).

use anyhow::{Context, Result};
use std::path::Path;

/// one recorded frame: size, sRGB RGBA pixels, and how long it shows (1/100 s)
pub struct Frame {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    pub delay: u16,
}

/// area-average scale of an RGBA image to `nw` wide (keeps the aspect; never scales up)
pub fn scale(w: u32, h: u32, src: &[u8], nw: u32) -> (u32, u32, Vec<u8>) {
    if nw == 0 || nw >= w {
        return (w, h, src.to_vec());
    }
    let nh = ((h as u64 * nw as u64 + w as u64 / 2) / w as u64).max(1) as u32;
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    let (fx, fy) = (w as f32 / nw as f32, h as f32 / nh as f32);
    for y in 0..nh {
        let (y0, y1) = ((y as f32 * fy) as u32, (((y + 1) as f32 * fy).ceil() as u32).min(h));
        for x in 0..nw {
            let (x0, x1) = ((x as f32 * fx) as u32, (((x + 1) as f32 * fx).ceil() as u32).min(w));
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for sy in y0..y1.max(y0 + 1) {
                for sx in x0..x1.max(x0 + 1) {
                    let i = ((sy * w + sx) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += src[i + c] as u32;
                    }
                    n += 1;
                }
            }
            let o = ((y * nw + x) * 4) as usize;
            for c in 0..4 {
                out[o + c] = (acc[c] / n.max(1)) as u8;
            }
        }
    }
    (nw, nh, out)
}

/// frame delays (1/100 s) for `n` frames at `fps`, rounded so the total time stays exact
pub fn delays(n: usize, fps: f32) -> Vec<u16> {
    (0..n).map(|i| (((i + 1) as f32 * 100.0 / fps).round() - (i as f32 * 100.0 / fps).round()).max(2.0) as u16).collect()
}

/// write the frames as a looping GIF
pub fn write(path: &Path, frames: &mut [Frame]) -> Result<()> {
    let first = frames.first().context("no frames")?;
    let (w, h) = (first.w as u16, first.h as u16);
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("gif.part");
    let f = std::fs::File::create(&tmp).with_context(|| format!("create {}", tmp.display()))?;
    let mut enc = gif::Encoder::new(std::io::BufWriter::new(f), w, h, &[])?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    for fr in frames.iter_mut() {
        // the viewport has no transparency worth keeping
        for px in fr.rgba.chunks_mut(4) {
            px[3] = 255;
        }
        let mut g = gif::Frame::from_rgba_speed(fr.w as u16, fr.h as u16, &mut fr.rgba, 10);
        g.delay = fr.delay;
        enc.write_frame(&g)?;
    }
    drop(enc);
    std::fs::rename(&tmp, path)?;
    Ok(())
}
