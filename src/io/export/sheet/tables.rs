use std::fmt::Write as _;

use crate::domain::schedules::ScheduleTable;

use super::{PaperRect, text};
use crate::io::export::labels::sheet_text_width;

const HEADER: text::Style<'_> = text::Style {
    font: "Arial, sans-serif",
    size: 1.8,
    color: "#1d2836",
    bold: true,
};
const BODY: text::Style<'_> = text::Style {
    font: "Arial, sans-serif",
    size: 1.75,
    color: "#1d2836",
    bold: false,
};
const INSET: f64 = 1.4;
const TABLE_GAP: f64 = 3.0;

fn column_widths(table: &ScheduleTable, width: f64) -> Vec<f64> {
    let columns = table
        .rows
        .iter()
        .chain(table.footer.iter())
        .map(Vec::len)
        .fold(table.headers.len().max(1), usize::max);
    let mut weights = vec![8.0_f64; columns];
    for row in std::iter::once(&table.headers)
        .chain(&table.rows)
        .chain(table.footer.iter())
    {
        for (weight, value) in weights.iter_mut().zip(row) {
            *weight = weight.max(sheet_text_width(value, BODY.size).clamp(8.0, 50.0));
        }
    }
    let sum: f64 = weights.iter().sum();
    let even = (width * 0.40) / columns as f64;
    weights
        .into_iter()
        .map(|weight| even + width * 0.60 * weight / sum)
        .collect()
}

struct Row {
    lines: Vec<Vec<String>>,
    style: text::Style<'static>,
    height: f64,
    line_step: f64,
}

impl Row {
    fn new(values: &[String], widths: &[f64], style: text::Style<'static>) -> Self {
        let lines: Vec<_> = values
            .iter()
            .zip(widths)
            .map(|(value, width)| text::wrap(value, (width - 2.0 * INSET).max(0.2), style.size))
            .collect();
        let longest = lines.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let line_step = style.size * 1.22;
        Self {
            lines,
            style,
            line_step,
            height: longest as f64 * line_step + 1.25,
        }
    }

    fn write(&self, svg: &mut String, widths: &[f64], start: (f64, f64), height_limit: f64) {
        let (mut x, y) = start;
        let ratio = (height_limit / self.height).min(1.0);
        let style = text::Style {
            size: self.style.size * ratio,
            ..self.style
        };
        for (lines, width) in self.lines.iter().zip(widths) {
            for (index, line) in lines.iter().enumerate() {
                style.fitted(line, width - 2.0 * INSET).write(
                    svg,
                    (
                        x + INSET,
                        y + (0.55 + self.style.size + index as f64 * self.line_step) * ratio,
                    ),
                    line,
                );
            }
            x += width;
        }
    }
}

/// Draws only complete rows. The exact unprinted values are carried to the next
/// page, where the header is repeated and the table has the full printable width.
pub(super) fn write(
    svg: &mut String,
    tables: Vec<ScheduleTable>,
    bounds: PaperRect,
    continuation: bool,
) -> Vec<ScheduleTable> {
    let mut top = bounds.top;
    let bottom = top + bounds.height;
    let mut input = tables.into_iter();
    let mut overflow = Vec::new();
    svg.push_str("<g id=\"quadros\">\n");
    while let Some(mut table) = input.next() {
        let widths = column_widths(&table, bounds.width);
        let title = Row::new(std::slice::from_ref(&table.title), &[bounds.width], HEADER);
        let header = Row::new(&table.headers, &widths, HEADER);
        let footer = table
            .footer
            .as_ref()
            .map(|values| Row::new(values, &widths, HEADER));
        let rows: Vec<_> = table
            .rows
            .iter()
            .map(|row| Row::new(row, &widths, BODY))
            .collect();
        let can_compact = continuation && top == bounds.top;
        let heading_limit = if can_compact {
            bounds.height * 0.20
        } else {
            f64::INFINITY
        };
        let title_height = title.height.min(heading_limit);
        let header_height = header.height.min(heading_limit);
        let head = title_height + header_height;
        let available = (bottom - top - head).max(0.0);
        let footer_height = footer.as_ref().map_or(0.0, |row| row.height);
        let mut row_count = 0;
        let mut row_height = 0.0;
        for (index, row) in rows.iter().enumerate() {
            let final_footer = if index + 1 == rows.len() {
                footer_height
            } else {
                0.0
            };
            if row_height + row.height + final_footer > available {
                break;
            }
            row_height += row.height;
            row_count += 1;
        }
        if can_compact && row_count == 0 && !rows.is_empty() && available > 3.0 {
            // A single exceptionally long cell still has a complete page.
            row_height = (available
                - if rows.len() == 1 {
                    footer_height.min(available * 0.25)
                } else {
                    0.0
                })
            .max(1.0);
            row_count = 1;
        }
        let is_empty_table =
            rows.is_empty() && head <= bottom - top && (footer_height <= available || can_compact);
        if row_count == 0 && !is_empty_table {
            overflow.push(table);
            overflow.extend(input);
            break;
        }
        let include_footer = row_count == rows.len();
        let print_footer = if include_footer {
            footer_height.min((available - row_height).max(0.0))
        } else {
            0.0
        };
        let height = head + row_height + print_footer;
        let (x, width) = (bounds.left, bounds.width);
        let _ = writeln!(
            svg,
            "<rect x=\"{x:.2}\" y=\"{top:.2}\" width=\"{width:.2}\" height=\"{height:.2}\" fill=\"#ffffff\" stroke=\"#1d2836\" stroke-width=\"0.22\"/>"
        );
        let _ = writeln!(
            svg,
            "<rect x=\"{x:.2}\" y=\"{top:.2}\" width=\"{width:.2}\" height=\"{title_height:.2}\" fill=\"#edf2f7\"/>"
        );
        title.write(svg, &[width], (x, top), title_height);
        top += title_height;
        header.write(svg, &widths, (x, top), header_height);
        top += header_height;
        for row in rows.iter().take(row_count) {
            let height_limit = if row_count == 1 {
                row_height
            } else {
                row.height
            };
            row.write(svg, &widths, (x, top), height_limit);
            top += height_limit;
        }
        if let Some(footer) = footer.filter(|_| include_footer && print_footer > 0.0) {
            footer.write(svg, &widths, (x, top), print_footer);
            top += print_footer;
        }
        top += TABLE_GAP;
        if row_count < table.rows.len() {
            table.rows.drain(..row_count);
            overflow.push(table);
            overflow.extend(input);
            break;
        }
    }
    svg.push_str("</g>\n");
    overflow
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_tables_wrap_cells_and_pass_the_unprinted_rows_to_the_appendix() {
        let table = ScheduleTable {
            title: "Quadro".into(),
            headers: vec!["Descrição do ambiente".into(), "Área".into()],
            rows: (1..=12)
                .map(|n| vec![format!("Ambiente {n} com nome comprido"), format!("{n} m²")])
                .collect(),
            footer: Some(vec!["Total".into()]),
        };
        let mut svg = String::new();
        let overflow = write(
            &mut svg,
            vec![table.clone()],
            PaperRect {
                left: 3.0,
                top: 3.0,
                width: 43.0,
                height: 42.0,
            },
            false,
        );
        assert_eq!(overflow.len(), 1);
        assert!(!overflow[0].rows.is_empty() && overflow[0].rows.len() < table.rows.len());
        assert_eq!(overflow[0].rows.last(), table.rows.last());
        assert_eq!(overflow[0].footer, table.footer);
        assert!(!svg.contains("Total"));
        let remainder = write(
            &mut svg,
            overflow,
            PaperRect {
                left: 3.0,
                top: 3.0,
                width: 100.0,
                height: 150.0,
            },
            true,
        );
        assert!(remainder.is_empty());
        assert!(svg.contains("Total"));
    }
}
