//! Exact-scale sheet printing with rasterized sheet preview and native system
//! print dialog dispatch (#70).

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use resvg::{tiny_skia, usvg};

use crate::{
    domain::{
        discipline::Discipline,
        model::Project,
        sheet::{DrawingScale, Orientation, PaperSize, SheetLayout},
    },
    io::{
        export::{self, ExportView, sheet},
        print_tiling::{self, TilePlan, TileSettings},
    },
};

/// Which sheet(s) should be previewed, printed or exported from the Print dialog.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PrintTarget {
    /// One or more architectural/engineering disciplines (e.g. only Electrical,
    /// only Foundations, or a custom bundle).
    Disciplines(Vec<Discipline>),
    /// Specific sheets from `project.sheet_set.sheets` identified by their IDs.
    SheetSet(Vec<u64>),
}

impl Default for PrintTarget {
    fn default() -> Self {
        Self::Disciplines(vec![Discipline::All])
    }
}

/// Which storey(s) are included when printing by discipline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PrintFloorScope {
    #[default]
    Active,
    Floor(u64),
    AllFloors,
}

/// User-selected options for exact-scale printing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrintOptions {
    pub copies: u16,
    pub dpi: u32,
    pub monochrome: bool,
    /// Optional target printer name; when `None`, the system default is preselected.
    pub printer: Option<String>,
    /// When true, show the operating system's native print dialog before printing.
    pub use_system_dialog: bool,
    /// Selected discipline(s) or SheetSet items to print.
    pub target: PrintTarget,
    /// Floor selection when printing by discipline.
    pub floor_scope: PrintFloorScope,
    /// Optional 1:1 poster/puzzle tiling for printing large sheets on A4/A3 printers.
    pub tiling: TileSettings,
}

impl Default for PrintOptions {
    fn default() -> Self {
        Self {
            copies: 1,
            dpi: 300,
            monochrome: false,
            printer: None,
            use_system_dialog: false,
            target: PrintTarget::default(),
            floor_scope: PrintFloorScope::Active,
            tiling: TileSettings::default(),
        }
    }
}

/// One full-size technical sheet before optional A4/A3 poster tiling.
#[derive(Clone, Debug)]
pub struct SourceSheet {
    pub title: String,
    pub svg: String,
    pub sheet_mm: (f64, f64),
    pub paper_label: String,
    pub requested_scale_label: String,
    pub scale_label: String,
    pub mm_per_meter: f64,
    pub fits: bool,
    pub scale_was_shrunk: bool,
    pub sheet_expanded_for_scale: bool,
}

/// One physical page sent to the printer or PDF (either a full sheet or a 1:1 tile).
#[derive(Clone, Debug)]
pub struct PrintPage {
    pub svg: String,
    pub paper_mm: (f64, f64),
    #[cfg_attr(not(test), allow(dead_code))]
    pub label: String,
    pub tile_code: Option<String>,
}

/// Rasterized preview of a single sheet (legacy helper kept for compatibility).
#[cfg_attr(not(test), allow(dead_code))]
pub struct SheetPreview {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    pub sheet_mm: (f64, f64),
    pub scale_label: String,
    pub mm_per_meter: f64,
    pub fits: bool,
}

/// Rich preview for the interactive Print dialog supporting multi-sheet
/// navigation, live A4/A3 tile grid overlay, and individual tile preview.
pub struct PrintPreview {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    pub sheet_title: String,
    pub sheet_index: usize,
    pub sheet_count: usize,
    pub sheet_mm: (f64, f64),
    pub paper_label: String,
    pub requested_scale_label: String,
    pub scale_label: String,
    pub mm_per_meter: f64,
    pub fits: bool,
    pub scale_was_shrunk: bool,
    pub sheet_expanded_for_scale: bool,
    pub tile_plan: Option<TilePlan>,
    pub tile_page_count: usize,
    pub tile_index: Option<usize>,
    pub tile_label: Option<String>,
    pub total_job_pages: usize,
}

/// Converts physical sheet dimensions in millimetres to hundredths of an inch,
/// the unit used by Windows `PrintDocument` / `PaperSize` for 1:1 physical
/// printing without shrink-to-fit distortion.
// Only the Windows print path calls it; the tests use it on every platform.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn sheet_hundredths_of_inch(width_mm: f64, height_mm: f64) -> (i32, i32) {
    let w = ((width_mm / 25.4) * 100.0).round().max(100.0) as i32;
    let h = ((height_mm / 25.4) * 100.0).round().max(100.0) as i32;
    (w, h)
}

/// Computes exact raster dimensions for a sheet in millimetres at `dpi`, capped
/// safely at `max_side` pixels per axis so very large formats (A0) stay fast
/// while keeping exact aspect ratio.
pub fn sheet_pixels_at_dpi(width_mm: f64, height_mm: f64, dpi: u32, max_side: u32) -> (u32, u32) {
    let dpi = dpi.clamp(72, 600) as f64;
    let raw_w = (width_mm / 25.4 * dpi).round().max(1.0);
    let raw_h = (height_mm / 25.4 * dpi).round().max(1.0);
    let max_raw = raw_w.max(raw_h);
    let factor = if max_raw > f64::from(max_side) {
        f64::from(max_side) / max_raw
    } else {
        1.0
    };
    let w = (raw_w * factor).round().max(1.0) as u32;
    let h = (raw_h * factor).round().max(1.0) as u32;
    (w, h)
}

fn themed_project_for_print(project: &Project, monochrome: bool) -> Project {
    let mut copy = project.clone();
    if monochrome {
        copy.doc_style.monochrome = true;
    }
    copy
}

/// Rasterizes SVG markup to straight (not premultiplied) RGBA, ready to
/// upload as an `egui` texture.
pub(crate) fn svg_to_rgba(markup: &str, width: u32, height: u32) -> Result<Vec<u8>, String> {
    let pixmap = rasterize_svg(markup, width, height)?;
    let mut rgba = pixmap.data().to_vec();
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a > 0 && a < 255 {
            let af = f32::from(a) / 255.0;
            px[0] = ((f32::from(px[0]) / af).min(255.0)) as u8;
            px[1] = ((f32::from(px[1]) / af).min(255.0)) as u8;
            px[2] = ((f32::from(px[2]) / af).min(255.0)) as u8;
        }
    }
    Ok(rgba)
}

fn rasterize_svg(markup: &str, width: u32, height: u32) -> Result<tiny_skia::Pixmap, String> {
    let options = crate::io::export::resvg_options();
    let tree = usvg::Tree::from_str(markup, &options)
        .map_err(|error| format!("Não foi possível preparar a prancha: {error}"))?;
    let mut pixmap = tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| "Não foi possível alocar a imagem da prancha.".to_owned())?;
    pixmap.fill(tiny_skia::Color::WHITE);
    let size = tree.size();
    let sx = width as f32 / size.width().max(1.0);
    let sy = height as f32 / size.height().max(1.0);
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );
    Ok(pixmap)
}

fn extract_svg_attr<'a>(svg: &'a str, attr: &str) -> Option<&'a str> {
    let open_start = svg.find("<svg")?;
    let open_end = svg[open_start..].find('>')? + open_start;
    let header = &svg[open_start..open_end];
    let needle = format!("{attr}=\"");
    let start = header.find(&needle)? + needle.len();
    let end = header[start..].find('"')? + start;
    Some(&header[start..end])
}

fn parse_scale_mm_per_meter(label: &str, fallback: f64) -> f64 {
    let Some((_, denom_str)) = label.split_once(':') else {
        return fallback;
    };
    let clean = denom_str.trim().replace(',', ".");
    clean
        .parse::<f64>()
        .ok()
        .filter(|d| d.is_finite() && *d > 0.0)
        .map_or(fallback, |d| 1000.0 / d)
}

fn resolve_effective_scale(
    svg: &str,
    requested_scale: DrawingScale,
) -> (String, String, f64, bool) {
    let requested = requested_scale.label();
    let effective = extract_svg_attr(svg, "data-escala-efetiva")
        .map_or_else(|| requested.clone(), str::to_owned);
    let mm_per_meter = parse_scale_mm_per_meter(&effective, requested_scale.mm_per_meter());
    let shrunk = effective != requested;
    (requested, effective, mm_per_meter, shrunk)
}

/// When mosaic printing is enabled with `keep_exact_scale`, expands a sheet
/// that is too small for the requested scale into the smallest exact mosaic
/// tile grid that preserves the chosen scale 1:1 without shrinking.
fn expanded_layout_for_mosaic(
    project: &Project,
    base: &SheetLayout,
    tiling: TileSettings,
    views: &[ExportView],
) -> Option<(SheetLayout, String)> {
    if !tiling.enabled || !tiling.keep_exact_scale {
        return None;
    }
    let min_mm = sheet::minimum_sheet_mm_for_scale(project, base)?;
    let mut probe_mm = min_mm;
    let mut expanded = base.clone();
    let mut plan = TilePlan::compute(min_mm, tiling);

    for _ in 0..8 {
        let (grid_w, grid_h) = TilePlan::fit_sheet_mm(probe_mm, tiling);
        expanded.size = PaperSize::Custom {
            width_mm: grid_w,
            height_mm: grid_h,
        };
        expanded.orientation = if grid_w >= grid_h {
            Orientation::Landscape
        } else {
            Orientation::Portrait
        };
        plan = TilePlan::compute((grid_w, grid_h), tiling);

        let mut test_proj = project.clone();
        test_proj.sheet = expanded.clone();
        let fits_all = if views.is_empty() {
            sheet::effective_scale_denominator(&test_proj, &expanded)
                <= base.scale.denominator() + 1e-6
        } else {
            views.iter().all(|v| {
                sheet::effective_scale_denominator_for_view(&test_proj, v)
                    <= expanded.scale.denominator() + 1e-6
            })
        };
        if fits_all {
            break;
        }
        // Grow slightly on the axis/axes still tight so stacked footers or
        // discipline overlays cannot force a scale reduction after snapping.
        let (_, _, fw, fh) = expanded.printable_rect_mm();
        let (tw, th) = plan.tile_mm;
        let step_x = plan.step_x_mm.max(20.0);
        let step_y = plan.step_y_mm.max(20.0);
        if fw < 320.0 && probe_mm.0 <= grid_w {
            probe_mm.0 = (grid_w + step_x.min(tw)).min(5000.0);
        }
        if fh > 100.0 && probe_mm.1 <= grid_h {
            probe_mm.1 = (grid_h + step_y.min(th)).min(5000.0);
        }
    }

    let label = format!(
        "Mosaico {}×{} {}",
        plan.cols,
        plan.rows,
        tiling.paper.short_name()
    );
    Some((expanded, label))
}

fn sheet_fits_on_layout(project: &Project, layout: &SheetLayout) -> bool {
    sheet::effective_scale_denominator(project, layout) <= layout.scale.denominator() + 1e-6
}

/// Builds every full-size technical sheet selected by `options` (before optional
/// A4/A3 poster tiling).
pub fn build_source_sheets(project: &Project, options: &PrintOptions) -> Vec<SourceSheet> {
    let themed = themed_project_for_print(project, options.monochrome);
    match &options.target {
        PrintTarget::SheetSet(ids) => {
            let mut out = Vec::new();
            for item in &themed.sheet_set.sheets {
                if !ids.contains(&item.id) {
                    continue;
                }
                let mut effective_item = item.clone();
                let is_plan = matches!(
                    item.content,
                    crate::domain::sheet_set::SheetContent::FloorPlan
                        | crate::domain::sheet_set::SheetContent::PlanView { .. }
                );
                let plan_view_proj = match item.content {
                    crate::domain::sheet_set::SheetContent::PlanView { id } => {
                        themed.for_plan_view(id)
                    }
                    _ => None,
                };
                if let Some(pv) = &plan_view_proj {
                    effective_item.layout.scale = pv.sheet.scale;
                }
                let expand_source = plan_view_proj.as_ref().unwrap_or(&themed);
                let (paper_label, expanded) = if is_plan
                    && let Some((exp_layout, label)) = expanded_layout_for_mosaic(
                        expand_source,
                        &effective_item.layout,
                        options.tiling,
                        &[],
                    ) {
                    effective_item.layout = exp_layout;
                    (label, true)
                } else {
                    (item.layout.size.short_name().to_owned(), false)
                };
                let svg = sheet::scaled_sheet_item_svg(&themed, &effective_item);
                let (requested_scale_label, scale_label, mm_per_meter, scale_was_shrunk) =
                    resolve_effective_scale(&svg, effective_item.layout.scale);
                let title = if item.title.trim().is_empty() {
                    format!("{} · {}", item.code, item.content.label())
                } else {
                    format!("{} · {}", item.code, item.title.trim())
                };
                out.push(SourceSheet {
                    title,
                    svg,
                    sheet_mm: effective_item.layout.sheet_mm(),
                    paper_label,
                    requested_scale_label,
                    scale_label,
                    mm_per_meter,
                    fits: !scale_was_shrunk,
                    scale_was_shrunk,
                    sheet_expanded_for_scale: expanded,
                });
            }
            out
        }
        PrintTarget::Disciplines(disciplines) => {
            if disciplines.is_empty() {
                return Vec::new();
            }
            let floors: Vec<(Option<u64>, Option<String>)> = match options.floor_scope {
                PrintFloorScope::Active => vec![(
                    themed.floors.active_floor_id,
                    themed.active_floor().map(|f| f.name.clone()),
                )],
                PrintFloorScope::Floor(id) => {
                    if let Some(lvl) = themed.floors.levels.iter().find(|f| f.id == id) {
                        vec![(Some(lvl.id), Some(lvl.name.clone()))]
                    } else {
                        vec![(
                            themed.floors.active_floor_id,
                            themed.active_floor().map(|f| f.name.clone()),
                        )]
                    }
                }
                PrintFloorScope::AllFloors => {
                    if themed.floors.levels.is_empty() {
                        vec![(None, None)]
                    } else {
                        let mut levels: Vec<_> = themed.floors.levels.iter().collect();
                        levels.sort_by(|a, b| a.elevation_m.total_cmp(&b.elevation_m));
                        levels
                            .into_iter()
                            .map(|lvl| (Some(lvl.id), Some(lvl.name.clone())))
                            .collect()
                    }
                }
            };
            let multi_floor = floors.len() > 1;
            let total = floors.len() * disciplines.len();
            let mut out = Vec::with_capacity(total);
            let mut idx = 0usize;
            for (floor_id, floor_name) in &floors {
                let on_floor = export::project_on_floor(&themed, *floor_id);
                let floor_views: Vec<ExportView> = disciplines
                    .iter()
                    .map(|&disc| {
                        let mut view = ExportView::for_discipline(&on_floor, disc);
                        view.floor_id = *floor_id;
                        view
                    })
                    .collect();
                let target_layout = match on_floor.graphics.active_view {
                    Some(active)
                        if on_floor.graphics.view(active).is_none_or(|pv| {
                            pv.floor_id.is_none() || pv.floor_id == on_floor.floors.active_floor_id
                        }) =>
                    {
                        on_floor
                            .for_plan_view(active)
                            .map_or_else(|| themed.sheet.clone(), |pv| pv.sheet)
                    }
                    _ => themed.sheet.clone(),
                };
                let (render_proj, paper_label, expanded) = if let Some((exp_layout, label)) =
                    expanded_layout_for_mosaic(
                        &on_floor,
                        &target_layout,
                        options.tiling,
                        &floor_views,
                    ) {
                    let mut p = themed.clone();
                    p.sheet = exp_layout;
                    (std::borrow::Cow::Owned(p), label, true)
                } else {
                    (
                        std::borrow::Cow::Borrowed(&themed),
                        themed.sheet.size.short_name().to_owned(),
                        false,
                    )
                };
                for &disc in disciplines {
                    idx += 1;
                    let mut view = ExportView::for_discipline(&render_proj, disc);
                    view.floor_id = *floor_id;
                    let number = (total > 1).then_some((idx, total));
                    let svg = sheet::scaled_sheet_svg_for_view(&render_proj, &view, number);
                    let requested = target_layout.scale;
                    let (requested_scale_label, scale_label, mm_per_meter, scale_was_shrunk) =
                        resolve_effective_scale(&svg, requested);
                    let title = match floor_name {
                        Some(name) if multi_floor => format!("{} ({name})", disc.label()),
                        _ => disc.label().to_owned(),
                    };
                    out.push(SourceSheet {
                        title,
                        svg,
                        sheet_mm: render_proj.sheet.sheet_mm(),
                        paper_label: paper_label.clone(),
                        requested_scale_label,
                        scale_label,
                        mm_per_meter,
                        fits: !scale_was_shrunk,
                        scale_was_shrunk,
                        sheet_expanded_for_scale: expanded,
                    });
                }
            }
            out
        }
    }
}

fn summarize_job_scale(sources: &[SourceSheet]) -> String {
    let Some(first) = sources.first() else {
        return String::new();
    };
    let all_same_scale = sources.iter().all(|s| s.scale_label == first.scale_label);
    let any_shrunk = sources.iter().any(|s| s.scale_was_shrunk);
    if all_same_scale {
        if any_shrunk {
            format!(
                "em escala efetiva {} (reduzida de {} para caber na folha)",
                first.scale_label, first.requested_scale_label
            )
        } else {
            format!("em escala exata ({})", first.scale_label)
        }
    } else if any_shrunk {
        "com escalas ajustadas por prancha".to_owned()
    } else {
        "nas escalas exatas de cada prancha".to_owned()
    }
}

fn build_print_job_pages(
    project: &Project,
    options: &PrintOptions,
) -> Result<(Vec<PrintPage>, String), String> {
    let sources = build_source_sheets(project, options);
    if sources.is_empty() {
        return Err("Selecione ao menos uma prancha ou disciplina para imprimir.".to_owned());
    }
    let scale_note = summarize_job_scale(&sources);
    let mut pages = Vec::new();
    for src in sources {
        if options.tiling.enabled {
            for tiled in print_tiling::tile_sheet_svg(
                &src.svg,
                src.sheet_mm,
                &src.title,
                &src.scale_label,
                &src.paper_label,
                options.tiling,
            ) {
                pages.push(PrintPage {
                    svg: tiled.svg,
                    paper_mm: tiled.paper_mm,
                    label: tiled.label,
                    tile_code: tiled.code,
                });
            }
        } else {
            pages.push(PrintPage {
                svg: src.svg,
                paper_mm: src.sheet_mm,
                label: src.title,
                tile_code: None,
            });
        }
    }
    Ok((pages, scale_note))
}

/// Builds every physical page to send to the printer or PDF, applying 1:1
/// A4/A3 poster tiling when enabled in `options.tiling`.
pub fn build_print_pages(
    project: &Project,
    options: &PrintOptions,
) -> Result<Vec<PrintPage>, String> {
    Ok(build_print_job_pages(project, options)?.0)
}

fn write_print_pages_pdf(pages: &[PrintPage], path: &Path) -> Result<usize, String> {
    if let [single] = pages {
        export::write_single_svg_pdf(&single.svg, path)?;
        Ok(1)
    } else {
        let svgs: Vec<String> = pages.iter().map(|p| p.svg.clone()).collect();
        let bytes = crate::io::report::pages_to_pdf(&svgs)?;
        fs::write(path, bytes).map_err(|error| error.to_string())?;
        Ok(pages.len())
    }
}

/// Exports the exact print job (selected disciplines/sheets, monochrome option,
/// and 1:1 A4/A3 poster tiling if enabled) into a vector PDF at `path`.
pub fn export_print_pdf(
    project: &Project,
    options: &PrintOptions,
    path: &Path,
) -> Result<usize, String> {
    project.sheet.validate()?;
    let pages = build_print_pages(project, options)?;
    write_print_pages_pdf(&pages, path)
}

/// Renders an RGBA preview of the project's scaled sheet (single-sheet legacy helper).
#[cfg_attr(not(test), allow(dead_code))]
pub fn render_sheet_preview(
    project: &Project,
    monochrome: bool,
    max_side: u32,
) -> Result<SheetPreview, String> {
    let themed = themed_project_for_print(project, monochrome);
    let (sheet_w, sheet_h) = themed.sheet.sheet_mm();
    let markup = sheet::scaled_sheet_svg(&themed);
    let (w, h) = sheet_pixels_at_dpi(sheet_w, sheet_h, 150, max_side.max(64));
    let rgba = svg_to_rgba(&markup, w, h)?;
    let fits = sheet_fits_on_layout(&themed, &themed.sheet);

    Ok(SheetPreview {
        width: w as usize,
        height: h as usize,
        rgba,
        sheet_mm: (sheet_w, sheet_h),
        scale_label: themed.sheet.scale.label(),
        mm_per_meter: themed.sheet.scale.mm_per_meter(),
        fits,
    })
}

/// Renders a live preview for the Print dialog: either the selected full sheet
/// (returning its `TilePlan` so the UI can draw the live A4/A3 mosaic overlay)
/// or an individual tiled A4/A3 page (`tile_index = Some(i)`).
pub fn render_print_preview(
    project: &Project,
    options: &PrintOptions,
    sheet_index: usize,
    tile_index: Option<usize>,
    max_side: u32,
) -> Result<PrintPreview, String> {
    let sources = build_source_sheets(project, options);
    if sources.is_empty() {
        return Err("Selecione ao menos uma prancha ou disciplina para visualizar.".to_owned());
    }
    let sheet_count = sources.len();
    let sheet_index = sheet_index.min(sheet_count - 1);
    let total_job_pages: usize = sources
        .iter()
        .map(|s| {
            if options.tiling.enabled {
                TilePlan::compute(s.sheet_mm, options.tiling)
                    .total_pages(options.tiling.include_assembly_map)
            } else {
                1
            }
        })
        .sum();
    let src = &sources[sheet_index];
    let tile_plan = options
        .tiling
        .enabled
        .then(|| TilePlan::compute(src.sheet_mm, options.tiling));
    let tile_page_count = tile_plan
        .as_ref()
        .map_or(1, |p| p.total_pages(options.tiling.include_assembly_map));

    let (markup, render_mm, resolved_tile_index, tile_label) = match (&tile_plan, tile_index) {
        (Some(plan), Some(t_idx)) if plan.needs_tiling() => {
            let pages = print_tiling::tile_sheet_svg(
                &src.svg,
                src.sheet_mm,
                &src.title,
                &src.scale_label,
                &src.paper_label,
                options.tiling,
            );
            let idx = t_idx.min(pages.len().saturating_sub(1));
            let page = &pages[idx];
            (
                page.svg.clone(),
                page.paper_mm,
                Some(idx),
                Some(page.label.clone()),
            )
        }
        _ => (src.svg.clone(), src.sheet_mm, None, None),
    };

    let (w, h) = sheet_pixels_at_dpi(render_mm.0, render_mm.1, 150, max_side.max(64));
    let rgba = svg_to_rgba(&markup, w, h)?;

    Ok(PrintPreview {
        width: w as usize,
        height: h as usize,
        rgba,
        sheet_title: src.title.clone(),
        sheet_index,
        sheet_count,
        sheet_mm: src.sheet_mm,
        paper_label: src.paper_label.clone(),
        requested_scale_label: src.requested_scale_label.clone(),
        scale_label: src.scale_label.clone(),
        mm_per_meter: src.mm_per_meter,
        fits: src.fits,
        scale_was_shrunk: src.scale_was_shrunk,
        sheet_expanded_for_scale: src.sheet_expanded_for_scale,
        tile_plan,
        tile_page_count,
        tile_index: resolved_tile_index,
        tile_label,
        total_job_pages,
    })
}

/// Prepared temporary files for one print job (one or many physical pages).
struct PreparedPrintJob {
    pdf_path: PathBuf,
    manifest_path: PathBuf,
    png_paths: Vec<PathBuf>,
    page_count: usize,
    scale_note: String,
}

fn prepare_print_job(
    project: &Project,
    options: &PrintOptions,
) -> Result<PreparedPrintJob, String> {
    let (pages, scale_note) = build_print_job_pages(project, options)?;
    let dir = std::env::temp_dir().join("trazo-print");
    fs::create_dir_all(&dir).map_err(|error| {
        format!("Não foi possível criar pasta temporária de impressão: {error}")
    })?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let pdf_path = dir.join(format!("prancha-{stamp}.pdf"));
    let manifest_path = dir.join(format!("prancha-{stamp}.tsv"));

    write_print_pages_pdf(&pages, &pdf_path)?;

    let mut png_paths = Vec::with_capacity(pages.len());
    let mut manifest = String::new();
    for (idx, page) in pages.iter().enumerate() {
        let code_suffix = page
            .tile_code
            .as_deref()
            .map(|code| {
                let safe: String = code
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                    .collect();
                if safe.is_empty() {
                    String::new()
                } else {
                    format!("-{safe}")
                }
            })
            .unwrap_or_default();
        let png_path = dir.join(format!("prancha-{stamp}-p{:03}{code_suffix}.png", idx + 1));
        let (w, h) = sheet_pixels_at_dpi(page.paper_mm.0, page.paper_mm.1, options.dpi, 7200);
        let pixmap = rasterize_svg(&page.svg, w, h)?;
        pixmap
            .save_png(&png_path)
            .map_err(|error| format!("Não foi possível gerar a imagem de impressão: {error}"))?;
        let (w_hi, h_hi) = sheet_hundredths_of_inch(page.paper_mm.0, page.paper_mm.1);
        let draw_w = (page.paper_mm.0 / 25.4) * 100.0;
        let draw_h = (page.paper_mm.1 / 25.4) * 100.0;
        let landscape = page.paper_mm.0 > page.paper_mm.1;
        let path_str = png_path.to_string_lossy().replace(['\t', '\r', '\n'], " ");
        manifest.push_str(&format!(
            "{w_hi}\t{h_hi}\t{landscape}\t{path_str}\t{draw_w:.4}\t{draw_h:.4}\n"
        ));
        png_paths.push(png_path);
    }
    fs::write(&manifest_path, manifest)
        .map_err(|error| format!("Não foi possível criar manifesto de impressão: {error}"))?;

    Ok(PreparedPrintJob {
        pdf_path,
        manifest_path,
        png_paths,
        page_count: pages.len(),
        scale_note,
    })
}

/// Writes an exact-scale PNG (at `dpi`) and an exact-scale PDF for printing
/// into a temporary job folder (single-sheet helper preserved for compatibility).
#[allow(dead_code)]
pub fn prepare_print_files(
    project: &Project,
    options: &PrintOptions,
) -> Result<(PathBuf, PathBuf, (f64, f64)), String> {
    let themed = themed_project_for_print(project, options.monochrome);
    let sheet_mm = themed.sheet.sheet_mm();
    let dir = std::env::temp_dir().join("trazo-print");
    fs::create_dir_all(&dir).map_err(|error| {
        format!("Não foi possível criar pasta temporária de impressão: {error}")
    })?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let pdf_path = dir.join(format!("prancha-{stamp}.pdf"));
    let png_path = dir.join(format!("prancha-{stamp}.png"));

    sheet::export_scaled_pdf(&themed, &pdf_path)?;
    let markup = sheet::scaled_sheet_svg(&themed);
    let (w, h) = sheet_pixels_at_dpi(sheet_mm.0, sheet_mm.1, options.dpi, 7200);
    let pixmap = rasterize_svg(&markup, w, h)?;
    pixmap
        .save_png(&png_path)
        .map_err(|error| format!("Não foi possível gerar a imagem de impressão: {error}"))?;
    Ok((png_path, pdf_path, sheet_mm))
}

/// Lists installed printers on the host system, returning an empty list if none
/// can be queried.
pub fn list_printers() -> Vec<String> {
    if cfg!(test) {
        return Vec::new();
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let output = Command::new("powershell")
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; Add-Type -AssemblyName System.Drawing; [System.Drawing.Printing.PrinterSettings]::InstalledPrinters",
            ])
            .output();
        match output {
            Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let output = Command::new("lpstat").arg("-e").output();
        match output {
            Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// Escapes a string for PowerShell single-quoted literals, including Unicode
/// curly single quotes (`‘`, `’`, `‚`, `‛`) that PowerShell's tokenizer treats
/// as string delimiters, and strips line breaks / NUL bytes.
#[allow(dead_code)]
fn escape_ps_single_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => {
                out.push(ch);
                out.push(ch);
            }
            '\0' | '\r' | '\n' => out.push(' '),
            _ => out.push(ch),
        }
    }
    out
}

/// Builds the PowerShell script that opens the native Windows `PrintDialog` (or
/// prints directly) using `System.Drawing.Printing.PrintDocument` at exact 1:1
/// physical millimetres without shrink-to-fit.
#[allow(dead_code)]
pub fn windows_print_script(
    image_path: &Path,
    sheet_mm: (f64, f64),
    options: &PrintOptions,
    document_name: &str,
) -> String {
    let img_esc = escape_ps_single_quoted(&image_path.to_string_lossy());
    let doc_esc = escape_ps_single_quoted(document_name);
    let printer_line = match options.printer.as_deref().map(str::trim) {
        Some(name) if !name.is_empty() => {
            format!(
                "$doc.PrinterSettings.PrinterName = '{}'\n",
                escape_ps_single_quoted(name)
            )
        }
        _ => String::new(),
    };
    build_windows_print_script(
        sheet_mm,
        options,
        &format!("'{img_esc}'"),
        &format!("'{doc_esc}'"),
        &printer_line,
    )
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn windows_multipage_print_script_from_env(options: &PrintOptions) -> String {
    let printer_line = if options
        .printer
        .as_deref()
        .map(str::trim)
        .is_some_and(|name| !name.is_empty())
    {
        "$doc.PrinterSettings.PrinterName = $env:TRAZO_PRINT_PRINTER\n"
    } else {
        ""
    };
    let copies = options.copies.clamp(1, 99);
    let dispatch = if options.use_system_dialog {
        "$owner = New-Object System.Windows.Forms.Form\n\
         $owner.TopMost = $true\n\
         $owner.ShowInTaskbar = $false\n\
         $owner.Opacity = 0\n\
         $owner.FormBorderStyle = [System.Windows.Forms.FormBorderStyle]::None\n\
         $owner.StartPosition = [System.Windows.Forms.FormStartPosition]::CenterScreen\n\
         $owner.Size = New-Object System.Drawing.Size(1, 1)\n\
         try {\n\
             $owner.Show()\n\
             $owner.Activate()\n\
             $dlg = New-Object System.Windows.Forms.PrintDialog\n\
             $dlg.Document = $doc\n\
             $dlg.UseEXDialog = $true\n\
             $dlg.AllowSomePages = $true\n\
             $dlg.PrinterSettings.MinimumPage = 1\n\
             $dlg.PrinterSettings.MaximumPage = $script:pages.Count\n\
             $dlg.PrinterSettings.FromPage = 1\n\
             $dlg.PrinterSettings.ToPage = $script:pages.Count\n\
             if ($dlg.ShowDialog($owner) -eq [System.Windows.Forms.DialogResult]::OK) {\n\
                 if (-not $doc.PrinterSettings.IsValid) {\n\
                     throw ('Impressora invalida ou indisponivel: ' + $doc.PrinterSettings.PrinterName)\n\
                 }\n\
                 if ($doc.PrinterSettings.PrintRange -eq [System.Drawing.Printing.PrintRange]::SomePages) {\n\
                     $script:pageIndex = [Math]::Max(0, $doc.PrinterSettings.FromPage - 1)\n\
                     $script:endIndex = [Math]::Min($script:pages.Count - 1, $doc.PrinterSettings.ToPage - 1)\n\
                 }\n\
                 $doc.Print()\n\
                 if ($null -ne $script:printError) { throw $script:printError }\n\
                 if ($script:printedPages -le 0) { throw 'Nenhuma pagina foi enviada para a impressora.' }\n\
                 Write-Output ('PRINTED:' + $script:printedPages + ':' + $doc.PrinterSettings.PrinterName)\n\
             } else {\n\
                 Write-Output 'CANCELLED'\n\
             }\n\
         } finally {\n\
             $owner.Close()\n\
             $owner.Dispose()\n\
         }\n"
    } else {
        "if (-not $doc.PrinterSettings.IsValid) {\n\
             throw ('Impressora invalida ou indisponivel: ' + $doc.PrinterSettings.PrinterName)\n\
         }\n\
         $doc.PrintController = New-Object System.Drawing.Printing.StandardPrintController\n\
         $doc.Print()\n\
         if ($null -ne $script:printError) { throw $script:printError }\n\
         if ($script:printedPages -le 0) { throw 'Nenhuma pagina foi enviada para a impressora.' }\n\
         Write-Output ('PRINTED:' + $script:printedPages + ':' + $doc.PrinterSettings.PrinterName)\n"
    };

    format!(
        "$ErrorActionPreference = 'Stop'\n\
         [Console]::OutputEncoding = [System.Text.Encoding]::UTF8\n\
         Add-Type -AssemblyName System.Drawing\n\
         Add-Type -AssemblyName System.Windows.Forms\n\
         function Resolve-TrazoPaperSize($printerSettings, [int]$pw, [int]$ph) {{\n\
             $best = $null\n\
             $bestDiff = 25\n\
             foreach ($ps in $printerSettings.PaperSizes) {{\n\
                 $diff = [Math]::Abs($ps.Width - $pw) + [Math]::Abs($ps.Height - $ph)\n\
                 if ($diff -lt $bestDiff) {{\n\
                     $bestDiff = $diff\n\
                     $best = $ps\n\
                 }}\n\
             }}\n\
             if ($null -ne $best) {{ return $best }}\n\
             return New-Object System.Drawing.Printing.PaperSize('Trazo', $pw, $ph)\n\
         }}\n\
         $inv = [System.Globalization.CultureInfo]::InvariantCulture\n\
         $lines = [System.IO.File]::ReadAllLines($env:TRAZO_PRINT_MANIFEST, [System.Text.Encoding]::UTF8)\n\
         $script:pages = @()\n\
         foreach ($line in $lines) {{\n\
             if ([string]::IsNullOrWhiteSpace($line)) {{ continue }}\n\
             $parts = $line.Split([char]9)\n\
             if ($parts.Length -ge 4) {{\n\
                 $w = [int]$parts[0]\n\
                 $h = [int]$parts[1]\n\
                 $dw = if ($parts.Length -ge 6) {{ [float]::Parse($parts[4], $inv) }} else {{ [float]$w }}\n\
                 $dh = if ($parts.Length -ge 6) {{ [float]::Parse($parts[5], $inv) }} else {{ [float]$h }}\n\
                 $script:pages += [PSCustomObject]@{{\n\
                     W = $w\n\
                     H = $h\n\
                     DrawW = $dw\n\
                     DrawH = $dh\n\
                     Landscape = ($parts[2] -eq 'true')\n\
                     Path = $parts[3]\n\
                 }}\n\
             }}\n\
         }}\n\
         if ($script:pages.Count -eq 0) {{ throw 'Nenhuma pagina para imprimir.' }}\n\
         $doc = New-Object System.Drawing.Printing.PrintDocument\n\
         $doc.DocumentName = $env:TRAZO_PRINT_DOC_NAME\n\
         $doc.OriginAtMargins = $false\n\
         {printer_line}\
         if ($doc.PrinterSettings.IsValid) {{\n\
             $maxCopies = [Math]::Max(1, [int]$doc.PrinterSettings.MaximumCopies)\n\
             $doc.PrinterSettings.Copies = [int][Math]::Min({copies}, $maxCopies)\n\
         }}\n\
         $first = $script:pages[0]\n\
         $firstPaperW = if ($first.Landscape) {{ $first.H }} else {{ $first.W }}\n\
         $firstPaperH = if ($first.Landscape) {{ $first.W }} else {{ $first.H }}\n\
         $doc.DefaultPageSettings.Landscape = $first.Landscape\n\
         $doc.DefaultPageSettings.Margins = New-Object System.Drawing.Printing.Margins(0, 0, 0, 0)\n\
         if ($doc.PrinterSettings.IsValid) {{\n\
             $doc.DefaultPageSettings.PaperSize = Resolve-TrazoPaperSize $doc.PrinterSettings $firstPaperW $firstPaperH\n\
         }}\n\
         $script:pageIndex = 0\n\
         $script:endIndex = $script:pages.Count - 1\n\
         $script:printedPages = 0\n\
         $script:printError = $null\n\
         $doc.add_QueryPageSettings({{\n\
             param($sender, $e)\n\
             try {{\n\
                 $p = $script:pages[$script:pageIndex]\n\
                 $pw = if ($p.Landscape) {{ $p.H }} else {{ $p.W }}\n\
                 $ph = if ($p.Landscape) {{ $p.W }} else {{ $p.H }}\n\
                 $e.PageSettings.Landscape = $p.Landscape\n\
                 $e.PageSettings.Margins = New-Object System.Drawing.Printing.Margins(0, 0, 0, 0)\n\
                 $e.PageSettings.PaperSize = Resolve-TrazoPaperSize $e.PageSettings.PrinterSettings $pw $ph\n\
             }} catch {{\n\
                 $script:printError = $_.Exception.Message\n\
                 $e.Cancel = $true\n\
             }}\n\
         }})\n\
         $doc.add_PrintPage({{\n\
             param($sender, $e)\n\
             try {{\n\
                 $p = $script:pages[$script:pageIndex]\n\
                 $img = [System.Drawing.Image]::FromFile($p.Path)\n\
                 try {{\n\
                     $e.Graphics.PageUnit = [System.Drawing.GraphicsUnit]::Display\n\
                     $e.Graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic\n\
                     $hx = [float]$e.PageSettings.HardMarginX\n\
                     $hy = [float]$e.PageSettings.HardMarginY\n\
                     $dst = New-Object System.Drawing.RectangleF(-$hx, -$hy, $p.DrawW, $p.DrawH)\n\
                     $src = New-Object System.Drawing.RectangleF(0, 0, $img.Width, $img.Height)\n\
                     $e.Graphics.DrawImage($img, $dst, $src, [System.Drawing.GraphicsUnit]::Pixel)\n\
                 }} finally {{\n\
                     $img.Dispose()\n\
                 }}\n\
                 $script:printedPages++\n\
                 $script:pageIndex++\n\
                 $e.HasMorePages = ($script:pageIndex -le $script:endIndex)\n\
             }} catch {{\n\
                 $script:printError = $_.Exception.Message\n\
                 $e.Cancel = $true\n\
                 $e.HasMorePages = $false\n\
             }}\n\
         }})\n\
         try {{\n\
             {dispatch}\
         }} finally {{\n\
             $doc.Dispose()\n\
         }}\n"
    )
}

fn build_windows_print_script(
    sheet_mm: (f64, f64),
    options: &PrintOptions,
    image_expr: &str,
    doc_expr: &str,
    printer_line: &str,
) -> String {
    let (w_hi, h_hi) = sheet_hundredths_of_inch(sheet_mm.0, sheet_mm.1);
    let landscape = sheet_mm.0 > sheet_mm.1;
    let (paper_w, paper_h) = if landscape {
        (h_hi, w_hi)
    } else {
        (w_hi, h_hi)
    };
    let copies = options.copies.clamp(1, 99);
    let dispatch = if options.use_system_dialog {
        "$dlg = New-Object System.Windows.Forms.PrintDialog\n\
         $dlg.Document = $doc\n\
         $dlg.UseEXDialog = $true\n\
         $dlg.AllowSomePages = $false\n\
         if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {\n\
             $doc.Print()\n\
             Write-Output 'PRINTED'\n\
         } else {\n\
             Write-Output 'CANCELLED'\n\
         }\n"
    } else {
        "$doc.Print()\nWrite-Output 'PRINTED'\n"
    };

    format!(
        "Add-Type -AssemblyName System.Drawing\n\
         Add-Type -AssemblyName System.Windows.Forms\n\
         $img = [System.Drawing.Image]::FromFile({image_expr})\n\
         $doc = New-Object System.Drawing.Printing.PrintDocument\n\
         $doc.DocumentName = {doc_expr}\n\
         $doc.OriginAtMargins = $false\n\
         $doc.PrinterSettings.Copies = {copies}\n\
         {printer_line}\
         $doc.DefaultPageSettings.Landscape = ${landscape}\n\
         $doc.DefaultPageSettings.Margins = New-Object System.Drawing.Printing.Margins(0, 0, 0, 0)\n\
         $doc.DefaultPageSettings.PaperSize = New-Object System.Drawing.Printing.PaperSize('Trazo', {paper_w}, {paper_h})\n\
         $doc.add_PrintPage({{\n\
             param($sender, $e)\n\
             $e.Graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic\n\
             $rect = New-Object System.Drawing.RectangleF(0, 0, {w_hi}, {h_hi})\n\
             $e.Graphics.DrawImage($img, $rect)\n\
             $e.HasMorePages = $false\n\
         }})\n\
         try {{\n\
             {dispatch}\
         }} finally {{\n\
             $img.Dispose()\n\
             $doc.Dispose()\n\
         }}\n"
    )
}

/// Builds CUPS `lp` arguments for exact 100% scale printing on macOS and Linux.
#[allow(dead_code)]
pub fn unix_lp_args(pdf_path: &Path, options: &PrintOptions) -> Vec<String> {
    let mut args = vec![
        "-n".to_owned(),
        options.copies.clamp(1, 99).to_string(),
        "-o".to_owned(),
        "fit-to-page=false".to_owned(),
        "-o".to_owned(),
        "scaling=100".to_owned(),
    ];
    if let Some(printer) = options.printer.as_deref().map(str::trim)
        && !printer.is_empty()
    {
        args.push("-d".to_owned());
        args.push(printer.to_owned());
    }
    args.push(pdf_path.to_string_lossy().into_owned());
    args
}

/// Sends the exact-scale sheet(s) (including multi-discipline bundles and 1:1
/// A4/A3 poster tiles) to the OS print dialog or directly to the selected
/// printer. Intended to run on a background thread so the UI stays responsive.
pub fn dispatch_print(project: &Project, options: &PrintOptions) -> Result<String, String> {
    let job = prepare_print_job(project, options)?;
    let doc_name = if project.name.trim().is_empty() {
        "Trazo - Pranchas em escala".to_owned()
    } else {
        format!("Trazo - {}", project.name.trim())
    };
    let summary_pages = if job.page_count == 1 {
        "1 folha".to_owned()
    } else {
        format!("{} folhas", job.page_count)
    };
    let tiling_note = if options.tiling.enabled && job.page_count > 1 {
        format!(" em mosaico {}", options.tiling.paper.short_name())
    } else {
        String::new()
    };

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let script = windows_multipage_print_script_from_env(options);
        let script_path = job.manifest_path.with_extension("ps1");
        // Prefix UTF-8 BOM so Windows PowerShell 5.1 decodes the script as UTF-8,
        // and pass dynamic paths/names via environment variables so untrusted
        // strings can never break out of PowerShell quoting.
        fs::write(&script_path, format!("\u{feff}{script}"))
            .map_err(|error| format!("Não foi possível criar script de impressão: {error}"))?;
        let mut cmd = Command::new("powershell");
        cmd.creation_flags(CREATE_NO_WINDOW)
            .args([
                "-NoProfile",
                "-STA",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &script_path.to_string_lossy(),
            ])
            .env("TRAZO_PRINT_MANIFEST", &job.manifest_path)
            .env("TRAZO_PRINT_DOC_NAME", &doc_name);
        if let Some(printer) = options.printer.as_deref().map(str::trim)
            && !printer.is_empty()
        {
            cmd.env("TRAZO_PRINT_PRINTER", printer);
        }
        let output = cmd
            .output()
            .map_err(|error| format!("Não foi possível acionar a impressão no Windows: {error}"))?;
        let _ = fs::remove_file(&script_path);
        let _ = fs::remove_file(&job.manifest_path);
        for png in &job.png_paths {
            let _ = fs::remove_file(png);
        }
        let _ = fs::remove_file(&job.pdf_path);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if !output.status.success() {
            return Err(if stderr.is_empty() {
                "A impressão falhou no sistema.".to_owned()
            } else {
                format!("Erro ao imprimir: {stderr}")
            });
        }
        if stdout.lines().any(|l| l.trim() == "CANCELLED") {
            return Ok("Impressão cancelada.".to_owned());
        }
        if let Some(line) = stdout
            .lines()
            .find_map(|l| l.trim().strip_prefix("PRINTED:"))
        {
            let mut parts = line.splitn(2, ':');
            let count = parts
                .next()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(job.page_count);
            let printer_name = parts.next().map(str::trim).filter(|s| !s.is_empty());
            let pages_lbl = if count == 1 {
                "1 folha".to_owned()
            } else {
                format!("{count} folhas")
            };
            let target_lbl = match printer_name {
                Some(name) => format!(" para {name}"),
                None => String::new(),
            };
            let _ = summary_pages;
            return Ok(format!(
                "Impressão enviada{target_lbl} ({pages_lbl}{tiling_note}) {}.",
                job.scale_note
            ));
        }
        Err(if stderr.is_empty() {
            "A impressora não confirmou o recebimento do trabalho de impressão.".to_owned()
        } else {
            format!("Erro ao imprimir: {stderr}")
        })
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = doc_name;
        let _ = fs::remove_file(&job.manifest_path);
        for png in &job.png_paths {
            let _ = fs::remove_file(png);
        }
        if options.use_system_dialog {
            let opener = if cfg!(target_os = "macos") {
                "open"
            } else {
                "xdg-open"
            };
            Command::new(opener)
                .arg(&job.pdf_path)
                .spawn()
                .map_err(|error| {
                    format!("Não foi possível abrir o visualizador de impressão: {error}")
                })?;
            Ok(format!(
                "Prancha aberta ({summary_pages}{tiling_note}) {} para impressão no sistema.",
                job.scale_note
            ))
        } else {
            let args = unix_lp_args(&job.pdf_path, options);
            let output = Command::new("lp")
                .args(&args)
                .output()
                .map_err(|error| format!("Não foi possível enviar para a impressora: {error}"))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                return Err(format!("Erro ao imprimir: {stderr}"));
            }
            Ok(format!(
                "Impressão enviada ({summary_pages}{tiling_note}) {}.",
                job.scale_note
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        geometry::Point,
        sheet::{DrawingScale, Orientation, PaperSize, SheetLayout},
    };

    #[test]
    fn sheet_preview_renders_exact_aspect_ratio_and_rgba_buffer() {
        let mut project = Project::default();
        project.sheet = SheetLayout::standard(PaperSize::A3, Orientation::Landscape);
        project.sheet.scale = DrawingScale::S1_50;
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();

        let preview = render_sheet_preview(&project, false, 420).unwrap();
        assert_eq!(preview.width, 420);
        assert!(preview.height > 280 && preview.height < 310);
        assert_eq!(preview.rgba.len(), preview.width * preview.height * 4);
        assert_eq!(preview.sheet_mm, (420.0, 297.0));
        assert_eq!(preview.scale_label, "1:50");
        assert!((preview.mm_per_meter - 20.0).abs() < 1e-6);
        assert!(preview.fits);
        // Must contain both white background pixels and non-white drawn ink.
        assert!(
            preview
                .rgba
                .as_chunks::<4>()
                .0
                .contains(&[255, 255, 255, 255])
        );
        assert!(preview.rgba.as_chunks::<4>().0.iter().any(|p| p[0] < 100));
    }

    #[test]
    fn physical_dimensions_convert_accurately_to_hundredths_of_inch_and_dpi() {
        // A4 portrait: 210 × 297 mm ≈ 827 × 1169 hundredths of an inch.
        assert_eq!(sheet_hundredths_of_inch(210.0, 297.0), (827, 1169));
        // A3 landscape at 300 DPI: 420 mm = 4961 px, 297 mm = 3508 px.
        assert_eq!(sheet_pixels_at_dpi(420.0, 297.0, 300, 7200), (4961, 3508));
        // A0 capped cleanly without losing aspect ratio.
        let (w, h) = sheet_pixels_at_dpi(1189.0, 841.0, 300, 7200);
        assert_eq!(w, 7200);
        assert!((f64::from(w) / f64::from(h) - 1189.0 / 841.0).abs() < 0.01);
    }

    #[test]
    fn windows_print_script_and_unix_lp_args_preserve_exact_scale_settings() {
        let opts = PrintOptions {
            copies: 2,
            dpi: 300,
            monochrome: true,
            printer: Some("HP DesignJet".to_owned()),
            use_system_dialog: true,
            ..Default::default()
        };
        let script = windows_print_script(
            Path::new(r"C:\Temp\prancha.png"),
            (420.0, 297.0),
            &opts,
            "Casa Térrea",
        );
        assert!(script.contains("PrintDialog"));
        assert!(script.contains("Copies = 2"));
        assert!(script.contains("HP DesignJet"));
        assert!(script.contains("Landscape = $true"));
        assert!(script.contains("RectangleF(0, 0, 1654, 1169)"));

        let lp = unix_lp_args(Path::new("/tmp/prancha.pdf"), &opts);
        assert!(lp.contains(&"fit-to-page=false".to_owned()));
        assert!(lp.contains(&"scaling=100".to_owned()));
        assert!(lp.contains(&"HP DesignJet".to_owned()));

        // Unicode curly quotes (PowerShell single-quote delimiters) must be escaped.
        let tricky = windows_print_script(
            Path::new(r"C:\Temp\prancha.png"),
            (420.0, 297.0),
            &opts,
            "Casa d’Água; ‘test’\nline2",
        );
        assert!(tricky.contains("Casa d’’Água; ‘‘test’’ line2"));

        let multi = windows_multipage_print_script_from_env(&opts);
        assert!(multi.contains("TRAZO_PRINT_MANIFEST"));
        assert!(multi.contains("Resolve-TrazoPaperSize"));
        assert!(multi.contains("HardMarginX"));
        assert!(multi.contains("DrawW"));
        assert!(multi.contains("DrawH"));
        assert!(multi.contains("CultureInfo]::InvariantCulture"));
        assert!(multi.contains("$ErrorActionPreference = 'Stop'"));
        assert!(multi.contains("add_QueryPageSettings"));
        assert!(multi.contains("AllowSomePages = $true"));
        assert!(multi.contains("HasMorePages"));
        assert!(multi.contains("SomePages"));
    }

    #[test]
    fn print_pipeline_supports_single_or_multiple_disciplines_sheet_set_and_a4_tiling() {
        use crate::domain::sheet_set::SheetContent;
        use crate::io::print_tiling::{TileJoinMode, TileOrientation, TilePaper};

        let mut project = Project::default();
        project.name = "Residência Teste".to_owned();
        project.sheet = SheetLayout::standard(PaperSize::A2, Orientation::Portrait);
        project.sheet.scale = DrawingScale::S1_100;
        project
            .add_room(Point::new(0.0, 0.0), Point::new(6.0, 8.0), "Sala")
            .unwrap();
        project.generate_structure();
        project.generate_electrical_points();

        // 1. Only Electrical discipline sheet.
        let elec_opts = PrintOptions {
            target: PrintTarget::Disciplines(vec![Discipline::Electrical]),
            ..Default::default()
        };
        let elec_pages = build_print_pages(&project, &elec_opts).unwrap();
        assert_eq!(elec_pages.len(), 1);
        assert_eq!(elec_pages[0].label, "Elétrica");
        assert!(elec_pages[0].tile_code.is_none());
        assert!(elec_pages[0].svg.contains("Elétrica") || elec_pages[0].svg.contains("Elétrico"));
        assert!(elec_pages[0].svg.contains("data-contrast-veil=\"true\""));

        // 2. Electrical + Foundations bundle paginates 01/02 and 02/02.
        let bundle_opts = PrintOptions {
            target: PrintTarget::Disciplines(vec![Discipline::Electrical, Discipline::Foundations]),
            ..Default::default()
        };
        let bundle_pages = build_print_pages(&project, &bundle_opts).unwrap();
        assert_eq!(bundle_pages.len(), 2);
        assert!(bundle_pages[0].svg.contains("01/02"));
        assert!(bundle_pages[1].svg.contains("02/02"));
        assert!(bundle_pages[1].svg.contains("Planta de Fundações"));

        // 3. Foundations A2 Portrait tiled onto A4 sheets (TapeBack, no-cut) with assembly map.
        let tiled_opts = PrintOptions {
            target: PrintTarget::Disciplines(vec![Discipline::Foundations]),
            tiling: TileSettings {
                enabled: true,
                paper: TilePaper::A4,
                orientation: TileOrientation::Auto,
                join_mode: TileJoinMode::TapeBack,
                margin_mm: 6,
                overlap_mm: 15,
                alignment_marks: true,
                show_minimap: true,
                include_assembly_map: true,
                keep_exact_scale: true,
            },
            ..Default::default()
        };
        let tiled_pages = build_print_pages(&project, &tiled_opts).unwrap();
        // 1 assembly map + 4 A4 tiles = 5 pages.
        assert_eq!(tiled_pages.len(), 5);
        assert!(tiled_pages[0].tile_code.is_none());
        assert!(tiled_pages[0].label.contains("Guia de montagem"));
        assert_eq!(tiled_pages[1].tile_code.as_deref(), Some("A1"));
        assert!(tiled_pages[1].label.contains("Fundações"));

        let full_prev = render_print_preview(&project, &tiled_opts, 0, None, 320).unwrap();
        assert!(
            full_prev
                .tile_plan
                .as_ref()
                .is_some_and(TilePlan::needs_tiling)
        );
        assert_eq!(full_prev.total_job_pages, 5);
        assert!(full_prev.tile_index.is_none());

        let tile_prev = render_print_preview(&project, &tiled_opts, 0, Some(1), 320).unwrap();
        assert_eq!(tile_prev.tile_index, Some(1));
        assert!(tile_prev.tile_label.as_deref().unwrap().contains("A1"));

        // Export tiled PDF and confirm multi-page PDF output.
        let pdf_path = std::env::temp_dir().join(format!(
            "trazo-tiled-foundations-{}.pdf",
            std::process::id()
        ));
        let exported_pages = export_print_pdf(&project, &tiled_opts, &pdf_path).unwrap();
        assert_eq!(exported_pages, 5);
        let bytes = fs::read(&pdf_path).unwrap();
        let _ = fs::remove_file(&pdf_path);
        assert!(bytes.starts_with(b"%PDF"));
        assert!(String::from_utf8_lossy(&bytes).contains("/Count 5"));

        // 4. SheetSet target prints only the selected sheet item(s).
        let sec_id = project.add_default_section(true).unwrap();
        let base = project.sheet.clone();
        let _s1 = project
            .sheet_set
            .add_sheet("Planta", SheetContent::FloorPlan, &base);
        let s2 =
            project
                .sheet_set
                .add_sheet("Corte AA", SheetContent::Section { id: sec_id }, &base);
        let set_opts = PrintOptions {
            target: PrintTarget::SheetSet(vec![s2]),
            ..Default::default()
        };
        let set_pages = build_print_pages(&project, &set_opts).unwrap();
        assert_eq!(set_pages.len(), 1);
        assert!(set_pages[0].svg.contains("data-conteudo=\"corte\""));
    }

    #[test]
    fn mosaic_keep_exact_scale_expands_sheet_instead_of_shrinking_long_lot() {
        let mut project = Project::default();
        project.sheet = SheetLayout::standard(PaperSize::A1, Orientation::Landscape);
        project.sheet.scale = DrawingScale::S1_50;
        project
            .add_room(Point::new(0.0, 0.0), Point::new(10.0, 50.0), "Terreno")
            .unwrap();

        // With keep_exact_scale = true (default in mosaic), the 10×50 m lot stays at 1:50
        // and expands onto a compact 2×4 A4 Portrait mosaic (420 × 1188 mm = 8 sheets).
        let exact_opts = PrintOptions {
            target: PrintTarget::Disciplines(vec![Discipline::Architecture]),
            tiling: TileSettings {
                enabled: true,
                keep_exact_scale: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let exact_sources = build_source_sheets(&project, &exact_opts);
        assert_eq!(exact_sources.len(), 1);
        assert_eq!(exact_sources[0].scale_label, "1:50");
        assert!(!exact_sources[0].scale_was_shrunk);
        assert!(exact_sources[0].sheet_expanded_for_scale);
        assert!(
            exact_sources[0]
                .svg
                .contains("data-escala-efetiva=\"1:50\"")
        );
        let exact_pages = build_print_pages(&project, &exact_opts).unwrap();
        assert_eq!(exact_pages.len(), 8);
        assert!(exact_pages[0].svg.contains("1/8 · 1:50"));

        // With keep_exact_scale = false, fixed A1 Landscape shrinks to 1:125 and reports
        // the real effective scale honestly on both preview metadata and tile badges.
        let fixed_opts = PrintOptions {
            target: PrintTarget::Disciplines(vec![Discipline::Architecture]),
            tiling: TileSettings {
                enabled: true,
                keep_exact_scale: false,
                ..Default::default()
            },
            ..Default::default()
        };
        let fixed_sources = build_source_sheets(&project, &fixed_opts);
        assert!(fixed_sources[0].scale_was_shrunk);
        assert_ne!(fixed_sources[0].scale_label, "1:50");
        let fixed_pages = build_print_pages(&project, &fixed_opts).unwrap();
        assert!(fixed_pages[0].svg.contains(&format!(
            "1/{} · {}",
            fixed_pages.len(),
            fixed_sources[0].scale_label
        )));
    }

    #[test]
    fn summarize_job_scale_reports_shrunk_and_exact_mosaic_honestly() {
        let mut project = Project::default();
        project.sheet = SheetLayout::standard(PaperSize::A4, Orientation::Portrait);
        project.sheet.scale = DrawingScale::S1_50;
        project
            .add_room(Point::new(0.0, 0.0), Point::new(12.0, 30.0), "Casa")
            .unwrap();

        let fixed_opts = PrintOptions {
            target: PrintTarget::Disciplines(vec![Discipline::Architecture]),
            ..Default::default()
        };
        let fixed_sources = build_source_sheets(&project, &fixed_opts);
        assert!(fixed_sources[0].scale_was_shrunk);
        let summary = summarize_job_scale(&fixed_sources);
        assert!(summary.contains(&fixed_sources[0].scale_label));
        assert!(summary.contains("1:50"));
        assert!(summary.contains("reduzida"));

        let mosaic_opts = PrintOptions {
            target: PrintTarget::Disciplines(vec![Discipline::Architecture]),
            tiling: TileSettings {
                enabled: true,
                keep_exact_scale: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let mosaic_sources = build_source_sheets(&project, &mosaic_opts);
        assert!(!mosaic_sources[0].scale_was_shrunk);
        assert_eq!(
            summarize_job_scale(&mosaic_sources),
            "em escala exata (1:50)"
        );
    }

    #[test]
    fn mosaic_keeps_exact_scale_for_electrical_discipline_and_plan_view() {
        let mut project = Project::default();
        project.sheet = SheetLayout::standard(PaperSize::A4, Orientation::Portrait);
        project.sheet.scale = DrawingScale::S1_50;
        project
            .add_room(Point::new(0.0, 0.0), Point::new(10.0, 26.0), "Planta Longa")
            .unwrap();
        project.generate_electrical_points();
        let pv_id = project
            .graphics
            .add_view("Elétrica 1:50", None, DrawingScale::S1_50)
            .unwrap();
        project.graphics.active_view = Some(pv_id);

        let opts = PrintOptions {
            target: PrintTarget::Disciplines(vec![Discipline::Electrical]),
            tiling: TileSettings {
                enabled: true,
                keep_exact_scale: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let sources = build_source_sheets(&project, &opts);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].scale_label, "1:50");
        assert!(!sources[0].scale_was_shrunk);
        assert!(sources[0].svg.contains("data-escala-efetiva=\"1:50\""));
    }
}
