//! Loading and decoding external raster images (PNG, JPEG, WebP, BMP), SVG,
//! and PDF pages for use as floor-plan underlays (#40).

use std::{fs, io::Cursor, path::Path, process::Command};

use base64::Engine as _;
use image::ImageFormat;
use resvg::{tiny_skia, usvg};

/// Decoded underlay pixels ready for GPU texture upload and optional embedded
/// PNG storage, plus extracted normalized vector segments (`[0..1, 0..1]`) for
/// direct CAD OSNAP snapping on vector PDF / SVG underlays.
pub struct DecodedUnderlay {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub png_base64: String,
    pub vector_segments: Vec<([f64; 2], [f64; 2])>,
}

const MAX_UNDERLAY_SIDE: u32 = 2400;
const MAX_DECODE_SIDE: u32 = 16_384;
const MAX_DECODE_BYTES: u64 = 256 << 20;
const MAX_UNDERLAY_SEGMENTS: usize = 4096;

fn decode_bounded_raster(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| format!("Formato de imagem inválido: {error}"))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    // Resizing happens after decoding. Bound the source allocation as well as
    // the final texture so a tiny compressed image cannot exhaust the process.
    let decoder = reader
        .into_decoder()
        .map_err(|error| format!("Formato de imagem não suportado ou corrompido: {error}"))?;
    let (width, height) = image::ImageDecoder::dimensions(&decoder);
    if u64::from(width) * u64::from(height) * 4 > MAX_DECODE_BYTES {
        return Err("A imagem descomprimida excede o limite de memória para fundos.".to_owned());
    }
    image::DynamicImage::from_decoder(decoder)
        .map_err(|error| format!("Não foi possível decodificar a imagem: {error}"))
}

/// Loads an image (PNG, JPEG, WebP, BMP), SVG, or PDF (specific 1-based page)
/// from disk and returns straight RGBA pixels plus a compact embedded PNG.
pub fn load_underlay_file(path: &Path, pdf_page: u32) -> Result<DecodedUnderlay, String> {
    let budget = crate::io::memory::MemoryBudget::for_file(
        path,
        crate::io::memory::UNDERLAY_FACTOR,
        crate::io::memory::MAX_UNDERLAY_FALLBACK_BYTES,
    )?;
    budget.check()?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "pdf" {
        let pdf_bytes = fs::read(path).unwrap_or_default();
        let vector_segments = extract_pdf_vector_segments(&pdf_bytes);
        let png_bytes = rasterize_pdf_page(path, pdf_page.max(1))?;
        let mut decoded = decode_raster_bytes(&png_bytes)?;
        decoded.vector_segments = vector_segments;
        return Ok(decoded);
    }
    let bytes = fs::read(path)
        .map_err(|error| format!("Não foi possível ler o arquivo de fundo: {error}"))?;
    if ext == "svg" {
        return decode_svg_bytes(&bytes);
    }
    decode_raster_bytes(&bytes)
}

/// Decodes a base64-encoded PNG (embedded inside a saved `.trazo` file) into
/// straight RGBA pixels.
pub fn decode_embedded_png(base64_str: &str) -> Result<(u32, u32, Vec<u8>), String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(base64_str.trim())
        .map_err(|error| format!("Imagem embutida inválida: {error}"))?;
    let img = decode_bounded_raster(&bytes)?.to_rgba8();
    let (w, h) = img.dimensions();
    Ok((w, h, img.into_raw()))
}

/// Decodes PNG, JPEG, WebP, or BMP bytes, downscaling gently if wider than
/// `MAX_UNDERLAY_SIDE`, and produces a normalized embedded PNG representation.
pub fn decode_raster_bytes(bytes: &[u8]) -> Result<DecodedUnderlay, String> {
    let mut img = decode_bounded_raster(bytes)?;
    if img.width() > MAX_UNDERLAY_SIDE || img.height() > MAX_UNDERLAY_SIDE {
        img = img.resize(
            MAX_UNDERLAY_SIDE,
            MAX_UNDERLAY_SIDE,
            image::imageops::FilterType::Triangle,
        );
    }
    let rgba_img = img.to_rgba8();
    let (width, height) = rgba_img.dimensions();
    let mut png_buf = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(rgba_img.clone())
        .write_to(&mut png_buf, ImageFormat::Png)
        .map_err(|error| format!("Não foi possível comprimir a imagem de fundo: {error}"))?;
    let png_base64 = base64::engine::general_purpose::STANDARD.encode(png_buf.into_inner());
    Ok(DecodedUnderlay {
        width,
        height,
        rgba: rgba_img.into_raw(),
        png_base64,
        vector_segments: Vec::new(),
    })
}

#[cfg(test)]
mod decode_tests {
    use super::*;

    #[test]
    fn oversized_raster_headers_are_refused_before_pixel_allocation() {
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1, 1)
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        let mut bytes = png.into_inner();
        for (width, height) in [(MAX_DECODE_SIDE + 1, 1_u32), (10_000_u32, 10_000_u32)] {
            bytes[16..20].copy_from_slice(&width.to_be_bytes());
            bytes[20..24].copy_from_slice(&height.to_be_bytes());
            let mut crc = flate2::Crc::new();
            crc.update(&bytes[12..29]);
            bytes[29..33].copy_from_slice(&crc.sum().to_be_bytes());
            assert_eq!(
                image::ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png)
                    .into_dimensions()
                    .unwrap(),
                (width, height)
            );
            let error = decode_raster_bytes(&bytes).err().unwrap();
            assert!(
                error.contains("limit"),
                "expected refusal before decoding: {error}"
            );
            let embedded = base64::engine::general_purpose::STANDARD.encode(&bytes);
            let error = decode_embedded_png(&embedded).unwrap_err();
            assert!(
                error.contains("limit"),
                "expected refusal before decoding: {error}"
            );
        }
    }
}

fn decode_svg_bytes(bytes: &[u8]) -> Result<DecodedUnderlay, String> {
    let options = crate::io::export::resvg_options();
    let tree = usvg::Tree::from_data(bytes, &options)
        .map_err(|error| format!("SVG de fundo inválido: {error}"))?;
    let size = tree.size();
    let max_dim = size.width().max(size.height()).max(1.0);
    let scale = (1600.0 / max_dim).min(2.0);
    let w = (size.width() * scale)
        .round()
        .clamp(16.0, MAX_UNDERLAY_SIDE as f32) as u32;
    let h = (size.height() * scale)
        .round()
        .clamp(16.0, MAX_UNDERLAY_SIDE as f32) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(w, h)
        .ok_or_else(|| "Não foi possível rasterizar o SVG de fundo.".to_owned())?;
    pixmap.fill(tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(
            w as f32 / size.width().max(1.0),
            h as f32 / size.height().max(1.0),
        ),
        &mut pixmap.as_mut(),
    );
    let vector_segments = extract_svg_vector_segments(&tree);
    let png = pixmap
        .encode_png()
        .map_err(|error| format!("Falha ao codificar SVG de fundo: {error}"))?;
    let mut decoded = decode_raster_bytes(&png)?;
    decoded.vector_segments = vector_segments;
    Ok(decoded)
}

/// Walks a parsed `usvg::Tree` and extracts normalized `[0..1, 0..1]` vector
/// line segments so users can snap directly to SVG underlay geometry.
fn extract_svg_vector_segments(tree: &usvg::Tree) -> Vec<([f64; 2], [f64; 2])> {
    let size = tree.size();
    let w = f64::from(size.width()).max(1.0);
    let h = f64::from(size.height()).max(1.0);
    let mut out = Vec::new();
    fn visit(group: &usvg::Group, w: f64, h: f64, out: &mut Vec<([f64; 2], [f64; 2])>) {
        for node in group.children() {
            if out.len() >= MAX_UNDERLAY_SEGMENTS {
                return;
            }
            match node {
                usvg::Node::Group(sub) => visit(sub, w, h, out),
                usvg::Node::Path(path) => {
                    let t = path.abs_transform();
                    let map = |x: f32, y: f32| -> [f64; 2] {
                        let px = f64::from(t.sx * x + t.kx * y + t.tx);
                        let py = f64::from(t.ky * x + t.sy * y + t.ty);
                        [(px / w).clamp(0.0, 1.0), (py / h).clamp(0.0, 1.0)]
                    };
                    let mut start: Option<[f64; 2]> = None;
                    let mut cur: Option<[f64; 2]> = None;
                    for seg in path.data().segments() {
                        if out.len() >= MAX_UNDERLAY_SEGMENTS {
                            break;
                        }
                        match seg {
                            tiny_skia::PathSegment::MoveTo(p) => {
                                let uv = map(p.x, p.y);
                                start = Some(uv);
                                cur = Some(uv);
                            }
                            tiny_skia::PathSegment::LineTo(p) => {
                                let uv = map(p.x, p.y);
                                if let Some(prev) = cur
                                    && (prev[0] - uv[0]).hypot(prev[1] - uv[1]) > 1e-5
                                {
                                    out.push((prev, uv));
                                }
                                cur = Some(uv);
                            }
                            tiny_skia::PathSegment::Close => {
                                if let (Some(prev), Some(s)) = (cur, start)
                                    && (prev[0] - s[0]).hypot(prev[1] - s[1]) > 1e-5
                                {
                                    out.push((prev, s));
                                }
                                cur = start;
                            }
                            tiny_skia::PathSegment::QuadTo(_, p)
                            | tiny_skia::PathSegment::CubicTo(_, _, p) => {
                                let uv = map(p.x, p.y);
                                if let Some(prev) = cur
                                    && (prev[0] - uv[0]).hypot(prev[1] - uv[1]) > 1e-5
                                {
                                    out.push((prev, uv));
                                }
                                cur = Some(uv);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    visit(tree.root(), w, h, &mut out);
    out
}

/// Pure-Rust vector geometry extractor for PDF underlays: parses `/MediaBox`
/// and uncompressed or `FlateDecode`-compressed PDF content streams to extract
/// normalized `[0..1, 0..1]` line segments (`m`, `l`, `re`, `h`) for OSNAP.
pub fn extract_pdf_vector_segments(pdf_bytes: &[u8]) -> Vec<([f64; 2], [f64; 2])> {
    if !pdf_bytes.starts_with(b"%PDF-") {
        return Vec::new();
    }
    // 1) Extract first /MediaBox [x0 y0 x1 y1] (in PDF points, Y-up).
    let text_lossy = String::from_utf8_lossy(pdf_bytes);
    let (mb_x0, mb_y0, mb_w, mb_h) =
        parse_pdf_media_box(&text_lossy).unwrap_or((0.0, 0.0, 595.0, 842.0));

    // 2) Scan every `stream ... endstream` block and decode FlateDecode when zlib-compressed.
    let mut raw_segments: Vec<([f64; 2], [f64; 2])> = Vec::new();
    let mut pos = 0usize;
    while pos < pdf_bytes.len() && raw_segments.len() < MAX_UNDERLAY_SEGMENTS {
        let Some(rel_start) = find_bytes(&pdf_bytes[pos..], b"stream") else {
            break;
        };
        let mut s_start = pos + rel_start + 6;
        if s_start < pdf_bytes.len() && pdf_bytes[s_start] == b'\r' {
            s_start += 1;
        }
        if s_start < pdf_bytes.len() && pdf_bytes[s_start] == b'\n' {
            s_start += 1;
        }
        let Some(rel_end) = find_bytes(&pdf_bytes[s_start..], b"endstream") else {
            break;
        };
        let s_end = s_start + rel_end;
        let stream_slice = &pdf_bytes[s_start..s_end];
        pos = s_end + 9;

        // Try zlib inflate first (FlateDecode); if not zlib, treat as plain content stream.
        let decoded_buf: Vec<u8>;
        let content_bytes = {
            use std::io::Read;
            let mut decoder = flate2::read::ZlibDecoder::new(stream_slice);
            let mut out = Vec::new();
            if decoder.read_to_end(&mut out).is_ok() && !out.is_empty() {
                decoded_buf = out;
                decoded_buf.as_slice()
            } else {
                stream_slice
            }
        };
        if let Ok(content) = std::str::from_utf8(content_bytes) {
            parse_pdf_content_ops(content, mb_x0, mb_y0, mb_w, mb_h, &mut raw_segments);
        }
    }
    raw_segments
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn parse_pdf_media_box(text: &str) -> Option<(f64, f64, f64, f64)> {
    let idx = text.find("/MediaBox")?;
    let rest = &text[idx + 9..];
    let open = rest.find('[')?;
    let close = rest[open..].find(']')?;
    let nums: Vec<f64> = rest[open + 1..open + close]
        .split_whitespace()
        .filter_map(|t| t.parse::<f64>().ok())
        .collect();
    if nums.len() >= 4 {
        let w = (nums[2] - nums[0]).abs().max(1.0);
        let h = (nums[3] - nums[1]).abs().max(1.0);
        Some((nums[0].min(nums[2]), nums[1].min(nums[3]), w, h))
    } else {
        None
    }
}

fn parse_pdf_content_ops(
    content: &str,
    mb_x0: f64,
    mb_y0: f64,
    mb_w: f64,
    mb_h: f64,
    out: &mut Vec<([f64; 2], [f64; 2])>,
) {
    let mut stack: Vec<f64> = Vec::new();
    let mut start_pt: Option<[f64; 2]> = None;
    let mut cur_pt: Option<[f64; 2]> = None;
    let to_uv = |x: f64, y: f64| -> [f64; 2] {
        let u = ((x - mb_x0) / mb_w).clamp(0.0, 1.0);
        // PDF is Y-up, Trazo underlay UV is Y-down from top-left.
        let v = (1.0 - (y - mb_y0) / mb_h).clamp(0.0, 1.0);
        [u, v]
    };

    for tok in content.split_whitespace() {
        if out.len() >= MAX_UNDERLAY_SEGMENTS {
            break;
        }
        if let Ok(num) = tok.parse::<f64>()
            && num.is_finite()
        {
            stack.push(num);
            continue;
        }
        match tok {
            "m" if stack.len() >= 2 => {
                let y = stack.pop().unwrap_or(0.0);
                let x = stack.pop().unwrap_or(0.0);
                let uv = to_uv(x, y);
                start_pt = Some(uv);
                cur_pt = Some(uv);
            }
            "l" if stack.len() >= 2 => {
                let y = stack.pop().unwrap_or(0.0);
                let x = stack.pop().unwrap_or(0.0);
                let uv = to_uv(x, y);
                if let Some(prev) = cur_pt
                    && (prev[0] - uv[0]).hypot(prev[1] - uv[1]) > 1e-5
                {
                    out.push((prev, uv));
                }
                cur_pt = Some(uv);
            }
            "h" => {
                if let (Some(prev), Some(s)) = (cur_pt, start_pt)
                    && (prev[0] - s[0]).hypot(prev[1] - s[1]) > 1e-5
                {
                    out.push((prev, s));
                }
                cur_pt = start_pt;
            }
            "re" if stack.len() >= 4 => {
                let rh = stack.pop().unwrap_or(0.0);
                let rw = stack.pop().unwrap_or(0.0);
                let ry = stack.pop().unwrap_or(0.0);
                let rx = stack.pop().unwrap_or(0.0);
                let p0 = to_uv(rx, ry);
                let p1 = to_uv(rx + rw, ry);
                let p2 = to_uv(rx + rw, ry + rh);
                let p3 = to_uv(rx, ry + rh);
                for (a, b) in [(p0, p1), (p1, p2), (p2, p3), (p3, p0)] {
                    if (a[0] - b[0]).hypot(a[1] - b[1]) > 1e-5 && out.len() < MAX_UNDERLAY_SEGMENTS
                    {
                        out.push((a, b));
                    }
                }
            }
            _ => {}
        }
        stack.clear();
    }
}

/// Rasterizes a single 1-based page of a PDF file into PNG bytes using
/// available system renderers (Poppler `pdftoppm`, MuPDF `mutool`, Ghostscript
/// `gs`/`gswin64c`, or native Windows WinRT `Windows.Data.Pdf`).
fn rasterize_pdf_page(pdf_path: &Path, page: u32) -> Result<Vec<u8>, String> {
    let dir = std::env::temp_dir().join(format!(
        "trazo-pdf-underlay-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir)
        .map_err(|error| format!("Não foi possível preparar pasta temporária de PDF: {error}"))?;
    let out_png = dir.join("page.png");

    // 1) Try pdftoppm (Poppler) — fast and crisp on Linux, macOS and Windows.
    let prefix = dir.join("out");
    if let Ok(status) = Command::new("pdftoppm")
        .args([
            "-png",
            "-r",
            "150",
            "-singlefile",
            "-f",
            &page.to_string(),
            "-l",
            &page.to_string(),
        ])
        .arg(pdf_path)
        .arg(&prefix)
        .status()
        && status.success()
    {
        let candidate = dir.join("out.png");
        if let Ok(bytes) = fs::read(&candidate) {
            let _ = fs::remove_dir_all(&dir);
            return Ok(bytes);
        }
    }

    // 2) Try mutool (MuPDF).
    if let Ok(status) = Command::new("mutool")
        .args(["draw", "-r", "150", "-o"])
        .arg(&out_png)
        .arg(pdf_path)
        .arg(page.to_string())
        .status()
        && status.success()
        && let Ok(bytes) = fs::read(&out_png)
    {
        let _ = fs::remove_dir_all(&dir);
        return Ok(bytes);
    }

    // 3) Try Ghostscript (gs / gswin64c).
    for gs_bin in ["gswin64c", "gswin32c", "gs"] {
        if let Ok(status) = Command::new(gs_bin)
            .args([
                "-dNOPAUSE",
                "-dBATCH",
                "-sDEVICE=png16m",
                "-r150",
                &format!("-dFirstPage={page}"),
                &format!("-dLastPage={page}"),
                &format!("-sOutputFile={}", out_png.display()),
            ])
            .arg(pdf_path)
            .status()
            && status.success()
            && let Ok(bytes) = fs::read(&out_png)
        {
            let _ = fs::remove_dir_all(&dir);
            return Ok(bytes);
        }
    }

    // 4) On Windows, use built-in WinRT Windows.Data.Pdf.PdfDocument (no external tools required).
    #[cfg(target_os = "windows")]
    {
        if let Ok(bytes) = rasterize_pdf_winrt(pdf_path, page, &out_png) {
            let _ = fs::remove_dir_all(&dir);
            return Ok(bytes);
        }
    }

    let _ = fs::remove_dir_all(&dir);
    Err("Não foi possível converter a página do PDF em imagem. Instale Poppler (pdftoppm), Ghostscript ou exporte a página como PNG/JPG.".to_owned())
}

#[cfg(any(target_os = "windows", test))]
fn strip_windows_verbatim_prefix(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        path.to_owned()
    }
}

#[cfg(target_os = "windows")]
fn rasterize_pdf_winrt(pdf_path: &Path, page: u32, out_png: &Path) -> Result<Vec<u8>, String> {
    let abs_pdf = fs::canonicalize(pdf_path).unwrap_or_else(|_| pdf_path.to_path_buf());
    let pdf_str = strip_windows_verbatim_prefix(&abs_pdf.to_string_lossy());
    let zero_based = page.saturating_sub(1);
    let script = format!(
        "Add-Type -AssemblyName System.Runtime.WindowsRuntime\n\
         $asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {{ $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' }})[0]\n\
         $asTaskAction = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {{ $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncAction' }})[0]\n\
         function Await($op, $type) {{ $t = $asTaskGeneric.MakeGenericMethod($type).Invoke($null, @($op)); $t.Wait(); return $t.Result }}\n\
         function AwaitAction($op) {{ $t = $asTaskAction.Invoke($null, @($op)); $t.Wait() }}\n\
         $null = [Windows.Storage.StorageFile, Windows.Storage, ContentType=WindowsRuntime]\n\
         $null = [Windows.Data.Pdf.PdfDocument, Windows.Data.Pdf, ContentType=WindowsRuntime]\n\
         $null = [Windows.Storage.Streams.InMemoryRandomAccessStream, Windows.Storage.Streams, ContentType=WindowsRuntime]\n\
         $null = [Windows.Storage.Streams.DataReader, Windows.Storage.Streams, ContentType=WindowsRuntime]\n\
         $file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($env:TRAZO_PDF_PATH)) ([Windows.Storage.StorageFile])\n\
         $pdf = Await ([Windows.Data.Pdf.PdfDocument]::LoadFromFileAsync($file)) ([Windows.Data.Pdf.PdfDocument])\n\
         $idx = [Math]::Min({zero_based}, [int]$pdf.PageCount - 1)\n\
         $pg = $pdf.GetPage([uint32]$idx)\n\
         $opts = New-Object Windows.Data.Pdf.PdfPageRenderOptions\n\
         $opts.DestinationWidth = [uint32][Math]::Min(2000, [Math]::Max(800, $pg.Size.Width * 2))\n\
         $stream = New-Object Windows.Storage.Streams.InMemoryRandomAccessStream\n\
         AwaitAction ($pg.RenderToStreamAsync($stream, $opts))\n\
         $reader = New-Object Windows.Storage.Streams.DataReader($stream.GetInputStreamAt(0))\n\
         $size = [uint32]$stream.Size\n\
         $null = Await ($reader.LoadAsync($size)) ([uint32])\n\
         $bytes = New-Object byte[] $size\n\
         $reader.ReadBytes($bytes)\n\
         [System.IO.File]::WriteAllBytes($env:TRAZO_OUT_PNG, $bytes)\n"
    );
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .env("TRAZO_PDF_PATH", &pdf_str)
        .env("TRAZO_OUT_PNG", out_png)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    fs::read(out_png).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_windows_verbatim_prefix_preserves_unc_shares() {
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\UNC\server\share\planta.pdf"),
            r"\\server\share\planta.pdf"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\C:\Users\Joao\planta.pdf"),
            r"C:\Users\Joao\planta.pdf"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(r"C:\plain\path.pdf"),
            r"C:\plain\path.pdf"
        );
    }

    #[test]
    fn decodes_png_and_round_trips_embedded_base64() {
        // Generate a tiny 4×2 valid PNG in memory.
        let mut pixmap = tiny_skia::Pixmap::new(4, 2).unwrap();
        pixmap.fill(tiny_skia::Color::from_rgba8(30, 111, 217, 255));
        let png_bytes = pixmap.encode_png().unwrap();

        let decoded = decode_raster_bytes(&png_bytes).unwrap();
        assert_eq!(decoded.width, 4);
        assert_eq!(decoded.height, 2);
        assert_eq!(decoded.rgba.len(), 4 * 2 * 4);
        assert!(!decoded.png_base64.is_empty());

        let (w, h, rgba) = decode_embedded_png(&decoded.png_base64).unwrap();
        assert_eq!((w, h), (4, 2));
        assert_eq!(rgba.len(), 4 * 2 * 4);
    }

    #[test]
    fn decodes_svg_underlay_to_rgba() {
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='200' height='100'><rect width='200' height='100' fill='#1d2836'/></svg>";
        let decoded = decode_svg_bytes(svg).unwrap();
        assert!(decoded.width >= 100);
        assert!(decoded.height >= 50);
        assert_eq!(
            decoded.rgba.len(),
            (decoded.width * decoded.height * 4) as usize
        );
        // SVG vector segments are extracted for OSNAP snapping!
        assert!(decoded.vector_segments.len() >= 4);
    }

    #[test]
    fn extracts_vector_segments_from_pdf_streams() {
        let pdf = b"%PDF-1.4\n1 0 obj << /Type /Page /MediaBox [0 0 200 100] >> endobj\n2 0 obj << /Length 42 >>\nstream\n20 20 m 180 20 l 180 80 l h S\nendstream\nendobj\n%%EOF";
        let segs = extract_pdf_vector_segments(pdf);
        assert_eq!(segs.len(), 3);
        // (20, 20) in 200x100 Y-up => u=0.1, v=0.8 in Y-down UV
        assert!((segs[0].0[0] - 0.1).abs() < 1e-6);
        assert!((segs[0].0[1] - 0.8).abs() < 1e-6);
        assert!((segs[0].1[0] - 0.9).abs() < 1e-6);
        assert!((segs[0].1[1] - 0.8).abs() < 1e-6);
    }
}
