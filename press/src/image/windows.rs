//! Pictures decoded by Windows.

use windows::core::Interface;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

use super::Bitmap;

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

pub fn size(b: &[u8]) -> Option<(u32, u32)> {
    open(b).ok().map(|x| (x.2, x.3))
}

pub fn decode(b: &[u8], w: u32, h: u32) -> Option<Bitmap> {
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
