//! 1:1 exact-scale poster / mosaic tiling for printing large architectural
//! sheets (A3, A2, A1, A0) on standard A4 or A3 office/home printers and
//! assembling them **without cutting any sheet** — either edge-to-edge with
//! tape on the back (`TapeBack`) or overlapping onto a glue strip using the
//! factory-cut paper edges (`GlueOverlap`).

use std::fmt::Write as _;

/// Physical paper size loaded in the user's printer for tiled assembly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TilePaper {
    #[default]
    A4,
    A3,
}

impl TilePaper {
    pub const ALL: [Self; 2] = [Self::A4, Self::A3];

    pub fn short_name(self) -> &'static str {
        match self {
            Self::A4 => "A4",
            Self::A3 => "A3",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::A4 => "A4 (210 × 297 mm)",
            Self::A3 => "A3 (297 × 420 mm)",
        }
    }

    /// Physical `(width_mm, height_mm)` for the given orientation.
    pub fn size_mm(self, landscape: bool) -> (f64, f64) {
        let (short, long) = match self {
            Self::A4 => (210.0, 297.0),
            Self::A3 => (297.0, 420.0),
        };
        if landscape {
            (long, short)
        } else {
            (short, long)
        }
    }
}

/// Orientation choice for individual tile sheets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TileOrientation {
    /// Picks Portrait or Landscape automatically to minimize total sheets.
    #[default]
    Auto,
    Portrait,
    Landscape,
}

impl TileOrientation {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Portrait, Self::Landscape];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Portrait => "Retrato",
            Self::Landscape => "Paisagem",
        }
    }
}

/// How adjacent uncut sheets are joined after printing (always without scissors).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TileJoinMode {
    /// Fold the printable white border (`fold_mm`, default 6 mm) backwards with
    /// a ruler (no scissors) and glue/tape the crease directly onto the neighbor's
    /// shaded alignment line so drawn lines meet with **0 mm white gap**.
    #[default]
    GlueOverlap,
    /// Butt the factory-cut edges of adjacent sheets directly against each other
    /// (0 mm overlap, no folding) and join them with adhesive tape on the back.
    TapeBack,
}

impl TileJoinMode {
    pub const ALL: [Self; 2] = [Self::GlueOverlap, Self::TapeBack];

    pub fn label(self) -> &'static str {
        match self {
            Self::GlueOverlap => "Cola / dobrar margem (sem espaço)",
            Self::TapeBack => "Fita atrás (encostar sem dobrar)",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::GlueOverlap => "Cola/Dobra",
            Self::TapeBack => "Fita atrás",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::GlueOverlap => "cola",
            Self::TapeBack => "fita-atras",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::GlueOverlap => {
                "Sem tesoura e sem falha branca: dobre a margem esquerda/topo na linha azul com uma régua e cole sobre a faixa azul da folha vizinha."
            }
            Self::TapeBack => {
                "Encoste as bordas originais sem dobrar e passe fita atrás (escala 1:1 exata; impressoras com margem física deixam ~3–5 mm em branco na emenda)."
            }
        }
    }
}

/// Configuration for splitting a large technical sheet into 1:1 physical tiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileSettings {
    /// When `true`, sheets larger than `paper` are split into an assembly grid.
    pub enabled: bool,
    /// Physical sheet size loaded in the printer (default: A4).
    pub paper: TilePaper,
    /// Orientation of each tile sheet (default: Auto = fewest sheets).
    pub orientation: TileOrientation,
    /// How adjacent uncut sheets are joined (fold+glue zero-gap vs. butt+tape).
    pub join_mode: TileJoinMode,
    /// In `GlueOverlap`, width of the left/top white-margin fold strip (mm,
    /// default 6 mm so it clears HP/Epson 3–4 mm unprintable borders). In
    /// `TapeBack`, safe inset from the edge for alignment ticks and corner tags.
    pub margin_mm: u16,
    /// Glue overlap strip width between adjacent tiles (in mm) when
    /// `join_mode == TileJoinMode::GlueOverlap`. Ignored in `TapeBack` mode.
    pub overlap_mm: u16,
    /// Draw edge alignment ticks, fold guides, neighbor hints and (in glue mode)
    /// the glue overlap strip. Never draws scissor/cut icons.
    pub alignment_marks: bool,
    /// Draw a compact miniature grid in each tile corner highlighting its position.
    pub show_minimap: bool,
    /// Prepend an overview page showing the full sheet overlaid with numbered tile cells.
    pub include_assembly_map: bool,
    /// When `true` (default), if the chosen drawing scale does not fit inside
    /// the selected paper size (e.g. a 10×50 m lot at 1:50 on A1 Landscape),
    /// automatically size the mosaic sheet to the smallest exact tile grid that
    /// holds the plan at the requested scale instead of shrinking it.
    pub keep_exact_scale: bool,
}

impl Default for TileSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            paper: TilePaper::A4,
            orientation: TileOrientation::Auto,
            join_mode: TileJoinMode::GlueOverlap,
            margin_mm: 6,
            overlap_mm: 12,
            alignment_marks: true,
            show_minimap: true,
            include_assembly_map: false,
            keep_exact_scale: true,
        }
    }
}

/// One cell in the 1:1 poster assembly grid.
#[derive(Clone, Debug, PartialEq)]
pub struct TileCell {
    /// 0-based row (top → bottom) and column (left → right).
    pub row: usize,
    pub col: usize,
    /// 1-based sequential tile number (`1..=cols*rows`).
    pub index: usize,
    /// Human-friendly grid coordinate (`A1`, `A2`, ..., `B1`, `B2`, ...).
    pub code: String,
    /// Origin of this tile's clipped window in original sheet millimetres.
    pub src_x: f64,
    pub src_y: f64,
    /// Visible width and height cropped from the original sheet, in millimetres (1:1).
    pub vis_w: f64,
    pub vis_h: f64,
    /// X coordinate on the tile sheet (mm) where the right neighbor's uncut left
    /// edge aligns in `GlueOverlap` mode (`None` in `TapeBack` mode).
    pub join_right_x: Option<f64>,
    /// Y coordinate on the tile sheet (mm) where the bottom neighbor's uncut top
    /// edge aligns in `GlueOverlap` mode (`None` in `TapeBack` mode).
    pub join_bottom_y: Option<f64>,
}

/// Computed 1:1 grid layout splitting a large sheet onto `TilePaper` sheets.
#[derive(Clone, Debug, PartialEq)]
pub struct TilePlan {
    pub sheet_mm: (f64, f64),
    pub tile_mm: (f64, f64),
    pub landscape: bool,
    pub paper: TilePaper,
    pub join_mode: TileJoinMode,
    pub margin_mm: f64,
    pub fold_mm: f64,
    pub overlap_mm: f64,
    pub content_w_mm: f64,
    pub content_h_mm: f64,
    pub step_x_mm: f64,
    pub step_y_mm: f64,
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<TileCell>,
}

/// One ready-to-print / ready-to-PDF physical page generated by the tiler.
#[derive(Clone, Debug)]
pub struct TiledPage {
    pub svg: String,
    pub paper_mm: (f64, f64),
    pub label: String,
    pub code: Option<String>,
}

/// Converts a 0-based row index to Excel-style letters (`0 -> A`, `25 -> Z`, `26 -> AA`).
pub fn row_letters(mut row: usize) -> String {
    let mut chars = Vec::new();
    loop {
        let rem = (row % 26) as u8;
        chars.push((b'A' + rem) as char);
        if row < 26 {
            break;
        }
        row = row / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

pub fn cell_code(row: usize, col: usize) -> String {
    format!("{}{}", row_letters(row), col + 1)
}

impl TilePlan {
    /// Computes the exact 1:1 no-cut tile grid for `sheet_mm` using `settings`.
    ///
    /// Because sheets are assembled directly by their factory-cut physical
    /// edges without trimming, each tile's `(0, 0)` paper corner maps 1:1 to
    /// `(src_x, src_y)` on the source sheet, advancing by `tile_w` / `tile_h`
    /// in `TapeBack` mode or `tile_w - overlap` / `tile_h - overlap` in
    /// `GlueOverlap` mode.
    pub fn compute(sheet_mm: (f64, f64), settings: TileSettings) -> Self {
        let sheet_w = sheet_mm.0.max(10.0);
        let sheet_h = sheet_mm.1.max(10.0);

        let build_for = |landscape: bool| -> Self {
            let (tile_w, tile_h) = settings.paper.size_mm(landscape);
            let safe_inset = f64::from(settings.margin_mm.clamp(4, 20));
            let content_w = tile_w;
            let content_h = tile_h;
            let max_overlap = (tile_w.min(tile_h) * 0.25).floor();
            let (overlap, fold) = match settings.join_mode {
                TileJoinMode::TapeBack => (0.0, 0.0),
                TileJoinMode::GlueOverlap => (
                    f64::from(settings.overlap_mm).clamp(5.0, max_overlap),
                    safe_inset.clamp(5.0, 15.0),
                ),
            };
            let join_x = (content_w - overlap).max(fold + 20.0);
            let join_y = (content_h - overlap).max(fold + 20.0);
            let step_x = (join_x - fold).max(20.0);
            let step_y = (join_y - fold).max(20.0);

            // If the entire sheet already fits inside the physical tile paper
            // (within 0.5 mm tolerance), report 1×1 so callers know no tiling is needed.
            if sheet_w <= tile_w + 0.5 && sheet_h <= tile_h + 0.5 {
                return Self {
                    sheet_mm: (sheet_w, sheet_h),
                    tile_mm: (tile_w, tile_h),
                    landscape,
                    paper: settings.paper,
                    join_mode: settings.join_mode,
                    margin_mm: safe_inset,
                    fold_mm: fold,
                    overlap_mm: overlap,
                    content_w_mm: content_w,
                    content_h_mm: content_h,
                    step_x_mm: step_x,
                    step_y_mm: step_y,
                    cols: 1,
                    rows: 1,
                    cells: vec![TileCell {
                        row: 0,
                        col: 0,
                        index: 1,
                        code: cell_code(0, 0),
                        src_x: 0.0,
                        src_y: 0.0,
                        vis_w: sheet_w.min(content_w),
                        vis_h: sheet_h.min(content_h),
                        join_right_x: None,
                        join_bottom_y: None,
                    }],
                };
            }

            // In TapeBack mode allow a 1.2 mm ISO rounding tolerance (e.g. A1
            // 841 mm vs 4×A4 = 840 mm, A0 1189 mm vs 4×297 = 1188 mm) so ISO
            // sheets split into their exact mathematical 2/4/8/16 sheet count
            // without spawning an extra blank column for 1 mm of outer margin.
            let edge_tol = match settings.join_mode {
                TileJoinMode::TapeBack => 1.2,
                TileJoinMode::GlueOverlap => 0.5,
            };

            let cols = if sheet_w <= content_w + edge_tol {
                1
            } else {
                1 + ((sheet_w - content_w - edge_tol).max(0.0) / step_x)
                    .ceil()
                    .max(0.0) as usize
            };
            let rows = if sheet_h <= content_h + edge_tol {
                1
            } else {
                1 + ((sheet_h - content_h - edge_tol).max(0.0) / step_y)
                    .ceil()
                    .max(0.0) as usize
            };

            let mut cells = Vec::with_capacity(cols * rows);
            let mut idx = 0usize;
            for r in 0..rows {
                for c in 0..cols {
                    idx += 1;
                    let src_x = c as f64 * step_x;
                    let src_y = r as f64 * step_y;
                    let vis_w = (sheet_w - src_x).clamp(0.0, content_w);
                    let vis_h = (sheet_h - src_y).clamp(0.0, content_h);
                    let has_right = c + 1 < cols;
                    let has_bottom = r + 1 < rows;
                    let join_right_x =
                        (overlap > 0.0 && has_right && join_x < vis_w - 1e-3).then_some(join_x);
                    let join_bottom_y =
                        (overlap > 0.0 && has_bottom && join_y < vis_h - 1e-3).then_some(join_y);
                    cells.push(TileCell {
                        row: r,
                        col: c,
                        index: idx,
                        code: cell_code(r, c),
                        src_x,
                        src_y,
                        vis_w,
                        vis_h,
                        join_right_x,
                        join_bottom_y,
                    });
                }
            }

            Self {
                sheet_mm: (sheet_w, sheet_h),
                tile_mm: (tile_w, tile_h),
                landscape,
                paper: settings.paper,
                join_mode: settings.join_mode,
                margin_mm: safe_inset,
                fold_mm: fold,
                overlap_mm: overlap,
                content_w_mm: content_w,
                content_h_mm: content_h,
                step_x_mm: step_x,
                step_y_mm: step_y,
                cols,
                rows,
                cells,
            }
        };

        match settings.orientation {
            TileOrientation::Portrait => build_for(false),
            TileOrientation::Landscape => build_for(true),
            TileOrientation::Auto => {
                let p = build_for(false);
                let l = build_for(true);
                let p_count = p.cols * p.rows;
                let l_count = l.cols * l.rows;
                if l_count < p_count {
                    l
                } else if p_count < l_count {
                    p
                } else if sheet_w > sheet_h {
                    // Tie-breaker: match the source sheet's orientation.
                    l
                } else {
                    p
                }
            }
        }
    }

    pub fn needs_tiling(&self) -> bool {
        self.cols > 1 || self.rows > 1
    }

    pub fn tile_count(&self) -> usize {
        self.cells.len()
    }

    pub fn total_pages(&self, include_assembly_map: bool) -> usize {
        if !self.needs_tiling() {
            1
        } else {
            self.tile_count() + usize::from(include_assembly_map)
        }
    }

    pub fn orientation_label(&self) -> &'static str {
        if self.landscape {
            "Paisagem"
        } else {
            "Retrato"
        }
    }

    /// Snaps a minimum required sheet size `(min_w, min_h)` up to the smallest
    /// exact tile grid (`cols × rows`) for `settings`, minimizing total printer
    /// sheets while guaranteeing the full sheet fits with zero scale reduction.
    pub fn fit_sheet_mm(min_mm: (f64, f64), settings: TileSettings) -> (f64, f64) {
        let min_w = min_mm.0.clamp(100.0, 5000.0);
        let min_h = min_mm.1.clamp(100.0, 5000.0);
        let grid_for = |landscape: bool| -> (usize, f64, f64) {
            let (tile_w, tile_h) = settings.paper.size_mm(landscape);
            let safe_inset = f64::from(settings.margin_mm.clamp(4, 20));
            let max_overlap = (tile_w.min(tile_h) * 0.25).floor();
            let (overlap, fold) = match settings.join_mode {
                TileJoinMode::TapeBack => (0.0, 0.0),
                TileJoinMode::GlueOverlap => (
                    f64::from(settings.overlap_mm).clamp(5.0, max_overlap),
                    safe_inset.clamp(5.0, 15.0),
                ),
            };
            let step_x = (tile_w - overlap - fold).max(20.0);
            let step_y = (tile_h - overlap - fold).max(20.0);
            let cols = if min_w <= tile_w + 1e-3 {
                1
            } else {
                1 + ((min_w - tile_w) / step_x).ceil().max(0.0) as usize
            };
            let rows = if min_h <= tile_h + 1e-3 {
                1
            } else {
                1 + ((min_h - tile_h) / step_y).ceil().max(0.0) as usize
            };
            let w = (tile_w + (cols - 1) as f64 * step_x).clamp(100.0, 5000.0);
            let h = (tile_h + (rows - 1) as f64 * step_y).clamp(100.0, 5000.0);
            (cols * rows, w, h)
        };
        let (_, w, h) = match settings.orientation {
            TileOrientation::Portrait => grid_for(false),
            TileOrientation::Landscape => grid_for(true),
            TileOrientation::Auto => {
                let p = grid_for(false);
                let l = grid_for(true);
                if l.0 < p.0 {
                    l
                } else if p.0 < l.0 {
                    p
                } else if l.1 * l.2 < p.1 * p.2 {
                    l
                } else {
                    p
                }
            }
        };
        (w, h)
    }
}

fn escape_xml(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Extracts the inner body of a standalone SVG document (between `<svg ...>` and `</svg>`).
fn extract_svg_body(raw: &str) -> Option<&str> {
    let open_start = raw.find("<svg")?;
    let open_end = raw[open_start..].find('>')? + open_start;
    let close_start = raw.rfind("</svg>")?;
    (close_start > open_end).then(|| &raw[open_end + 1..close_start])
}

/// Computes symmetric alignment tick positions along a seam edge of length
/// `span` so adjacent sheets always share identical registration coordinates.
fn seam_tick_positions(span: f64, inset: f64) -> Vec<f64> {
    let lo = (inset + 16.0).min(span * 0.25);
    let hi = (span - inset - 16.0).max(span * 0.75);
    if span < 65.0 || (hi - lo) < 22.0 {
        vec![span * 0.5]
    } else {
        vec![lo, hi]
    }
}

/// Draws a crisp blue alignment tick with white halo so it stays legible over
/// any drawing line and prints cleanly inside the printer's printable area.
fn write_edge_tick(svg: &mut String, x1: f64, y1: f64, x2: f64, y2: f64) {
    let _ = writeln!(
        svg,
        "<g stroke-linecap=\"round\">\
         <line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"#ffffff\" stroke-width=\"0.95\" stroke-opacity=\"0.88\"/>\
         <line x1=\"{x1:.2}\" y1=\"{y1:.2}\" x2=\"{x2:.2}\" y2=\"{y2:.2}\" stroke=\"#216bd6\" stroke-width=\"0.34\"/>\
         </g>"
    );
}

/// Draws a technical registration crosshair at `(x, y)` on a glue guide line.
fn write_registration_mark(svg: &mut String, x: f64, y: f64) {
    let r = 1.6;
    let arm = 3.2;
    let _ = writeln!(
        svg,
        "<g fill=\"none\">\
         <circle cx=\"{x:.2}\" cy=\"{y:.2}\" r=\"{r:.2}\" stroke=\"#ffffff\" stroke-width=\"0.75\" stroke-opacity=\"0.85\"/>\
         <line x1=\"{:.2}\" y1=\"{y:.2}\" x2=\"{:.2}\" y2=\"{y:.2}\" stroke=\"#ffffff\" stroke-width=\"0.75\" stroke-opacity=\"0.85\"/>\
         <line x1=\"{x:.2}\" y1=\"{:.2}\" x2=\"{x:.2}\" y2=\"{:.2}\" stroke=\"#ffffff\" stroke-width=\"0.75\" stroke-opacity=\"0.85\"/>\
         <circle cx=\"{x:.2}\" cy=\"{y:.2}\" r=\"{r:.2}\" stroke=\"#216bd6\" stroke-width=\"0.24\"/>\
         <line x1=\"{:.2}\" y1=\"{y:.2}\" x2=\"{:.2}\" y2=\"{y:.2}\" stroke=\"#216bd6\" stroke-width=\"0.24\"/>\
         <line x1=\"{x:.2}\" y1=\"{:.2}\" x2=\"{x:.2}\" y2=\"{:.2}\" stroke=\"#216bd6\" stroke-width=\"0.24\"/>\
         </g>",
        x - arm,
        x + arm,
        y - arm,
        y + arm,
        x - arm,
        x + arm,
        y - arm,
        y + arm,
    );
}

/// Draws a miniature assembly grid positioned with top-left at `(x0, y0)`
/// highlighting `(active_row, active_col)`.
fn write_minimap_at(
    svg: &mut String,
    x0: f64,
    y0: f64,
    rows: usize,
    cols: usize,
    active_row: usize,
    active_col: usize,
) {
    let max_h = 6.2;
    let max_w = 16.0;
    let cell_s = (max_h / rows.max(1) as f64)
        .min(max_w / cols.max(1) as f64)
        .clamp(1.2, 2.8);
    let total_w = cell_s * cols as f64;
    let total_h = cell_s * rows as f64;
    let _ = writeln!(
        svg,
        "<g id=\"mosaico-minimapa\">\n\
         <rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"0.8\" fill=\"#ffffff\" fill-opacity=\"0.90\" stroke=\"#cbd5e1\" stroke-width=\"0.18\"/>",
        x0 - 0.8,
        y0 - 0.8,
        total_w + 1.6,
        total_h + 1.6,
    );
    for r in 0..rows {
        for c in 0..cols {
            let fill = if r == active_row && c == active_col {
                "#216bd6"
            } else {
                "#f1f5f9"
            };
            let _ = writeln!(
                svg,
                "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{cell_s:.2}\" height=\"{cell_s:.2}\" fill=\"{fill}\" stroke=\"#475569\" stroke-width=\"0.16\"/>",
                x0 + c as f64 * cell_s,
                y0 + r as f64 * cell_s
            );
        }
    }
    svg.push_str("</g>\n");
}

/// Builds an overview A4/A3 Assembly Key page displaying the entire large sheet
/// with the numbered tile grid (`A1`, `A2`, ...) and no-cut assembly instructions.
fn build_assembly_map_page(
    inner_body: &str,
    plan: &TilePlan,
    sheet_title: &str,
    scale_label: &str,
    paper_label: &str,
) -> TiledPage {
    let map_landscape = plan.sheet_mm.0 >= plan.sheet_mm.1;
    let (page_w, page_h) = plan.paper.size_mm(map_landscape);
    let (sw, sh) = plan.sheet_mm;
    let m = 10.0;
    let header_h = 16.0;
    let footer_h = 18.0;
    let box_x = m;
    let box_y = m + header_h;
    let box_w = page_w - 2.0 * m;
    let box_h = page_h - 2.0 * m - header_h - footer_h;

    let fit = (box_w / sw).min(box_h / sh);
    let draw_w = sw * fit;
    let draw_h = sh * fit;
    let ox = box_x + (box_w - draw_w) * 0.5;
    let oy = box_y + (box_h - draw_h) * 0.5;

    let title_esc = escape_xml(sheet_title);
    let scale_esc = escape_xml(scale_label);
    let paper_esc = escape_xml(paper_label);
    let tile_paper = plan.paper.short_name();
    let tile_orient = plan.orientation_label();
    let total_tiles = plan.tile_count();
    let mode_desc = match plan.join_mode {
        TileJoinMode::TapeBack => "Modo: Fita por trás (juntar bordas sem dobrar)".to_owned(),
        TileJoinMode::GlueOverlap => format!(
            "Modo: Cola com dobra de margem ({:.0} mm) · faixa de {:.0} mm · emenda sem espaço branco",
            plan.fold_mm, plan.overlap_mm
        ),
    };

    let mut svg = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{page_w:.2}mm\" height=\"{page_h:.2}mm\" viewBox=\"0 0 {page_w:.2} {page_h:.2}\" data-mosaico-mapa=\"true\" data-modo=\"{}\">\n\
         <rect width=\"{page_w:.2}\" height=\"{page_h:.2}\" fill=\"#ffffff\"/>\n\
         <rect x=\"{m:.2}\" y=\"{m:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"none\" stroke=\"#1d2836\" stroke-width=\"0.35\"/>\n\
         <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"4.2\" font-weight=\"700\" fill=\"#1d2836\">GUIA DE MONTAGEM (MOSAICO 1:1 SEM RECORTE) — {title_esc}</text>\n\
         <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.5\" fill=\"#475569\">Prancha original {paper_esc} ({sw:.0} × {sh:.0} mm) · Escala {scale_esc} · Grade {} × {} = {total_tiles} folhas {tile_paper} ({tile_orient}) · {mode_desc}</text>\n",
        plan.join_mode.slug(),
        page_w - 2.0 * m,
        page_h - 2.0 * m,
        m + 3.0,
        m + 6.5,
        m + 3.0,
        m + 11.5,
        plan.cols,
        plan.rows,
    );

    // Miniaturized preview of the full sheet.
    let _ = writeln!(
        svg,
        "<svg x=\"{ox:.2}\" y=\"{oy:.2}\" width=\"{draw_w:.2}\" height=\"{draw_h:.2}\" viewBox=\"0 0 {sw:.2} {sh:.2}\" overflow=\"hidden\">\n{inner_body}\n</svg>"
    );

    // Overlay the assembly grid cells and labels.
    let _ = writeln!(svg, "<g id=\"mosaico-grade-guia\">");
    for cell in &plan.cells {
        let cx0 = ox + cell.src_x * fit;
        let cy0 = oy + cell.src_y * fit;
        let nom_w = if cell.col + 1 < plan.cols {
            plan.step_x_mm
        } else {
            cell.vis_w
        };
        let nom_h = if cell.row + 1 < plan.rows {
            plan.step_y_mm
        } else {
            cell.vis_h
        };
        let cw = nom_w * fit;
        let ch = nom_h * fit;
        let font_sz = (cw.min(ch) * 0.28).clamp(3.2, 8.5);
        let _ = writeln!(
            svg,
            "<rect x=\"{cx0:.2}\" y=\"{cy0:.2}\" width=\"{cw:.2}\" height=\"{ch:.2}\" fill=\"#216bd6\" fill-opacity=\"0.05\" stroke=\"#216bd6\" stroke-width=\"0.40\" stroke-dasharray=\"2.2 1.2\"/>\n\
             <rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"1.2\" fill=\"#ffffff\" fill-opacity=\"0.88\" stroke=\"#216bd6\" stroke-width=\"0.25\"/>\n\
             <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"{font_sz:.2}\" font-weight=\"700\" fill=\"#1d4ed8\" text-anchor=\"middle\">{}</text>",
            cx0 + cw * 0.5 - font_sz * 1.15,
            cy0 + ch * 0.5 - font_sz * 0.72,
            font_sz * 2.3,
            font_sz * 1.35,
            cx0 + cw * 0.5,
            cy0 + ch * 0.5 + font_sz * 0.34,
            escape_xml(&cell.code)
        );
    }
    svg.push_str("</g>\n");

    // Step-by-step no-cut assembly instructions footer.
    let iy = page_h - m - footer_h + 2.5;
    let step2 = match plan.join_mode {
        TileJoinMode::TapeBack => {
            "2. Encoste as bordas originais das folhas vizinhas (alinhando as marcas azuis nas bordas), vire com cuidado e una com fita adesiva por trás.".to_owned()
        }
        TileJoinMode::GlueOverlap => format!(
            "2. Sem tesoura: apoie uma régua na linha azul ({:.0} mm) da borda esquerda/topo, dobre a margem branca para trás e cole sobre a faixa azul ({:.0} mm) da vizinha.",
            plan.fold_mm, plan.overlap_mm
        ),
    };
    let _ = writeln!(
        svg,
        "<rect x=\"{:.2}\" y=\"{iy:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"#f8fafc\" stroke=\"#cbd5e1\" stroke-width=\"0.25\"/>\n\
         <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.5\" font-weight=\"700\" fill=\"#1d2836\">COMO MONTAR EM ESCALA EXATA (1:1) — SEM RECORTAR:</text>\n\
         <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.25\" fill=\"#334155\">1. Imprima em 100% (Tamanho real / Sem ajustar à página) — não precisa recortar nenhuma folha.</text>\n\
         <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.25\" fill=\"#334155\">{}</text>\n\
         </svg>",
        m + 2.5,
        page_w - 2.0 * m - 5.0,
        footer_h - 4.5,
        m + 5.0,
        iy + 4.0,
        m + 5.0,
        iy + 8.0,
        m + 5.0,
        iy + 11.6,
        escape_xml(&step2),
    );

    TiledPage {
        svg,
        paper_mm: (page_w, page_h),
        label: format!("Guia de montagem ({paper_label} → {total_tiles}× {tile_paper})"),
        code: None,
    }
}

/// Splits a millimetre-accurate sheet SVG (`sheet_svg`, with physical size
/// `sheet_mm`) into exact 1:1 physical `TilePaper` pages ready to assemble
/// without cutting — either edge-to-edge with tape on the back (`TapeBack`)
/// or overlapping onto a glue strip (`GlueOverlap`).
///
/// If the sheet already fits on one `TilePaper` sheet (or `settings.enabled` is
/// false), returns the original sheet unmodified as a single [`TiledPage`].
pub fn tile_sheet_svg(
    sheet_svg: &str,
    sheet_mm: (f64, f64),
    sheet_title: &str,
    scale_label: &str,
    paper_label: &str,
    settings: TileSettings,
) -> Vec<TiledPage> {
    if !settings.enabled {
        return vec![TiledPage {
            svg: sheet_svg.to_owned(),
            paper_mm: sheet_mm,
            label: sheet_title.to_owned(),
            code: None,
        }];
    }
    let plan = TilePlan::compute(sheet_mm, settings);
    if !plan.needs_tiling() {
        return vec![TiledPage {
            svg: sheet_svg.to_owned(),
            paper_mm: sheet_mm,
            label: sheet_title.to_owned(),
            code: None,
        }];
    }
    let Some(inner_body) = extract_svg_body(sheet_svg) else {
        return vec![TiledPage {
            svg: sheet_svg.to_owned(),
            paper_mm: sheet_mm,
            label: sheet_title.to_owned(),
            code: None,
        }];
    };

    let mut pages = Vec::with_capacity(plan.total_pages(settings.include_assembly_map));
    if settings.include_assembly_map {
        pages.push(build_assembly_map_page(
            inner_body,
            &plan,
            sheet_title,
            scale_label,
            paper_label,
        ));
    }

    let (tile_w, tile_h) = plan.tile_mm;
    let inset = plan.margin_mm;
    let total_tiles = plan.tile_count();
    let scale_esc = escape_xml(scale_label);
    let mode_slug = plan.join_mode.slug();

    for cell in &plan.cells {
        let mut svg = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{tile_w:.2}mm\" height=\"{tile_h:.2}mm\" viewBox=\"0 0 {tile_w:.2} {tile_h:.2}\" data-mosaico=\"true\" data-modo=\"{mode_slug}\" data-peca=\"{}\" data-linha=\"{}\" data-coluna=\"{}\" data-total-pecas=\"{total_tiles}\">\n\
             <rect width=\"{tile_w:.2}\" height=\"{tile_h:.2}\" fill=\"#ffffff\"/>\n",
            escape_xml(&cell.code),
            cell.row + 1,
            cell.col + 1,
        );

        // Exact 1:1 physical crop anchored at paper origin (0, 0) so joining
        // uncut factory paper edges keeps 0.00 mm scale error across seams.
        let _ = writeln!(
            svg,
            "<svg x=\"0.00\" y=\"0.00\" width=\"{:.2}\" height=\"{:.2}\" viewBox=\"{:.2} {:.2} {:.2} {:.2}\" overflow=\"hidden\">\n{inner_body}\n</svg>",
            cell.vis_w, cell.vis_h, cell.src_x, cell.src_y, cell.vis_w, cell.vis_h
        );

        let has_right = cell.col + 1 < plan.cols;
        let has_bottom = cell.row + 1 < plan.rows;
        let has_left = cell.col > 0;
        let has_top = cell.row > 0;

        if settings.alignment_marks {
            let _ = writeln!(svg, "<g id=\"mosaico-marcas-alinhamento\">");
            let v_ticks = seam_tick_positions(cell.vis_h, inset);
            let h_ticks = seam_tick_positions(cell.vis_w, inset);
            let tick_outer = (inset - 2.0).max(1.5);
            let tick_inner = inset + 4.5;

            match plan.join_mode {
                TileJoinMode::TapeBack => {
                    // Edge-to-edge butt joint: matching blue ticks pointing to
                    // the factory paper edges + discreet neighbor hints.
                    if has_right {
                        let right_code = cell_code(cell.row, cell.col + 1);
                        for &ty in &v_ticks {
                            write_edge_tick(
                                &mut svg,
                                tile_w - tick_inner,
                                ty,
                                tile_w - tick_outer,
                                ty,
                            );
                        }
                        if cell.vis_h >= 45.0 {
                            let tx = tile_w - inset - 1.2;
                            let ty = cell.vis_h * 0.5;
                            let _ = writeln!(
                                svg,
                                "<text x=\"{tx:.2}\" y=\"{ty:.2}\" transform=\"rotate(-90 {tx:.2} {ty:.2})\" font-family=\"Arial, sans-serif\" font-size=\"2.0\" fill=\"#2563eb\" fill-opacity=\"0.82\" text-anchor=\"middle\">encostar borda → {} (fita atrás)</text>",
                                escape_xml(&right_code)
                            );
                        }
                    }
                    if has_left {
                        let left_code = cell_code(cell.row, cell.col - 1);
                        for &ty in &v_ticks {
                            write_edge_tick(&mut svg, tick_outer, ty, tick_inner, ty);
                        }
                        if cell.vis_h >= 45.0 {
                            let tx = inset + 2.4;
                            let ty = cell.vis_h * 0.5;
                            let _ = writeln!(
                                svg,
                                "<text x=\"{tx:.2}\" y=\"{ty:.2}\" transform=\"rotate(-90 {tx:.2} {ty:.2})\" font-family=\"Arial, sans-serif\" font-size=\"2.0\" fill=\"#2563eb\" fill-opacity=\"0.82\" text-anchor=\"middle\">← {} encostar borda (fita atrás)</text>",
                                escape_xml(&left_code)
                            );
                        }
                    }
                    if has_bottom {
                        let bottom_code = cell_code(cell.row + 1, cell.col);
                        for &tx in &h_ticks {
                            write_edge_tick(
                                &mut svg,
                                tx,
                                tile_h - tick_inner,
                                tx,
                                tile_h - tick_outer,
                            );
                        }
                        if cell.vis_w >= 45.0 {
                            let tx = cell.vis_w * 0.5;
                            let ty = tile_h - inset - 1.0;
                            let _ = writeln!(
                                svg,
                                "<text x=\"{tx:.2}\" y=\"{ty:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.0\" fill=\"#2563eb\" fill-opacity=\"0.82\" text-anchor=\"middle\">encostar borda ↓ {} (fita atrás)</text>",
                                escape_xml(&bottom_code)
                            );
                        }
                    }
                    if has_top {
                        let top_code = cell_code(cell.row - 1, cell.col);
                        for &tx in &h_ticks {
                            write_edge_tick(&mut svg, tx, tick_outer, tx, tick_inner);
                        }
                        if cell.vis_w >= 45.0 {
                            let tx = cell.vis_w * 0.5;
                            let ty = inset + 2.5;
                            let _ = writeln!(
                                svg,
                                "<text x=\"{tx:.2}\" y=\"{ty:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.0\" fill=\"#2563eb\" fill-opacity=\"0.82\" text-anchor=\"middle\">↑ {} encostar borda (fita atrás)</text>",
                                escape_xml(&top_code)
                            );
                        }
                    }
                }
                TileJoinMode::GlueOverlap => {
                    // Zero-gap no-scissors assembly: shaded right/bottom glue
                    // strips + printable blue fold-guide line at `fold` (6 mm)
                    // on the left/top edges of overlapping neighbors so folding
                    // the printer's white dead border backwards with a ruler
                    // joins ink-to-ink with 0.00 mm white gap.
                    let fold = plan.fold_mm;
                    if let Some(jx) = cell.join_right_x {
                        let ov_w = (cell.vis_w - jx).max(0.0);
                        let right_code = cell_code(cell.row, cell.col + 1);
                        let y_top = inset.min(cell.vis_h * 0.25);
                        let y_bot = (cell.vis_h - inset).max(y_top);
                        let _ = writeln!(
                            svg,
                            "<rect x=\"{jx:.2}\" y=\"0.00\" width=\"{ov_w:.2}\" height=\"{:.2}\" fill=\"#216bd6\" fill-opacity=\"0.08\" stroke=\"none\"/>\n\
                             <line x1=\"{jx:.2}\" y1=\"{y_top:.2}\" x2=\"{jx:.2}\" y2=\"{y_bot:.2}\" stroke=\"#216bd6\" stroke-width=\"0.28\" stroke-dasharray=\"3.0 1.6\"/>",
                            cell.vis_h,
                        );
                        for &ty in &v_ticks {
                            write_registration_mark(&mut svg, jx, ty);
                        }
                        if ov_w >= 5.0 && cell.vis_h >= 45.0 {
                            let tx = jx + (ov_w * 0.5).min(ov_w - 2.5).max(2.4);
                            let ty = cell.vis_h * 0.5;
                            let _ = writeln!(
                                svg,
                                "<text x=\"{tx:.2}\" y=\"{ty:.2}\" transform=\"rotate(-90 {tx:.2} {ty:.2})\" font-family=\"Arial, sans-serif\" font-size=\"2.1\" fill=\"#2563eb\" fill-opacity=\"0.85\" text-anchor=\"middle\">COLAR AQUI · ENCOSTAR DOBRA DE → {}</text>",
                                escape_xml(&right_code)
                            );
                        }
                    }

                    if let Some(jy) = cell.join_bottom_y {
                        let ov_h = (cell.vis_h - jy).max(0.0);
                        let bottom_code = cell_code(cell.row + 1, cell.col);
                        let x_left = inset.min(cell.vis_w * 0.25);
                        let x_right = (cell.vis_w - inset).max(x_left);
                        let _ = writeln!(
                            svg,
                            "<rect x=\"0.00\" y=\"{jy:.2}\" width=\"{:.2}\" height=\"{ov_h:.2}\" fill=\"#216bd6\" fill-opacity=\"0.08\" stroke=\"none\"/>\n\
                             <line x1=\"{x_left:.2}\" y1=\"{jy:.2}\" x2=\"{x_right:.2}\" y2=\"{jy:.2}\" stroke=\"#216bd6\" stroke-width=\"0.28\" stroke-dasharray=\"3.0 1.6\"/>",
                            cell.vis_w,
                        );
                        for &tx in &h_ticks {
                            write_registration_mark(&mut svg, tx, jy);
                        }
                        if ov_h >= 5.0 && cell.vis_w >= 45.0 {
                            let tx = cell.vis_w * 0.5;
                            let ty = jy + (ov_h * 0.5).min(ov_h - 2.0).max(2.6);
                            let _ = writeln!(
                                svg,
                                "<text x=\"{tx:.2}\" y=\"{ty:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.1\" fill=\"#2563eb\" fill-opacity=\"0.85\" text-anchor=\"middle\">COLAR AQUI · ENCOSTAR DOBRA DE ↓ {}</text>",
                                escape_xml(&bottom_code)
                            );
                        }
                    }

                    if has_left {
                        let left_code = cell_code(cell.row, cell.col - 1);
                        let y_top = inset.min(cell.vis_h * 0.25);
                        let y_bot = (cell.vis_h - inset).max(y_top);
                        let _ = writeln!(
                            svg,
                            "<rect x=\"0.00\" y=\"0.00\" width=\"{fold:.2}\" height=\"{:.2}\" fill=\"#94a3b8\" fill-opacity=\"0.10\" stroke=\"none\"/>\n\
                             <line x1=\"{fold:.2}\" y1=\"{y_top:.2}\" x2=\"{fold:.2}\" y2=\"{y_bot:.2}\" stroke=\"#216bd6\" stroke-width=\"0.24\" stroke-dasharray=\"1.8 1.4\"/>",
                            cell.vis_h,
                        );
                        for &ty in &v_ticks {
                            write_registration_mark(&mut svg, fold, ty);
                        }
                        if cell.vis_h >= 45.0 {
                            let tx = fold + 2.4;
                            let ty = cell.vis_h * 0.5;
                            let _ = writeln!(
                                svg,
                                "<text x=\"{tx:.2}\" y=\"{ty:.2}\" transform=\"rotate(-90 {tx:.2} {ty:.2})\" font-family=\"Arial, sans-serif\" font-size=\"1.85\" fill=\"#2563eb\" fill-opacity=\"0.82\" text-anchor=\"middle\">← dobrar nesta linha para trás e colar em {}</text>",
                                escape_xml(&left_code)
                            );
                        }
                    }

                    if has_top {
                        let top_code = cell_code(cell.row - 1, cell.col);
                        let x_left = inset.min(cell.vis_w * 0.25);
                        let x_right = (cell.vis_w - inset).max(x_left);
                        let _ = writeln!(
                            svg,
                            "<rect x=\"0.00\" y=\"0.00\" width=\"{:.2}\" height=\"{fold:.2}\" fill=\"#94a3b8\" fill-opacity=\"0.10\" stroke=\"none\"/>\n\
                             <line x1=\"{x_left:.2}\" y1=\"{fold:.2}\" x2=\"{x_right:.2}\" y2=\"{fold:.2}\" stroke=\"#216bd6\" stroke-width=\"0.24\" stroke-dasharray=\"1.8 1.4\"/>",
                            cell.vis_w,
                        );
                        for &tx in &h_ticks {
                            write_registration_mark(&mut svg, tx, fold);
                        }
                        if cell.vis_w >= 45.0 {
                            let tx = cell.vis_w * 0.5;
                            let ty = fold + 2.5;
                            let _ = writeln!(
                                svg,
                                "<text x=\"{tx:.2}\" y=\"{ty:.2}\" font-family=\"Arial, sans-serif\" font-size=\"1.85\" fill=\"#2563eb\" fill-opacity=\"0.82\" text-anchor=\"middle\">↑ dobrar nesta linha para trás e colar em {}</text>",
                                escape_xml(&top_code)
                            );
                        }
                    }
                }
            }
            svg.push_str("</g>\n");
        }

        // Compact corner assembly tag & mini-map tucked in the top-left safe
        // printable zone (never colliding with right/bottom glue strips or the
        // ABNT bottom-right title block).
        if settings.alignment_marks || settings.show_minimap {
            let bx = inset + 1.5;
            let by = inset + 1.5;
            let wide_enough = tile_w - inset * 2.0 - plan.overlap_mm >= 56.0;
            let pill_w = if wide_enough { 34.0 } else { 18.0 };
            let pill_h = 6.2;
            let _ = writeln!(
                svg,
                "<g id=\"mosaico-rodape\">\n\
                 <rect x=\"{bx:.2}\" y=\"{by:.2}\" width=\"{pill_w:.2}\" height=\"{pill_h:.2}\" rx=\"1.0\" fill=\"#ffffff\" fill-opacity=\"0.90\" stroke=\"#216bd6\" stroke-width=\"0.22\"/>\n\
                 <rect x=\"{bx:.2}\" y=\"{by:.2}\" width=\"9.5\" height=\"{pill_h:.2}\" rx=\"1.0\" fill=\"#216bd6\"/>\n\
                 <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"3.1\" font-weight=\"700\" fill=\"#ffffff\" text-anchor=\"middle\">{}</text>",
                bx + 4.75,
                by + 4.2,
                escape_xml(&cell.code),
            );
            if wide_enough {
                let _ = writeln!(
                    svg,
                    "<text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.1\" font-weight=\"700\" fill=\"#1d2836\">{}/{total_tiles} · {scale_esc}</text>\n\
                     <text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"1.8\" fill=\"#475569\">{} · 100%</text>",
                    bx + 11.2,
                    by + 2.7,
                    cell.index,
                    bx + 11.2,
                    by + 5.2,
                    escape_xml(plan.join_mode.short_label()),
                );
            } else {
                let _ = writeln!(
                    svg,
                    "<text x=\"{:.2}\" y=\"{:.2}\" font-family=\"Arial, sans-serif\" font-size=\"2.0\" font-weight=\"700\" fill=\"#1d2836\">{}/{total_tiles}</text>",
                    bx + 10.8,
                    by + 4.0,
                    cell.index,
                );
            }
            svg.push_str("</g>\n");

            if settings.show_minimap {
                let (mx, my) = if wide_enough {
                    (bx + pill_w + 2.0, by + 0.8)
                } else {
                    (bx + 0.8, by + pill_h + 2.0)
                };
                write_minimap_at(&mut svg, mx, my, plan.rows, plan.cols, cell.row, cell.col);
            }
        }

        svg.push_str("</svg>\n");
        pages.push(TiledPage {
            svg,
            paper_mm: (tile_w, tile_h),
            label: format!(
                "{sheet_title} · Peça {} ({}/{total_tiles})",
                cell.code, cell.index
            ),
            code: Some(cell.code.clone()),
        });
    }

    pages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_plan_supports_no_cut_tape_back_and_glue_overlap_at_exact_1_to_1_scale() {
        let tape = TileSettings {
            enabled: true,
            paper: TilePaper::A4,
            orientation: TileOrientation::Auto,
            join_mode: TileJoinMode::TapeBack,
            margin_mm: 6,
            overlap_mm: 15,
            alignment_marks: true,
            show_minimap: true,
            include_assembly_map: false,
            keep_exact_scale: true,
        };

        // A4 fits in 1×1 without tiling.
        let a4 = TilePlan::compute((210.0, 297.0), tape);
        assert!(!a4.needs_tiling());
        assert_eq!((a4.cols, a4.rows), (1, 1));

        // A3 Landscape (420 × 297 mm) in TapeBack uses exactly 2 A4 Portrait sheets.
        let a3_tape = TilePlan::compute((420.0, 297.0), tape);
        assert!(a3_tape.needs_tiling());
        assert!(!a3_tape.landscape);
        assert_eq!((a3_tape.cols, a3_tape.rows), (2, 1));
        assert_eq!(a3_tape.overlap_mm, 0.0);
        assert!(a3_tape.cells[0].join_right_x.is_none());
        assert!((a3_tape.cells[0].vis_w - 210.0).abs() < 1e-6);
        assert!((a3_tape.cells[1].src_x - 210.0).abs() < 1e-6);
        assert!(((a3_tape.cells[1].src_x + a3_tape.cells[1].vis_w) - 420.0).abs() < 1e-6);

        // A2 Portrait (420 × 594 mm) in TapeBack uses exactly 2×2 = 4 A4 Portrait sheets.
        let a2_tape = TilePlan::compute((420.0, 594.0), tape);
        assert!(a2_tape.needs_tiling());
        assert!(!a2_tape.landscape);
        assert_eq!((a2_tape.cols, a2_tape.rows), (2, 2));
        assert_eq!(a2_tape.tile_count(), 4);
        assert_eq!(a2_tape.cells[0].code, "A1");
        assert_eq!(a2_tape.cells[1].code, "A2");
        assert_eq!(a2_tape.cells[2].code, "B1");
        assert_eq!(a2_tape.cells[3].code, "B2");

        // A1 Landscape (841 × 594 mm) in TapeBack uses exact ISO 4×2 = 8 A4 Portrait sheets.
        let a1_tape = TilePlan::compute((841.0, 594.0), tape);
        assert!(!a1_tape.landscape);
        assert_eq!((a1_tape.cols, a1_tape.rows), (4, 2));

        // GlueOverlap (12 mm glue strip + 6 mm fold margin = 0 mm white gap, no scissors):
        let glue = TileSettings {
            join_mode: TileJoinMode::GlueOverlap,
            margin_mm: 6,
            overlap_mm: 12,
            ..tape
        };
        // A3 Landscape (420 × 297 mm) -> A4 Portrait 3×1 = 3 sheets.
        let a3_glue = TilePlan::compute((420.0, 297.0), glue);
        assert_eq!((a3_glue.cols, a3_glue.rows), (3, 1));
        assert_eq!(a3_glue.fold_mm, 6.0);
        assert_eq!(a3_glue.cells[0].join_right_x, Some(198.0));
        // Fold line on col 1 (`src_x + fold_mm`) aligns identically with glue line on col 0 (`src_x + join_right_x`).
        assert!(
            ((a3_glue.cells[0].src_x + 198.0) - (a3_glue.cells[1].src_x + a3_glue.fold_mm)).abs()
                < 1e-6
        );

        // A2 Portrait (420 × 594 mm) -> A4 Landscape 2×3 = 6 sheets (210 + 2×192 = 594 mm exact!).
        let a2_glue = TilePlan::compute((420.0, 594.0), glue);
        assert!(a2_glue.landscape);
        assert_eq!((a2_glue.cols, a2_glue.rows), (2, 3));
        assert_eq!(a2_glue.cells[0].join_right_x, Some(285.0));
        assert_eq!(a2_glue.cells[0].join_bottom_y, Some(198.0));
    }

    #[test]
    fn tiled_sheet_svgs_preserve_exact_1_to_1_scale_without_cut_instructions() {
        use crate::domain::{
            geometry::Point,
            model::Project,
            sheet::{DrawingScale, Orientation, PaperSize, SheetLayout},
        };

        let mut project = Project::default();
        project.name = "Sobrado & Anexo".to_owned();
        project.sheet = SheetLayout::standard(PaperSize::A2, Orientation::Portrait);
        project.sheet.scale = DrawingScale::S1_100;
        project
            .add_room(Point::new(0.0, 0.0), Point::new(8.0, 12.0), "Sala")
            .unwrap();

        let sheet_svg = crate::io::export::sheet::scaled_sheet_svg(&project);
        let tape_settings = TileSettings {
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
        };
        let pages = tile_sheet_svg(
            &sheet_svg,
            project.sheet.sheet_mm(),
            "Elétrica",
            "1:100",
            "A2",
            tape_settings,
        );
        // 1 assembly map + 4 A4 tiles = 5 pages.
        assert_eq!(pages.len(), 5);
        assert!(pages[0].svg.contains("data-mosaico-mapa=\"true\""));
        assert!(pages[1].svg.contains("data-modo=\"fita-atras\""));
        assert!(pages[1].svg.contains("data-peca=\"A1\""));
        assert!(pages[1].svg.contains("id=\"mosaico-marcas-alinhamento\""));
        assert!(pages[1].svg.contains("id=\"mosaico-minimapa\""));
        assert!(
            pages[1]
                .svg
                .contains("width=\"210.00mm\" height=\"297.00mm\"")
        );

        let opts = crate::io::export::svg2pdf_options();
        for p in &pages {
            assert!(!p.svg.contains("Cortar"), "must not ask user to cut sheets");
            assert!(
                !p.svg.contains("Recorte"),
                "must not ask user to trim sheets"
            );
            assert!(!p.svg.contains('✂'), "must not draw scissor icons");
            assert!(svg2pdf::usvg::Tree::from_str(&p.svg, &opts).is_ok());
        }
        let svgs: Vec<String> = pages.iter().map(|p| p.svg.clone()).collect();
        let pdf = crate::io::report::pages_to_pdf(&svgs).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
        assert!(String::from_utf8_lossy(&pdf).contains("/Count 5"));

        // GlueOverlap mode also generates valid no-cut SVGs with fold & glue guides.
        let glue_pages = tile_sheet_svg(
            &sheet_svg,
            project.sheet.sheet_mm(),
            "Elétrica",
            "1:100",
            "A2",
            TileSettings {
                join_mode: TileJoinMode::GlueOverlap,
                overlap_mm: 12,
                ..tape_settings
            },
        );
        // 1 assembly map + 6 A4 tiles = 7 pages.
        assert_eq!(glue_pages.len(), 7);
        assert!(glue_pages[1].svg.contains("data-modo=\"cola\""));
        assert!(glue_pages[1].svg.contains("COLAR AQUI"));
        assert!(glue_pages[2].svg.contains("dobrar nesta linha"));
        for p in &glue_pages {
            assert!(!p.svg.contains("Cortar"));
            assert!(!p.svg.contains("Recorte"));
            assert!(!p.svg.contains('✂'));
            assert!(svg2pdf::usvg::Tree::from_str(&p.svg, &opts).is_ok());
        }
    }
}
