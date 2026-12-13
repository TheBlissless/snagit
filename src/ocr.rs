use image::{imageops::FilterType, RgbaImage};
use windows::{
    core::{Error, Result},
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
};

/// Runs Windows OCR on the given image and returns the recognized text.
///
/// The WinRT work happens on a dedicated MTA-initialized thread so the caller
/// (the UI thread) can simply wait for the result.
pub fn recognize_text(img: &RgbaImage) -> Result<String> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Ok(String::new());
    }

    // Windows OCR is much more reliable on small crops when the text is
    // upscaled, since the engine expects a screenshot-like resolution.
    let scale: u32 = if w < 900 || h < 260 { 2 } else { 1 };
    let (source, out_w, out_h) = if scale > 1 {
        (
            image::imageops::resize(img, w * scale, h * scale, FilterType::Lanczos3),
            w * scale,
            h * scale,
        )
    } else {
        (img.clone(), w, h)
    };

    let mut bgra = Vec::with_capacity((out_w as usize) * (out_h as usize) * 4);
    for px in source.pixels() {
        bgra.push(px[2]);
        bgra.push(px[1]);
        bgra.push(px[0]);
        bgra.push(255);
    }

    std::thread::spawn(move || -> Result<String> {
        let _ = windows::core::init_mta();

        let writer = DataWriter::new()?;
        writer.WriteBytes(&bgra)?;
        let buffer = writer.DetachBuffer()?;

        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            out_w as i32,
            out_h as i32,
        )?;

        let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
        let result = engine.RecognizeAsync(&bitmap)?.join()?;
        Ok(result.Text()?.to_string_lossy())
    })
    .join()
    .map_err(|_| Error::from_thread())?
}
