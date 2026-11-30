//! The publisher (T-20): one pipeline for every export of a print set —
//! the job (which sheets, which formats, how files are named), the pages
//! prepared from a snapshot of the model (so the person keeps drawing), and
//! each format written atomically (a `.parte` file renamed when complete),
//! with cancellation between files and progress reported as it goes.

use std::path::{Path, PathBuf};

use crate::domain::{
    background::CancelToken,
    model::Project,
    publishing::{PrintSet, PublishFormat, recolor_svg, safe_file_name, sheet_file_name},
    schedules::{
        ScheduleTable,
        custom::{Cell, ScheduleResult},
    },
    sheet_set::{SheetContent, SheetItem},
};

/// Writes through a temporary file and a rename, so a cancelled or failed
/// export never leaves half a file under the real name.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temporary = path.with_extension(format!(
        "{}.parte",
        path.extension().and_then(|e| e.to_str()).unwrap_or("tmp")
    ));
    std::fs::write(&temporary, bytes)
        .map_err(|error| format!("Não foi possível gravar {}: {error}", path.display()))?;
    std::fs::rename(&temporary, path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        format!("Não foi possível gravar {}: {error}", path.display())
    })
}

/// A schedule table of text as a spreadsheet, numbers read back.
pub fn table_result(table: &ScheduleTable) -> ScheduleResult {
    let cell = |text: &str| {
        let plain = text.trim().replace('.', "").replace(',', ".");
        match plain.parse::<f64>() {
            Ok(value) if value.is_finite() && !text.trim().is_empty() => Cell::Number(value),
            _ if text.trim().is_empty() => Cell::Empty,
            _ => Cell::Text(text.to_owned()),
        }
    };
    let mut rows: Vec<Vec<Cell>> = table
        .rows
        .iter()
        .map(|row| row.iter().map(|c| cell(c)).collect())
        .collect();
    if let Some(footer) = &table.footer {
        rows.push(footer.iter().map(|c| cell(c)).collect());
    }
    ScheduleResult {
        title: table.title.clone(),
        headers: table.headers.clone(),
        numeric: vec![false; table.headers.len()],
        rows,
        elements: Vec::new(),
        groups: Vec::new(),
        totals: None,
    }
}

/// The sheets a set publishes: its own, every sheet of the set when it
/// names none, or the plan's sheet when there is no sheet set.
fn sheets_of(project: &Project, set: &PrintSet) -> Vec<SheetItem> {
    let all = &project.sheet_set.sheets;
    let chosen: Vec<SheetItem> = if set.sheets.is_empty() {
        all.clone()
    } else {
        set.sheets
            .iter()
            .filter_map(|id| all.iter().find(|sheet| sheet.id == *id).cloned())
            .collect()
    };
    if !chosen.is_empty() {
        return chosen;
    }
    let mut temporary = project.clone();
    let base = temporary.sheet.clone();
    let id = temporary
        .sheet_set
        .add_sheet("Planta Baixa", SheetContent::FloorPlan, &base);
    temporary
        .sheet_set
        .sheets
        .into_iter()
        .filter(|sheet| sheet.id == id)
        .collect()
}

/// The plan a sheet shows, for its DXF.
fn sheet_plan(project: &Project, sheet: &SheetItem) -> Project {
    match sheet.content {
        SheetContent::PlanView { id } => {
            project.for_plan_view(id).unwrap_or_else(|| project.clone())
        }
        _ => project.clone(),
    }
}

/// Publishes `set` into `out_dir`; `progress` hears (done, total, file).
/// Returns the files written.
pub fn publish(
    project: &Project,
    set: &PrintSet,
    out_dir: &Path,
    date: &str,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<Vec<PathBuf>, String> {
    std::fs::create_dir_all(out_dir)
        .map_err(|error| format!("Não foi possível criar {}: {error}", out_dir.display()))?;
    let sheets = sheets_of(project, set);
    let per_sheet: Vec<PublishFormat> = set
        .formats
        .iter()
        .copied()
        .filter(|f| f.per_sheet())
        .collect();
    let package: Vec<PublishFormat> = set
        .formats
        .iter()
        .copied()
        .filter(|f| !f.per_sheet())
        .collect();
    let total = sheets.len() * per_sheet.len() + package.len();
    let mut written = Vec::new();
    let mut done = 0;
    let stem_of = |sheet: &SheetItem| sheet_file_name(&set.naming, project, sheet, date);
    for sheet in &sheets {
        // Prepared once per sheet, written in every format.
        let svg = recolor_svg(
            &super::export::sheet::scaled_sheet_item_svg(project, sheet),
            set.color,
        );
        for format in &per_sheet {
            if cancel.is_cancelled() {
                return Err("Publicação cancelada.".to_owned());
            }
            let suffix = if matches!(format, PublishFormat::PdfA)
                && per_sheet.contains(&PublishFormat::Pdf)
            {
                "_PDFA"
            } else {
                ""
            };
            let path = out_dir.join(format!("{}{suffix}.{}", stem_of(sheet), format.extension()));
            let bytes = match format {
                PublishFormat::Pdf => super::report::pages_to_pdf(std::slice::from_ref(&svg))?,
                PublishFormat::PdfA => {
                    let label = format!("{} {}", sheet.number, sheet.title);
                    super::pdfa::pages_to_pdf_a(&[(svg.clone(), label)], &project.name)?
                }
                PublishFormat::Svg => svg.clone().into_bytes(),
                PublishFormat::Dxf => {
                    super::dxf::to_dxf_string(&sheet_plan(project, sheet)).into_bytes()
                }
                _ => continue,
            };
            atomic_write(&path, &bytes)?;
            done += 1;
            progress(done, total, &path.display().to_string());
            written.push(path);
        }
    }
    let project_stem = safe_file_name(&project.name);
    for format in &package {
        if cancel.is_cancelled() {
            return Err("Publicação cancelada.".to_owned());
        }
        let (path, bytes) = match format {
            PublishFormat::QuantitiesXlsx => {
                let table = crate::domain::quantities::build_quantities_schedule(project);
                (
                    out_dir.join(format!("{project_stem}_quantitativos_{date}.xlsx")),
                    super::office::schedule_xlsx(&table_result(&table))?,
                )
            }
            PublishFormat::Memorial => {
                let mut pages = super::report::report_pages(project, date);
                pages.extend(super::report::drawing_pages(project));
                let pages: Vec<String> = pages
                    .iter()
                    .map(|page| recolor_svg(page, set.color))
                    .collect();
                let bytes = if set.formats.contains(&PublishFormat::PdfA) {
                    let labelled: Vec<(String, String)> = pages
                        .into_iter()
                        .enumerate()
                        .map(|(index, page)| (page, format!("Memorial · página {}", index + 1)))
                        .collect();
                    super::pdfa::pages_to_pdf_a(&labelled, &project.name)?
                } else {
                    super::report::pages_to_pdf(&pages)?
                };
                (
                    out_dir.join(format!("{project_stem}_memorial_{date}.pdf")),
                    bytes,
                )
            }
            _ => continue,
        };
        atomic_write(&path, &bytes)?;
        done += 1;
        progress(done, total, &path.display().to_string());
        written.push(path);
    }
    Ok(written)
}

/// Today as `2026-11-30` (UTC), for file names.
pub fn file_date() -> String {
    let parts: Vec<String> = super::report::today()
        .split('/')
        .map(str::to_owned)
        .collect();
    match parts.as_slice() {
        [day, month, year] => format!("{year}-{month}-{day}"),
        _ => "data".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{geometry::Point, publishing::DEFAULT_NAMING};

    #[test]
    fn one_click_publishes_every_format_with_standard_names_and_can_be_cancelled() {
        let mut project = Project::default();
        project.name = "Casa Teste".to_owned();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        let dir = std::env::temp_dir().join(format!("trazo-publish-{}", std::process::id()));
        let set = PrintSet {
            id: 1,
            name: "Prefeitura".to_owned(),
            sheets: Vec::new(),
            formats: vec![
                PublishFormat::PdfA,
                PublishFormat::Dxf,
                PublishFormat::QuantitiesXlsx,
                PublishFormat::Memorial,
            ],
            naming: DEFAULT_NAMING.to_owned(),
            color: Default::default(),
        };
        let mut steps = Vec::new();
        let files = publish(
            &project,
            &set,
            &dir,
            "2026-11-30",
            &CancelToken::new(),
            &mut |done, total, _| {
                steps.push((done, total));
            },
        )
        .unwrap();
        assert_eq!(files.len(), 4);
        assert_eq!(steps.last(), Some(&(4, 4)));
        assert!(files.iter().all(|file| file.exists()));
        assert!(
            files
                .iter()
                .any(|file| file.to_string_lossy().ends_with("_R00_2026-11-30.pdf"))
        );
        assert!(files.iter().any(|file| {
            file.to_string_lossy()
                .ends_with("Casa Teste_quantitativos_2026-11-30.xlsx")
        }));
        // No half-written file is left behind.
        let leftovers = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".parte"))
            .count();
        assert_eq!(leftovers, 0);
        let cancel = CancelToken::new();
        cancel.cancel();
        assert!(
            publish(
                &project,
                &set,
                &dir,
                "2026-11-30",
                &cancel,
                &mut |_, _, _| {}
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(file_date().len(), 10);
    }

    #[test]
    fn publishing_pdf_and_pdfa_together_writes_distinct_files() {
        let mut project = Project::default();
        project.name = "Casa PDF".to_owned();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        let set = PrintSet {
            id: 2,
            name: "Duplo PDF".to_owned(),
            sheets: Vec::new(),
            formats: vec![PublishFormat::Pdf, PublishFormat::PdfA],
            naming: DEFAULT_NAMING.to_owned(),
            color: Default::default(),
        };
        let dir = std::env::temp_dir().join(format!(
            "trazo-publish-pdfa-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cancel = CancelToken::new();
        let files = publish(
            &project,
            &set,
            &dir,
            "2026-11-30",
            &cancel,
            &mut |_, _, _| {},
        )
        .unwrap();
        assert_eq!(files.len(), 2);
        assert_ne!(files[0], files[1]);
        assert!(files.iter().all(|f| f.exists()));
        assert!(
            files
                .iter()
                .any(|f| f.to_string_lossy().ends_with("_PDFA.pdf"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
