//! Vector PDF rendering from SVG markup.

use std::collections::HashMap;

use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, Str, TextStr};
use svg2pdf::usvg::{Options, Tree};

/// One toggleable PDF layer (Optional Content Group / OCG) rendered from SVG.
pub struct PdfLayerSpec<'a> {
    pub name: &'a str,
    pub visible: bool,
    pub svg_markup: &'a str,
}

/// Summary of font descriptors and embedded font streams found in a vector PDF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontAudit {
    pub font_descriptors: usize,
    pub embedded_font_streams: usize,
    pub all_embedded: bool,
}

/// Inspects raw PDF bytes to verify that every `/FontDescriptor` carries an
/// embedded font stream (`/FontFile`, `/FontFile2`, or `/FontFile3`).
pub fn verify_embedded_fonts(pdf_bytes: &[u8]) -> FontAudit {
    let text = String::from_utf8_lossy(pdf_bytes);
    let font_descriptors = text.matches("/FontDescriptor").count();
    let embedded_font_streams = text.matches("/FontFile").count();
    FontAudit {
        font_descriptors,
        embedded_font_streams,
        all_embedded: embedded_font_streams >= font_descriptors,
    }
}

/// Renders multiple SVG layers into a single vector PDF page where each layer
/// is wrapped in a genuine PDF 1.5 Optional Content Group (`/OCG`) so viewers
/// (Acrobat, Bluebeam, Foxit, etc.) can toggle individual Trazo layers.
pub fn layered_svg_to_pdf(
    layers: &[PdfLayerSpec<'_>],
    options: &Options<'_>,
) -> Result<Vec<u8>, String> {
    if layers.is_empty() {
        return Err("Nenhuma camada fornecida para exportação PDF em camadas.".to_owned());
    }
    let mut alloc = Ref::new(1);
    let catalog_id = alloc.bump();
    let tree_id = alloc.bump();
    let page_id = alloc.bump();
    let content_id = alloc.bump();
    let mut pdf = Pdf::new();

    let mut page_w = 0.0_f32;
    let mut page_h = 0.0_f32;
    let mut chunks = Vec::new();
    let mut layer_entries: Vec<(Ref, Ref, String, String, bool)> = Vec::new();

    for (idx, layer) in layers.iter().enumerate() {
        let tree = Tree::from_str(layer.svg_markup, options).map_err(|e| e.to_string())?;
        let (w, h) = (
            tree.size().width() * 72.0 / 96.0,
            tree.size().height() * 72.0 / 96.0,
        );
        if idx == 0 {
            page_w = w.max(1.0);
            page_h = h.max(1.0);
        }
        let (chunk, svg_id) = svg2pdf::to_chunk(&tree, svg2pdf::ConversionOptions::default())
            .map_err(|e| e.to_string())?;
        let mut map = HashMap::new();
        let chunk = chunk.renumber(|old| *map.entry(old).or_insert_with(|| alloc.bump()));
        let svg_id = map[&svg_id];
        let ocg_id = alloc.bump();
        {
            let mut ocg = pdf.indirect(ocg_id).dict();
            ocg.pair(Name(b"Type"), Name(b"OCG"));
            ocg.pair(Name(b"Name"), TextStr(layer.name));
        }
        chunks.push(chunk);
        layer_entries.push((
            ocg_id,
            svg_id,
            format!("L{idx}"),
            format!("S{idx}"),
            layer.visible,
        ));
    }

    let mut page = pdf.page(page_id);
    page.media_box(Rect::new(0.0, 0.0, page_w, page_h));
    page.parent(tree_id);
    page.contents(content_id);
    {
        let mut resources = page.resources();
        {
            let mut xobjs = resources.x_objects();
            for (_, svg_id, _, sname, _) in &layer_entries {
                xobjs.pair(Name(sname.as_bytes()), *svg_id);
            }
        }
        {
            let mut props = resources.insert(Name(b"Properties")).dict();
            for (ocg_id, _, lname, _, _) in &layer_entries {
                props.pair(Name(lname.as_bytes()), *ocg_id);
            }
        }
    }
    page.finish();

    let mut content = Content::new();
    for (_, _, lname, sname, _) in &layer_entries {
        content
            .begin_marked_content_with_properties(Name(b"OC"))
            .properties_named(Name(lname.as_bytes()));
        content
            .save_state()
            .transform([page_w, 0.0, 0.0, page_h, 0.0, 0.0])
            .x_object(Name(sname.as_bytes()))
            .restore_state()
            .end_marked_content();
    }
    pdf.stream(content_id, &content.finish());

    let all_ocgs: Vec<Ref> = layer_entries.iter().map(|(id, ..)| *id).collect();
    let on_ocgs: Vec<Ref> = layer_entries
        .iter()
        .filter(|(_, _, _, _, vis)| *vis)
        .map(|(id, ..)| *id)
        .collect();
    let off_ocgs: Vec<Ref> = layer_entries
        .iter()
        .filter(|(_, _, _, _, vis)| !*vis)
        .map(|(id, ..)| *id)
        .collect();

    let mut catalog = pdf.catalog(catalog_id);
    catalog.pages(tree_id);
    {
        let mut oc_props = catalog.insert(Name(b"OCProperties")).dict();
        oc_props
            .insert(Name(b"OCGs"))
            .array()
            .items(all_ocgs.iter().copied());
        let mut cfg = oc_props.insert(Name(b"D")).dict();
        cfg.pair(Name(b"Name"), TextStr("Camadas Trazo"));
        cfg.pair(Name(b"Creator"), Str(b"Trazo"));
        cfg.insert(Name(b"ON"))
            .array()
            .items(on_ocgs.iter().copied());
        if !off_ocgs.is_empty() {
            cfg.insert(Name(b"OFF"))
                .array()
                .items(off_ocgs.iter().copied());
        }
        cfg.insert(Name(b"Order"))
            .array()
            .items(all_ocgs.iter().copied());
    }
    catalog.finish();

    pdf.pages(tree_id).kids([page_id]).count(1);
    for chunk in &chunks {
        pdf.extend(chunk);
    }
    Ok(pdf.finish())
}

/// Renders a single SVG page as a vector PDF using the caller's SVG options.
pub fn svg_to_pdf(markup: &str, options: &Options<'_>) -> Result<Vec<u8>, String> {
    let tree = Tree::from_str(markup, options).map_err(|error| error.to_string())?;
    svg2pdf::to_pdf(
        &tree,
        svg2pdf::ConversionOptions::default(),
        svg2pdf::PageOptions { dpi: options.dpi },
    )
    .map_err(|error| error.to_string())
}

/// Joins SVG pages in order into a vector PDF, keeping each page's size.
pub fn pages_to_pdf(pages: &[impl AsRef<str>], options: &Options<'_>) -> Result<Vec<u8>, String> {
    let mut alloc = Ref::new(1);
    let catalog_id = alloc.bump();
    let tree_id = alloc.bump();
    let mut pdf = Pdf::new();
    let mut kids = Vec::new();
    let mut chunks = Vec::new();
    for markup in pages {
        let tree = Tree::from_str(markup.as_ref(), options).map_err(|error| error.to_string())?;
        let (chunk, svg_id) = svg2pdf::to_chunk(&tree, svg2pdf::ConversionOptions::default())
            .map_err(|error| error.to_string())?;
        let mut map = HashMap::new();
        let chunk = chunk.renumber(|old| *map.entry(old).or_insert_with(|| alloc.bump()));
        let svg_id = map[&svg_id];
        // usvg sizes are CSS pixels (96 per inch), while PDF sizes are points (72).
        let (w, h) = (
            tree.size().width() * 72.0 / 96.0,
            tree.size().height() * 72.0 / 96.0,
        );
        let page_id = alloc.bump();
        let content_id = alloc.bump();
        kids.push(page_id);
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
    pdf.catalog(catalog_id).pages(tree_id);
    pdf.pages(tree_id)
        .kids(kids.iter().copied())
        .count(kids.len() as i32);
    for chunk in &chunks {
        pdf.extend(chunk);
    }
    Ok(pdf.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_page_sizes_keep_their_dimensions_and_order() -> Result<(), String> {
        let pages = [
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="192"><rect width="48" height="48"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="288" height="96"><rect width="48" height="48"/></svg>"#,
        ];
        let pdf = pages_to_pdf(&pages, &Options::default())?;
        assert!(pdf.starts_with(b"%PDF-"));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Count 2"));
        let first = text.find("/MediaBox [0 0 72 144]");
        let second = text.find("/MediaBox [0 0 216 72]");
        assert!(matches!((first, second), (Some(first), Some(second)) if first < second));
        Ok(())
    }

    #[test]
    fn layered_pdf_emits_ocg_optional_content_groups_and_audits_fonts() -> Result<(), String> {
        let wall_svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect x="10" y="10" width="180" height="80" fill="none" stroke="black"/></svg>"#;
        let dim_svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><line x1="10" y1="95" x2="190" y2="95" stroke="blue"/></svg>"#;
        let layers = [
            PdfLayerSpec {
                name: "Paredes",
                visible: true,
                svg_markup: wall_svg,
            },
            PdfLayerSpec {
                name: "Cotas",
                visible: false,
                svg_markup: dim_svg,
            },
        ];
        let pdf = layered_svg_to_pdf(&layers, &Options::default())?;
        assert!(pdf.starts_with(b"%PDF-"));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/OCProperties"));
        assert!(text.contains("/Type /OCG"));
        assert!(text.contains("(Paredes)"));
        assert!(text.contains("(Cotas)"));
        let audit = verify_embedded_fonts(&pdf);
        assert!(audit.all_embedded);
        Ok(())
    }
}
