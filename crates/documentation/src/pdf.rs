//! Vector PDF rendering from SVG markup.

use std::collections::HashMap;

use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref};
use svg2pdf::usvg::{Options, Tree};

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
}
