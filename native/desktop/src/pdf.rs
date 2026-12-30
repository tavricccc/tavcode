//! Draws PDF pages with the reader Windows ships.

/// One page of a PDF as PNG bytes, and the number of pages. `page` counts from 0.
pub fn pdf_page(bytes: &[u8], page: u32) -> Result<(Vec<u8>, u32), String> {
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream};
    use windows::core::Result as WinResult;

    const WIDTH: f32 = 1600.0;
    const MAX_HEIGHT: f32 = 3200.0;

    let render = || -> WinResult<(Vec<u8>, u32)> {
        let source = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::CreateDataWriter(&source)?;
        writer.WriteBytes(bytes)?;
        writer.StoreAsync()?.join()?;
        writer.FlushAsync()?.join()?;
        writer.DetachStream()?;
        source.Seek(0)?;
        let document = PdfDocument::LoadFromStreamAsync(&source)?.join()?;
        let count = document.PageCount()?;
        let page = document.GetPage(page.min(count.saturating_sub(1)))?;
        let size = page.Size()?;
        let scale = (WIDTH / size.Width).min(MAX_HEIGHT / size.Height);
        let options = PdfPageRenderOptions::new()?;
        options.SetDestinationWidth((size.Width * scale) as u32)?;
        options.SetDestinationHeight((size.Height * scale) as u32)?;
        let target = InMemoryRandomAccessStream::new()?;
        page.RenderWithOptionsToStreamAsync(&target, &options)?.join()?;
        let len = target.Size()? as u32;
        let reader = DataReader::CreateDataReader(&target.GetInputStreamAt(0)?)?;
        reader.LoadAsync(len)?.join()?;
        let mut png = vec![0; len as usize];
        reader.ReadBytes(&mut png)?;
        Ok((png, count))
    };
    render().map_err(|e| {
        // ERROR_WRONG_PASSWORD
        if e.code().0 as u32 == 0x8007_052B {
            "這份 PDF 有密碼，無法預覽".to_string()
        } else {
            format!("無法讀取 PDF：{}", e.message())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_a_pdf_page() {
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for body in [
            "<</Type/Catalog/Pages 2 0 R>>",
            "<</Type/Pages/Kids[3 0 R]/Count 1>>",
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]>>",
        ] {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj{body}endobj\n", offsets.len()));
        }
        let xref = pdf.len();
        pdf.push_str("xref\n0 4\n0000000000 65535 f \n");
        for at in &offsets {
            pdf.push_str(&format!("{at:010} 00000 n \n"));
        }
        pdf.push_str(&format!("trailer<</Size 4/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF"));
        let (png, pages) = pdf_page(pdf.as_bytes(), 0).unwrap();
        assert_eq!(pages, 1);
        let image = image::load_from_memory(&png).unwrap();
        // Windows multiplies the size by the display scale.
        assert!(image.width() >= 1600 && image.width() == image.height() * 2);
        assert!(pdf_page(b"not a pdf", 0).is_err());
    }
}
