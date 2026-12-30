//! Pictures: decoded by Windows straight to the size they are shown at, never larger.

use resvg::{tiny_skia, usvg};
use windows::core::Interface;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

/// Pixels as 0xAARRGGBB, colour already multiplied by alpha.
pub struct Bitmap {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
    pub solid: bool,
}

pub fn is_svg(b: &[u8]) -> bool {
    let head = &b[..b.len().min(1024)];
    !b.starts_with(&[0x89]) && !b.starts_with(&[0xFF, 0xD8]) && head.windows(4).any(|w| w == b"<svg") || head.starts_with(b"<?xml")
}

fn svg(b: &[u8]) -> Option<usvg::Tree> {
    let mut o = usvg::Options::default();
    // Left alone it opens whatever file a picture names, on this computer or another one.
    o.image_href_resolver.resolve_string = Box::new(|_, _| None);
    usvg::Tree::from_data(b, &o).ok()
}

fn open(b: &[u8]) -> windows::core::Result<(IWICImagingFactory, IWICBitmapFrameDecode, u32, u32)> {
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let s = f.CreateStream()?;
        // The stream reads from `b`, which outlives everything made here.
        s.InitializeFromMemory(b)?;
        let d = f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let fr = d.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        fr.GetSize(&mut w, &mut h)?;
        Ok((f, fr, w, h))
    }
}

/// Natural size in CSS pixels.
pub fn size(b: &[u8]) -> Option<(f32, f32)> {
    if is_svg(b) {
        let s = svg(b)?.size();
        return Some((s.width(), s.height()));
    }
    open(b).ok().map(|x| (x.2 as f32, x.3 as f32))
}

/// Decodes to `w` by `h` device pixels.
pub fn decode(b: &[u8], w: u32, h: u32) -> Option<Bitmap> {
    let (w, h) = (w.clamp(1, 6000), h.clamp(1, 6000));
    if is_svg(b) {
        let t = svg(b)?;
        let mut p = tiny_skia::Pixmap::new(w, h)?;
        let s = t.size();
        resvg::render(&t, tiny_skia::Transform::from_scale(w as f32 / s.width(), h as f32 / s.height()), &mut p.as_mut());
        let px = p.data().chunks_exact(4).map(|c| u32::from_le_bytes([c[2], c[1], c[0], c[3]])).collect();
        return Some(Bitmap { w: w as usize, h: h as usize, px, solid: false });
    }
    let r = unsafe {
        (|| -> windows::core::Result<Bitmap> {
            let (f, fr, nw, nh) = open(b)?;
            let mut src: IWICBitmapSource = fr.cast()?;
            if (nw, nh) != (w, h) {
                // Straight on the frame: a photo is then only unpacked at half or a quarter size.
                let sc = f.CreateBitmapScaler()?;
                sc.Initialize(&src, w, h, if nw > w { WICBitmapInterpolationModeFant } else { WICBitmapInterpolationModeLinear })?;
                src = sc.cast()?;
            }
            let c = f.CreateFormatConverter()?;
            c.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            let mut px = vec![0u32; (w * h) as usize];
            let bytes = std::slice::from_raw_parts_mut(px.as_mut_ptr().cast::<u8>(), px.len() * 4);
            c.CopyPixels(std::ptr::null(), w * 4, bytes)?;
            let solid = px.iter().all(|p| p >> 24 == 255);
            Ok(Bitmap { w: w as usize, h: h as usize, px, solid })
        })()
    };
    r.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture inside a picture may come as data, never from a file.
    #[test]
    fn an_svg_opens_no_files() {
        let dir = std::env::temp_dir().join(format!("press-svg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let inner = "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><rect width='8' height='8' fill='#f00'/></svg>";
        std::fs::write(dir.join("in.svg"), inner).unwrap();
        let shown = |href: &str| {
            let s = format!("<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='8' height='8'><image width='8' height='8' xlink:href=\"{href}\"/></svg>");
            decode(s.as_bytes(), 8, 8).unwrap().px.iter().any(|p| *p != 0)
        };
        let file = dir.join("in.svg").display().to_string();
        let r = (shown(&file), shown(&file.replace('\\', "/")), shown(&format!("data:image/svg+xml,{}", inner.replace('#', "%23").replace('<', "%3C").replace('>', "%3E"))));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(r, (false, false, true));
    }
}
