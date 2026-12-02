//! Archival PDF (T-20): the pages of a sheet set as one PDF/A-2b file for
//! the city hall or the notary. It carries what the standard asks for: an
//! XMP metadata stream declaring PDF/A-2b, an sRGB output intent with its
//! ICC profile (built here, no file needed), a file identifier, embedded
//! fonts (svg2pdf embeds them) and one bookmark per sheet. It is written to
//! the standard but not checked by a validator (veraPDF) in the tests.

use std::collections::HashMap;

/// A big-endian s15Fixed16 number.
fn s15(value: f64) -> [u8; 4] {
    ((value * 65536.0).round() as i32).to_be_bytes()
}

fn pad4(data: &mut Vec<u8>) {
    while !data.len().is_multiple_of(4) {
        data.push(0);
    }
}

fn xyz_tag(x: f64, y: f64, z: f64) -> Vec<u8> {
    let mut tag = b"XYZ \0\0\0\0".to_vec();
    tag.extend_from_slice(&s15(x));
    tag.extend_from_slice(&s15(y));
    tag.extend_from_slice(&s15(z));
    tag
}

/// An ICC v2 display profile with the sRGB primaries (D50) and a 2.2
/// gamma curve: the output intent of the PDF/A.
pub fn srgb_icc_profile() -> Vec<u8> {
    let description = "sRGB (Trazo, gama 2,2)";
    let mut desc = b"desc\0\0\0\0".to_vec();
    desc.extend_from_slice(&(description.len() as u32 + 1).to_be_bytes());
    desc.extend_from_slice(description.as_bytes());
    desc.push(0);
    desc.extend_from_slice(&[0; 4]); // Unicode language
    desc.extend_from_slice(&[0; 4]); // Unicode count
    desc.extend_from_slice(&[0; 2]); // ScriptCode code
    desc.push(0); // ScriptCode count
    desc.extend_from_slice(&[0; 67]);
    let mut cprt = b"text\0\0\0\0".to_vec();
    cprt.extend_from_slice(b"Sem direitos reservados (CC0)\0");
    let mut curve = b"curv\0\0\0\0".to_vec();
    curve.extend_from_slice(&1u32.to_be_bytes());
    curve.extend_from_slice(&0x0233u16.to_be_bytes()); // 2.2 as u8Fixed8
    let tags: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"desc", desc),
        (b"cprt", cprt),
        (b"wtpt", xyz_tag(0.9642, 1.0, 0.8249)),
        (b"rXYZ", xyz_tag(0.4361, 0.2225, 0.0139)),
        (b"gXYZ", xyz_tag(0.3851, 0.7169, 0.0971)),
        (b"bXYZ", xyz_tag(0.1431, 0.0606, 0.7141)),
        (b"rTRC", curve.clone()),
        (b"gTRC", curve.clone()),
        (b"bTRC", curve),
    ];
    let table_len = 4 + 12 * tags.len();
    let mut data: Vec<u8> = Vec::new();
    let mut entries: Vec<u8> = (tags.len() as u32).to_be_bytes().to_vec();
    let mut offset = 128 + table_len;
    for (signature, body) in &tags {
        entries.extend_from_slice(*signature);
        entries.extend_from_slice(&(offset as u32).to_be_bytes());
        entries.extend_from_slice(&(body.len() as u32).to_be_bytes());
        data.extend_from_slice(body);
        pad4(&mut data);
        offset = 128 + table_len + data.len();
    }
    let size = 128 + table_len + data.len();
    let mut header = Vec::with_capacity(128);
    header.extend_from_slice(&(size as u32).to_be_bytes());
    header.extend_from_slice(&[0; 4]); // CMM
    header.extend_from_slice(&[0x02, 0x10, 0, 0]); // version 2.1
    header.extend_from_slice(b"mntr");
    header.extend_from_slice(b"RGB ");
    header.extend_from_slice(b"XYZ ");
    for part in [2026u16, 1, 1, 0, 0, 0] {
        header.extend_from_slice(&part.to_be_bytes());
    }
    header.extend_from_slice(b"acsp");
    header.extend_from_slice(&[0; 4]); // platform
    header.extend_from_slice(&[0; 4]); // flags
    header.extend_from_slice(&[0; 4]); // manufacturer
    header.extend_from_slice(&[0; 4]); // model
    header.extend_from_slice(&[0; 8]); // attributes
    header.extend_from_slice(&[0; 4]); // rendering intent
    header.extend_from_slice(&s15(0.9642));
    header.extend_from_slice(&s15(1.0));
    header.extend_from_slice(&s15(0.8249));
    header.extend_from_slice(&[0; 4]); // creator
    header.resize(128, 0);
    let mut profile = header;
    profile.extend_from_slice(&entries);
    profile.extend_from_slice(&data);
    profile
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The XMP packet declaring PDF/A-2b.
fn xmp(title: &str, date_iso: &str) -> String {
    let title = xml_escape(title);
    format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\" xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\"><dc:format>application/pdf</dc:format><dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{title}</rdf:li></rdf:Alt></dc:title><xmp:CreatorTool>Trazo</xmp:CreatorTool><xmp:CreateDate>{date_iso}</xmp:CreateDate><xmp:ModifyDate>{date_iso}</xmp:ModifyDate><pdf:Producer>Trazo (svg2pdf, pdf-writer)</pdf:Producer><pdfaid:part>2</pdfaid:part><pdfaid:conformance>B</pdfaid:conformance></rdf:Description></rdf:RDF></x:xmpmeta>\n<?xpacket end=\"w\"?>"
    )
}

/// Now as `2026-11-30T12:00:00Z` (UTC).
fn iso_now() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// SVG pages (with their bookmark titles) as one PDF/A-2b document.
pub fn pages_to_pdf_a(pages: &[(String, String)], title: &str) -> Result<Vec<u8>, String> {
    use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, TextStr, types::OutputIntentSubtype};
    if pages.is_empty() {
        return Err("Nenhuma página para o PDF/A.".to_owned());
    }
    let options = super::export::svg2pdf_options();
    let mut alloc = Ref::new(1);
    let catalog_id = alloc.bump();
    let tree_id = alloc.bump();
    let outline_id = alloc.bump();
    let metadata_id = alloc.bump();
    let icc_id = alloc.bump();
    let mut pdf = Pdf::new();
    let mut kids = Vec::new();
    let mut chunks = Vec::new();
    for (markup, _) in pages {
        let tree = svg2pdf::usvg::Tree::from_str(markup, &options).map_err(|e| e.to_string())?;
        let (chunk, svg_id) = svg2pdf::to_chunk(
            &tree,
            svg2pdf::ConversionOptions {
                pdfa: true,
                ..Default::default()
            },
        )
        .map_err(|e| e.to_string())?;
        let mut map = HashMap::new();
        let chunk = chunk.renumber(|old| *map.entry(old).or_insert_with(|| alloc.bump()));
        let svg_id = map[&svg_id];
        let (w, h) = (
            tree.size().width() * 72.0 / 96.0,
            tree.size().height() * 72.0 / 96.0,
        );
        let page_id = alloc.bump();
        let content_id = alloc.bump();
        kids.push((page_id, h));
        let mut page = pdf.page(page_id);
        page.media_box(Rect::new(0.0, 0.0, w, h));
        page.parent(tree_id);
        page.contents(content_id);
        page.resources().x_objects().pair(Name(b"S"), svg_id);
        page.finish();
        let mut content = Content::new();
        content
            .transform([w, 0.0, 0.0, h, 0.0, 0.0])
            .x_object(Name(b"S"));
        pdf.stream(content_id, &content.finish());
        chunks.push(chunk);
    }
    // One bookmark per sheet.
    let item_ids: Vec<Ref> = pages.iter().map(|_| alloc.bump()).collect();
    for (index, ((_, label), item)) in pages.iter().zip(&item_ids).enumerate() {
        let mut entry = pdf.outline_item(*item);
        entry.title(TextStr(label));
        entry.parent(outline_id);
        if index > 0 {
            entry.prev(item_ids[index - 1]);
        }
        if index + 1 < item_ids.len() {
            entry.next(item_ids[index + 1]);
        }
        let (page, height) = kids[index];
        entry.dest().page(page).xyz(0.0, height, None);
        entry.finish();
    }
    pdf.outline(outline_id)
        .first(item_ids[0])
        .last(item_ids[item_ids.len() - 1])
        .count(item_ids.len() as i32);

    let profile = srgb_icc_profile();
    pdf.icc_profile(icc_id, &profile).n(3);
    let packet = xmp(title, &iso_now());
    pdf.metadata(metadata_id, packet.as_bytes());
    let mut catalog = pdf.catalog(catalog_id);
    catalog.pages(tree_id);
    catalog.outlines(outline_id);
    catalog.metadata(metadata_id);
    catalog
        .output_intents()
        .push()
        .subtype(OutputIntentSubtype::PDFA)
        .output_condition_identifier(TextStr("sRGB"))
        .info(TextStr("sRGB IEC61966-2.1"))
        .dest_output_profile(icc_id);
    catalog.finish();
    pdf.pages(tree_id)
        .kids(kids.iter().map(|(id, _)| *id))
        .count(kids.len() as i32);
    for chunk in &chunks {
        pdf.extend(chunk);
    }
    // The file identifier PDF/A asks for: a digest of the title and time.
    let mut id = Vec::with_capacity(16);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in title.bytes().chain(packet.bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    id.extend_from_slice(&hash.to_be_bytes());
    id.extend_from_slice(&hash.rotate_left(17).to_be_bytes());
    pdf.set_file_id((id.clone(), id));
    Ok(pdf.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icc_profile_is_well_formed() {
        let profile = srgb_icc_profile();
        let size = u32::from_be_bytes([profile[0], profile[1], profile[2], profile[3]]) as usize;
        assert_eq!(size, profile.len());
        assert_eq!(&profile[36..40], b"acsp");
        assert_eq!(&profile[12..16], b"mntr");
        assert_eq!(&profile[16..20], b"RGB ");
        let count = u32::from_be_bytes([profile[128], profile[129], profile[130], profile[131]]);
        assert_eq!(count, 9);
        // Every tag lies inside the profile, 4-byte aligned.
        for index in 0..count as usize {
            let at = 132 + index * 12;
            let offset = u32::from_be_bytes(profile[at + 4..at + 8].try_into().unwrap()) as usize;
            let length = u32::from_be_bytes(profile[at + 8..at + 12].try_into().unwrap()) as usize;
            assert_eq!(offset % 4, 0);
            assert!(offset + length <= profile.len());
        }
        assert!(iso_now().ends_with('Z'));
    }

    #[test]
    fn the_pdf_a_declares_itself_with_metadata_intent_bookmarks_and_id() {
        let page = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"50\" viewBox=\"0 0 100 50\"><rect width=\"100\" height=\"50\" fill=\"#ffffff\"/><line x1=\"0\" y1=\"0\" x2=\"100\" y2=\"50\" stroke=\"#000000\"/></svg>";
        let pdf = pages_to_pdf_a(
            &[
                (page.to_owned(), "01/02 Planta".to_owned()),
                (page.to_owned(), "02/02 Cortes".to_owned()),
            ],
            "Casa & quintal",
        )
        .unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1.7"));
        assert!(text.contains("<pdfaid:part>2</pdfaid:part>"));
        assert!(text.contains("<pdfaid:conformance>B</pdfaid:conformance>"));
        assert!(text.contains("Casa &amp; quintal"));
        assert!(text.contains("/GTS_PDFA1"));
        assert!(text.contains("/OutputIntents"));
        assert!(text.contains("/Outlines"));
        assert!(text.contains("/ID"));
        assert!(pages_to_pdf_a(&[], "x").is_err());

        // Real scaled sheet with text and semi-transparent elements also converts in PDF/A mode.
        let mut project = crate::domain::model::Project::default();
        let _ = project.add_room(
            crate::domain::geometry::Point::new(0.0, 0.0),
            crate::domain::geometry::Point::new(4.0, 3.0),
            "Sala",
        );
        let sheet_svg = crate::io::export::sheet::scaled_sheet_svg(&project);
        let sheet_pdf = pages_to_pdf_a(&[(sheet_svg, "01/01 Planta".to_owned())], "Casa").unwrap();
        assert!(sheet_pdf.starts_with(b"%PDF-1.7"));
    }
}
