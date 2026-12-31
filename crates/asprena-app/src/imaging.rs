//! Reading PNG / JPEG pictures and writing PNG, with Windows' own WIC (no image crate).
//!
//! Decoding is Windows only. Writing a PNG works everywhere: WIC on Windows, and a small
//! uncompressed writer elsewhere (only the examples and the CPU renderer's debug dump
//! use it there).

/// A decoded picture: RGBA, 8 bits per channel, not premultiplied, rows packed.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Refuse a picture before its pixels are decoded.
#[derive(Clone, Copy)]
pub struct Limits {
    /// Longest allowed side of the stored picture.
    pub max_side: u32,
    /// Most bytes the full-size RGBA picture may take.
    pub max_bytes: u64,
}

/// The size of the result.
#[derive(Clone, Copy)]
pub enum Fit {
    /// Exactly this size (the picture is stretched).
    Exact(u32, u32),
    /// As large as fits in this box, keeping the shape (scales up too).
    Within(u32, u32),
    /// Made smaller to fit in this box when larger, keeping the shape; never scaled up.
    Shrink(u32, u32),
}

impl Fit {
    fn size(self, w: u32, h: u32) -> (u32, u32) {
        match self {
            Fit::Exact(nw, nh) => (nw.max(1), nh.max(1)),
            Fit::Within(nw, nh) => within(w, h, nw, nh),
            Fit::Shrink(nw, nh) if w > nw || h > nh => within(w, h, nw, nh),
            Fit::Shrink(..) => (w, h),
        }
    }
}

/// The largest size with the shape of `w`×`h` that fits in `nw`×`nh`.
fn within(w: u32, h: u32, nw: u32, nh: u32) -> (u32, u32) {
    let (w, h, nw, nh) = (w.max(1) as u64, h.max(1) as u64, nw.max(1) as u64, nh.max(1) as u64);
    // Compare nw/w with nh/h without floats.
    let (rw, rh) = if nw * h <= nh * w {
        (nw, (h * nw + w / 2) / w)
    } else {
        ((w * nh + h / 2) / h, nh)
    };
    (rw.clamp(1, u32::MAX as u64) as u32, rh.clamp(1, u32::MAX as u64) as u32)
}

#[cfg(windows)]
pub use win::{decode_bytes, decode_file};

/// Writes `rgba` (width×height, rows packed) as a PNG file.
pub fn save_png(path: &std::path::Path, width: u32, height: u32, rgba: &[u8]) -> anyhow::Result<()> {
    anyhow::ensure!(
        rgba.len() as u64 == width as u64 * height as u64 * 4 && width > 0 && height > 0,
        "picture size does not match its pixels"
    );
    #[cfg(windows)]
    {
        win::save_png(path, width, height, rgba)
    }
    #[cfg(not(windows))]
    {
        std::fs::write(path, plain_png(width, height, rgba))?;
        Ok(())
    }
}

#[cfg(windows)]
mod win {
    use super::{Fit, Image, Limits};
    use windows::core::{GUID, HSTRING};
    use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::StructuredStorage::IPropertyBag2;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };

    /// COM on this thread for as long as it lives. A thread that already has COM keeps
    /// its own setting (WIC works in either kind).
    struct Com(bool);

    impl Com {
        fn new() -> Self {
            Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn factory() -> Result<IWICImagingFactory, String> {
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.map_err(|e| e.to_string())
    }

    /// A PNG or JPEG file.
    pub fn decode_file(path: &std::path::Path, limits: Limits, fit: Fit) -> Result<Image, String> {
        let _com = Com::new();
        let f = factory()?;
        let decoder = unsafe {
            f.CreateDecoderFromFilename(
                &HSTRING::from(path.as_os_str()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
        }
        .map_err(|e| e.to_string())?;
        decode(&f, &decoder, limits, fit)
    }

    /// A PNG or JPEG file's bytes.
    pub fn decode_bytes(bytes: &[u8], limits: Limits, fit: Fit) -> Result<Image, String> {
        let _com = Com::new();
        let f = factory()?;
        let stream = unsafe { f.CreateStream() }.map_err(|e| e.to_string())?;
        unsafe { stream.InitializeFromMemory(bytes) }.map_err(|e| e.to_string())?;
        let decoder = unsafe { f.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand) }
            .map_err(|e| e.to_string())?;
        decode(&f, &decoder, limits, fit)
    }

    fn decode(f: &IWICImagingFactory, decoder: &IWICBitmapDecoder, limits: Limits, fit: Fit) -> Result<Image, String> {
        // Only the two formats Asprena reads (Windows has more decoders).
        let format = unsafe { decoder.GetContainerFormat() }.map_err(|e| e.to_string())?;
        if format != GUID_ContainerFormatPng && format != GUID_ContainerFormatJpeg {
            return Err("not a PNG or JPEG file".into());
        }
        let frame = unsafe { decoder.GetFrame(0) }.map_err(|e| e.to_string())?;
        let (mut w, mut h) = (0u32, 0u32);
        unsafe { frame.GetSize(&mut w, &mut h) }.map_err(|e| e.to_string())?;
        // WIC reads the pixels only when they are copied out, so this check comes first.
        if w == 0 || h == 0 {
            return Err("empty picture".into());
        }
        if w > limits.max_side || h > limits.max_side || w as u64 * h as u64 * 4 > limits.max_bytes {
            return Err(format!("picture too large ({w}×{h})"));
        }
        let conv = unsafe { f.CreateFormatConverter() }.map_err(|e| e.to_string())?;
        unsafe {
            conv.Initialize(
                &frame,
                &GUID_WICPixelFormat32bppBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
        }
        .map_err(|e| e.to_string())?;
        let (nw, nh) = fit.size(w, h);
        let source: IWICBitmapSource = if (nw, nh) == (w, h) {
            conv.into()
        } else {
            let scaler = unsafe { f.CreateBitmapScaler() }.map_err(|e| e.to_string())?;
            // Fant averages the pixels it drops (smooth when shrinking); linear when growing.
            let mode = if nw < w || nh < h { WICBitmapInterpolationModeFant } else { WICBitmapInterpolationModeLinear };
            unsafe { scaler.Initialize(&conv, nw, nh, mode) }.map_err(|e| e.to_string())?;
            scaler.into()
        };
        // The fit size is the caller's, not the stored picture's, so the
        // limits above do not bound it: refuse sizes whose stride or byte
        // count would wrap instead of truncating them into the copy.
        let stride = (nw as usize).checked_mul(4).ok_or("picture too large")?;
        let stride32 = u32::try_from(stride).map_err(|_| "picture too large")?;
        let bytes = stride.checked_mul(nh as usize).ok_or("picture too large")?;
        let mut px = vec![0u8; bytes];
        unsafe { source.CopyPixels(std::ptr::null(), stride32, &mut px) }.map_err(|e| e.to_string())?;
        for p in px.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        Ok(Image { width: nw, height: nh, rgba: px })
    }

    pub fn save_png(path: &std::path::Path, width: u32, height: u32, rgba: &[u8]) -> anyhow::Result<()> {
        let _com = Com::new();
        let f = factory().map_err(anyhow::Error::msg)?;
        let mut bgra = rgba.to_vec();
        for p in bgra.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        unsafe {
            let stream = f.CreateStream()?;
            stream.InitializeFromFilename(&HSTRING::from(path.as_os_str()), GENERIC_WRITE.0)?;
            let encoder = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut frame = None;
            let mut bag: Option<IPropertyBag2> = None;
            encoder.CreateNewFrame(&mut frame, &mut bag)?;
            let frame = frame.ok_or_else(|| anyhow::anyhow!("PNG encoder gave no frame"))?;
            frame.Initialize(bag.as_ref())?;
            frame.SetSize(width, height)?;
            let mut fmt: GUID = GUID_WICPixelFormat32bppBGRA;
            frame.SetPixelFormat(&mut fmt)?;
            anyhow::ensure!(fmt == GUID_WICPixelFormat32bppBGRA, "PNG encoder does not take 32-bit BGRA");
            let stride = width.checked_mul(4).ok_or_else(|| anyhow::anyhow!("picture too wide"))?;
            frame.WritePixels(height, stride, &bgra)?;
            frame.Commit()?;
            encoder.Commit()?;
        }
        Ok(())
    }
}

/// An uncompressed PNG (stored deflate blocks): no library needed.
#[cfg(any(not(windows), test))]
fn plain_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    fn crc32(parts: &[&[u8]]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for part in parts {
            for &b in *part {
                c ^= b as u32;
                for _ in 0..8 {
                    c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
                }
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&crc32(&[kind, data]).to_be_bytes());
    }
    // Each row starts with filter type 0 (none).
    let row = width as usize * 4;
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for line in rgba.chunks_exact(row) {
        raw.push(0);
        raw.extend_from_slice(line);
    }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = if raw.is_empty() { vec![&[][..]] } else { raw.chunks(65_535).collect() };
    for (i, b) in blocks.iter().enumerate() {
        z.push((i + 1 == blocks.len()) as u8);
        let len = b.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(b);
    }
    let (mut a, mut s) = (1u32, 0u32);
    for &b in &raw {
        a = (a + b as u32) % 65_521;
        s = (s + a) % 65_521;
    }
    z.extend_from_slice(&((s << 16) | a).to_be_bytes());

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8 bits, RGBA
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_sizes() {
        assert_eq!(Fit::Within(64, 64).size(128, 64), (64, 32));
        assert_eq!(Fit::Within(64, 64).size(16, 16), (64, 64));
        assert_eq!(Fit::Within(64, 64).size(10, 1000), (1, 64));
        assert_eq!(Fit::Exact(64, 64).size(300, 20), (64, 64));
        assert_eq!(Fit::Shrink(1024, 1024).size(800, 600), (800, 600));
        assert_eq!(Fit::Shrink(1024, 1024).size(4000, 3000), (1024, 768));
        assert_eq!(Fit::Shrink(1024, 1024).size(3000, 4000), (768, 1024));
    }

    #[test]
    fn plain_png_layout() {
        let png = plain_png(2, 1, &[255, 0, 0, 255, 0, 255, 0, 128]);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&png[12..16], b"IHDR");
        // IEND and its fixed CRC.
        assert_eq!(&png[png.len() - 12..], &[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82]);
    }
}
