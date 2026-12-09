//! Configurable schedules (T-18): rows of elements of one or more
//! categories, columns of parameters (built-in or custom) and calculated
//! fields with formulas (`Perímetro * PéDireito`, `Área * PrecoM2`),
//! filtered with the 14 operators of the view filters, sorted by several
//! keys (phases in their chronological order), grouped with subtotals and
//! totalled. A schedule can go on the sheet and out as `.xlsx`, `.ods`,
//! `.odt` or CSV.

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use super::ScheduleTable;
use crate::domain::{
    element::Element,
    graphics::{FilterOp, StyleCategory, filters::ParamValue},
    model::Project,
};

/// How many schedules a project may have.
pub const MAX_SCHEDULES: usize = 64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
pub enum ScheduleField {
    /// A parameter of the element (built-in or custom).
    Parameter {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        heading: Option<String>,
    },
    /// A calculated field: a formula over the row's other fields and the
    /// element's parameters.
    Formula { heading: String, expression: String },
}

impl ScheduleField {
    pub fn heading(&self) -> &str {
        match self {
            ScheduleField::Parameter { name, heading } => heading.as_deref().unwrap_or(name),
            ScheduleField::Formula { heading, .. } => heading,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScheduleFilter {
    /// A column heading or a parameter name.
    pub field: String,
    pub op: FilterOp,
    #[serde(default)]
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScheduleSort {
    pub field: String,
    #[serde(default)]
    pub descending: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomSchedule {
    pub id: u64,
    pub name: String,
    /// The categories the rows come from; several make a multi-category
    /// schedule, none takes every category.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<StyleCategory>,
    pub fields: Vec<ScheduleField>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<ScheduleFilter>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sort: Vec<ScheduleSort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_by: Option<String>,
    #[serde(default = "yes")]
    pub totals: bool,
    /// Placed on the plan's sheet with the other schedules.
    #[serde(default)]
    pub on_sheet: bool,
}

fn yes() -> bool {
    true
}

/// One cell of a computed schedule.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Number(f64),
    Text(String),
    Empty,
    Error(String),
}

impl Cell {
    pub fn number(&self) -> Option<f64> {
        match self {
            Cell::Number(value) => Some(*value),
            _ => None,
        }
    }

    /// As people read it: `12,50`, the text, `—`, `#ERRO`.
    pub fn display(&self) -> String {
        match self {
            Cell::Number(value) => format!("{value:.2}").replace('.', ","),
            Cell::Text(text) => text.clone(),
            Cell::Empty => "—".to_owned(),
            Cell::Error(_) => "#ERRO".to_owned(),
        }
    }

    fn from_param(value: Option<ParamValue>) -> Self {
        match value {
            Some(ParamValue::Number(n)) => Cell::Number(n),
            Some(ParamValue::Bool(b)) => Cell::Text(if b { "sim" } else { "não" }.to_owned()),
            Some(ParamValue::Text(t)) if t.trim().is_empty() => Cell::Empty,
            Some(ParamValue::Text(t)) => Cell::Text(t),
            None => Cell::Empty,
        }
    }

    fn param(&self) -> Option<ParamValue> {
        match self {
            Cell::Number(n) => Some(ParamValue::Number(*n)),
            Cell::Text(t) => Some(ParamValue::Text(t.clone())),
            Cell::Empty | Cell::Error(_) => None,
        }
    }
}

/// Rows `start..end` share the group value `name`.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: String,
    pub start: usize,
    pub end: usize,
    pub subtotals: Vec<Option<f64>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScheduleResult {
    pub title: String,
    pub headers: Vec<String>,
    /// Whether each column sums (it holds numbers).
    pub numeric: Vec<bool>,
    pub rows: Vec<Vec<Cell>>,
    pub elements: Vec<Element>,
    pub groups: Vec<Group>,
    pub totals: Option<Vec<Option<f64>>>,
}

impl ScheduleResult {
    /// The table as the sheet and the screen show it.
    pub fn as_table(&self) -> ScheduleTable {
        let mut rows = Vec::new();
        let mut groups = self.groups.iter().peekable();
        for (index, row) in self.rows.iter().enumerate() {
            rows.push(row.iter().map(Cell::display).collect());
            if let Some(group) = groups.peek()
                && group.end == index + 1
            {
                let mut line: Vec<String> = group
                    .subtotals
                    .iter()
                    .map(|value| {
                        value
                            .map(|v| format!("{v:.2}").replace('.', ","))
                            .unwrap_or_default()
                    })
                    .collect();
                if let Some(first) = line.first_mut()
                    && first.is_empty()
                {
                    *first = format!("Subtotal {}", group.name);
                }
                rows.push(line);
                groups.next();
            }
        }
        let footer = self.totals.as_ref().map(|totals| {
            let mut line: Vec<String> = totals
                .iter()
                .map(|value| {
                    value
                        .map(|v| format!("{v:.2}").replace('.', ","))
                        .unwrap_or_default()
                })
                .collect();
            if let Some(first) = line.first_mut()
                && first.is_empty()
            {
                *first = "Total".to_owned();
            }
            line
        });
        ScheduleTable {
            title: self.title.clone(),
            headers: self.headers.clone(),
            rows,
            footer,
        }
    }

    /// The table as CSV (semicolons, numbers with a comma).
    pub fn csv(&self) -> String {
        let table = self.as_table();
        let mut out = table.headers.join(";") + "\n";
        for row in &table.rows {
            out.push_str(&row.join(";"));
            out.push('\n');
        }
        if let Some(footer) = &table.footer {
            out.push_str(&footer.join(";"));
            out.push('\n');
        }
        out
    }
}

// ---------------------------------------------------------------- formulas

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Name(String),
    Op(char),
    Open,
    Close,
    Separator,
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit()
            || (c == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit))
        {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_digit()
                    || ((chars[i] == '.' || chars[i] == ',')
                        && chars.get(i + 1).is_some_and(char::is_ascii_digit)))
            {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect::<String>().replace(',', ".");
            tokens.push(Token::Number(
                raw.parse()
                    .map_err(|_| format!("Número inválido: {raw}."))?,
            ));
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            tokens.push(Token::Name(chars[start..i].iter().collect()));
        } else if c == '[' {
            let end = chars[i + 1..]
                .iter()
                .position(|ch| *ch == ']')
                .ok_or("Falta fechar o colchete ].")?;
            tokens.push(Token::Name(chars[i + 1..i + 1 + end].iter().collect()));
            i += end + 2;
        } else {
            tokens.push(match c {
                '+' | '-' | '*' | '/' | '^' => Token::Op(c),
                '(' => Token::Open,
                ')' => Token::Close,
                ';' | ',' => Token::Separator,
                _ => return Err(format!("Símbolo inesperado na fórmula: {c}")),
            });
            i += 1;
        }
    }
    Ok(tokens)
}

struct Parser<'a, F: Fn(&str) -> Result<f64, String>> {
    tokens: Vec<Token>,
    at: usize,
    resolve: &'a F,
}

impl<F: Fn(&str) -> Result<f64, String>> Parser<'_, F> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        token
    }

    fn expr(&mut self) -> Result<f64, String> {
        let mut value = self.term()?;
        while let Some(Token::Op(op @ ('+' | '-'))) = self.peek().cloned() {
            self.next();
            let rhs = self.term()?;
            value = if op == '+' { value + rhs } else { value - rhs };
        }
        Ok(value)
    }

    fn term(&mut self) -> Result<f64, String> {
        let mut value = self.unary()?;
        while let Some(Token::Op(op @ ('*' | '/'))) = self.peek().cloned() {
            self.next();
            let rhs = self.unary()?;
            value = if op == '*' {
                value * rhs
            } else {
                if rhs == 0.0 {
                    return Err("Divisão por zero.".to_owned());
                }
                value / rhs
            };
        }
        Ok(value)
    }

    fn power(&mut self) -> Result<f64, String> {
        let base = self.primary()?;
        if let Some(Token::Op('^')) = self.peek() {
            self.next();
            let exponent = self.unary()?;
            return Ok(base.powf(exponent));
        }
        Ok(base)
    }

    fn unary(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some(Token::Op('-')) => {
                self.next();
                Ok(-self.unary()?)
            }
            Some(Token::Op('+')) => {
                self.next();
                self.unary()
            }
            _ => self.power(),
        }
    }

    fn primary(&mut self) -> Result<f64, String> {
        match self.next() {
            Some(Token::Number(value)) => Ok(value),
            Some(Token::Open) => {
                let value = self.expr()?;
                match self.next() {
                    Some(Token::Close) => Ok(value),
                    _ => Err("Falta fechar o parêntese.".to_owned()),
                }
            }
            Some(Token::Name(name)) => {
                if let Some(Token::Open) = self.peek() {
                    self.next();
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Token::Close)) {
                        loop {
                            args.push(self.expr()?);
                            match self.next() {
                                Some(Token::Separator) => continue,
                                Some(Token::Close) => break,
                                _ => return Err(format!("Argumentos de {name} mal escritos.")),
                            }
                        }
                    } else {
                        self.next();
                    }
                    call(&name, &args)
                } else {
                    (self.resolve)(&name)
                }
            }
            Some(token) => Err(format!("Fórmula inesperada em {token:?}.")),
            None => Err("A fórmula terminou antes da hora.".to_owned()),
        }
    }
}

fn call(name: &str, args: &[f64]) -> Result<f64, String> {
    let need = |count: usize| {
        if args.len() == count {
            Ok(())
        } else {
            Err(format!("{name} pede {count} argumento(s)."))
        }
    };
    match name.to_lowercase().as_str() {
        "abs" => need(1).map(|_| args[0].abs()),
        "raiz" | "sqrt" => {
            need(1)?;
            if args[0] < 0.0 {
                return Err("Raiz de número negativo.".to_owned());
            }
            Ok(args[0].sqrt())
        }
        "arred" | "round" => match args.len() {
            1 => Ok(args[0].round()),
            2 => {
                let factor = 10f64.powi(args[1].round() as i32);
                Ok((args[0] * factor).round() / factor)
            }
            _ => Err("arred pede 1 ou 2 argumentos.".to_owned()),
        },
        "teto" | "ceil" => need(1).map(|_| args[0].ceil()),
        "piso" | "floor" => need(1).map(|_| args[0].floor()),
        "min" | "minimo" => args
            .iter()
            .copied()
            .reduce(f64::min)
            .ok_or("min pede argumentos.".to_owned()),
        "max" | "maximo" => args
            .iter()
            .copied()
            .reduce(f64::max)
            .ok_or("max pede argumentos.".to_owned()),
        _ => Err(format!("Função desconhecida: {name}.")),
    }
}

/// Evaluates `expression`, asking `resolve` for each name.
pub fn evaluate(
    expression: &str,
    resolve: &impl Fn(&str) -> Result<f64, String>,
) -> Result<f64, String> {
    let tokens = tokenize(expression)?;
    if tokens.is_empty() {
        return Err("Fórmula vazia.".to_owned());
    }
    let mut parser = Parser {
        tokens,
        at: 0,
        resolve,
    };
    let value = parser.expr()?;
    if parser.at < parser.tokens.len() {
        return Err("Sobrou algo no fim da fórmula.".to_owned());
    }
    if !value.is_finite() {
        return Err("O resultado não é um número.".to_owned());
    }
    Ok(value)
}

fn fold(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .replace(['á', 'à', 'â', 'ã'], "a")
        .replace(['é', 'ê'], "e")
        .replace('í', "i")
        .replace(['ó', 'ô', 'õ'], "o")
        .replace('ú', "u")
        .replace('ç', "c")
        .replace([' ', '_', '-'], "")
}

// ---------------------------------------------------------------- engine

impl Project {
    /// A schedule's value for `element` in field `name` (a heading of the
    /// row or a parameter).
    fn schedule_cell(&self, element: Element, row: &[(String, Cell)], name: &str) -> Cell {
        let wanted = fold(name);
        if let Some((_, cell)) = row.iter().find(|(heading, _)| fold(heading) == wanted) {
            return cell.clone();
        }
        Cell::from_param(
            self.element_parameter(element, name)
                .or_else(|| self.block_instance_parameter(element, name)),
        )
    }

    /// Computes `schedule` on the project.
    pub fn compute_schedule(&self, schedule: &CustomSchedule) -> ScheduleResult {
        let mut rows: Vec<(Element, Vec<(String, Cell)>)> = Vec::new();
        for element in self.elements() {
            if !schedule.categories.is_empty()
                && !schedule
                    .categories
                    .contains(&self.element_style_category(element))
            {
                continue;
            }
            let mut row: Vec<(String, Cell)> = Vec::new();
            for field in &schedule.fields {
                let cell = match field {
                    ScheduleField::Parameter { name, .. } => Cell::from_param(
                        self.element_parameter(element, name)
                            .or_else(|| self.block_instance_parameter(element, name)),
                    ),
                    ScheduleField::Formula { expression, .. } => {
                        let resolve = |name: &str| -> Result<f64, String> {
                            self.schedule_cell(element, &row, name)
                                .number()
                                .ok_or(format!("{name} não tem um número."))
                        };
                        match evaluate(expression, &resolve) {
                            Ok(value) => Cell::Number(value),
                            Err(error) => Cell::Error(error),
                        }
                    }
                };
                row.push((field.heading().to_owned(), cell));
            }
            let passes = schedule.filters.iter().all(|filter| {
                let cell = self.schedule_cell(element, &row, &filter.field);
                filter.op.matches(cell.param().as_ref(), &filter.value)
            });
            if passes {
                rows.push((element, row));
            }
        }

        // Sort: the group first, then the keys; phases in their order.
        let mut keys: Vec<ScheduleSort> = Vec::new();
        if let Some(group) = &schedule.group_by {
            keys.push(ScheduleSort {
                field: group.clone(),
                descending: false,
            });
        }
        keys.extend(schedule.sort.iter().cloned());
        let phase_rank = |name: &str| {
            self.phasing
                .phases
                .iter()
                .position(|phase| phase.name.eq_ignore_ascii_case(name))
        };
        rows.sort_by(|(a, row_a), (b, row_b)| {
            for key in &keys {
                let x = self.schedule_cell(*a, row_a, &key.field);
                let y = self.schedule_cell(*b, row_b, &key.field);
                let order = match (&x, &y) {
                    (Cell::Number(p), Cell::Number(q)) => p.total_cmp(q),
                    (Cell::Text(p), Cell::Text(q)) if fold(&key.field) == "fase" => {
                        phase_rank(p).cmp(&phase_rank(q))
                    }
                    _ => x.display().to_lowercase().cmp(&y.display().to_lowercase()),
                };
                let order = if key.descending {
                    order.reverse()
                } else {
                    order
                };
                if order != Ordering::Equal {
                    return order;
                }
            }
            Ordering::Equal
        });

        let headers: Vec<String> = schedule
            .fields
            .iter()
            .map(|f| f.heading().to_owned())
            .collect();
        let columns = headers.len();
        let numeric: Vec<bool> = (0..columns)
            .map(|c| {
                rows.iter()
                    .any(|(_, row)| matches!(row[c].1, Cell::Number(_)))
                    && rows
                        .iter()
                        .all(|(_, row)| matches!(row[c].1, Cell::Number(_) | Cell::Empty))
            })
            .collect();
        let sum = |range: &[(Element, Vec<(String, Cell)>)]| -> Vec<Option<f64>> {
            (0..columns)
                .map(|c| {
                    numeric[c].then(|| range.iter().filter_map(|(_, row)| row[c].1.number()).sum())
                })
                .collect()
        };
        let mut groups = Vec::new();
        if let Some(group) = &schedule.group_by {
            let mut start = 0;
            while start < rows.len() {
                let name = self
                    .schedule_cell(rows[start].0, &rows[start].1, group)
                    .display();
                let mut end = start + 1;
                while end < rows.len()
                    && self
                        .schedule_cell(rows[end].0, &rows[end].1, group)
                        .display()
                        == name
                {
                    end += 1;
                }
                groups.push(Group {
                    name,
                    start,
                    end,
                    subtotals: sum(&rows[start..end]),
                });
                start = end;
            }
        }
        let totals = schedule.totals.then(|| sum(&rows));
        ScheduleResult {
            title: schedule.name.clone(),
            headers,
            numeric,
            elements: rows.iter().map(|(element, _)| *element).collect(),
            rows: rows
                .into_iter()
                .map(|(_, row)| row.into_iter().map(|(_, cell)| cell).collect())
                .collect(),
            groups,
            totals,
        }
    }

    /// Adds a schedule; returns its id.
    pub fn add_schedule(&mut self, mut schedule: CustomSchedule) -> Result<u64, String> {
        if schedule.name.trim().is_empty() {
            return Err("Dê um nome à tabela.".to_owned());
        }
        if schedule.fields.is_empty() {
            return Err("A tabela precisa de pelo menos um campo.".to_owned());
        }
        if self.schedules.custom.len() >= MAX_SCHEDULES {
            return Err("O projeto já tem 64 tabelas.".to_owned());
        }
        for field in &schedule.fields {
            if let ScheduleField::Formula {
                expression,
                heading,
            } = field
            {
                tokenize(expression).map_err(|error| format!("Fórmula de {heading}: {error}"))?;
            }
        }
        schedule.id = self
            .schedules
            .custom
            .iter()
            .map(|s| s.id)
            .max()
            .unwrap_or(0)
            + 1;
        let id = schedule.id;
        self.schedules.custom.push(schedule);
        Ok(id)
    }

    pub fn remove_schedule(&mut self, id: u64) -> bool {
        let before = self.schedules.custom.len();
        self.schedules.custom.retain(|schedule| schedule.id != id);
        self.schedules.custom.len() < before
    }

    /// Returns true if a schedule field can be edited bidirectionally for `element`.
    pub fn is_schedule_field_editable(&self, element: Element, field: &ScheduleField) -> bool {
        let ScheduleField::Parameter { name, .. } = field else {
            return false;
        };
        let key = fold(name);
        match (element, key.as_str()) {
            (Element::Room(_), "nome" | "ambiente") => true,
            (Element::Wall(_), "altura" | "pedireito") => true,
            (Element::Opening(_), "largura" | "altura" | "peitoril") => true,
            (Element::Fixture(_), "largura" | "profundidade") => true,
            _ => self
                .parameters
                .by_name(name)
                .is_some_and(|def| def.formula.trim().is_empty()),
        }
    }

    /// Bidirectional schedule cell edit (Phase 5.5): updates the underlying model
    /// element's native property or custom parameter directly from a schedule cell.
    pub fn edit_schedule_cell(
        &mut self,
        element: Element,
        parameter_name: &str,
        new_value: &str,
    ) -> Result<(), String> {
        let key = fold(parameter_name);
        let parse_pos_m = |raw: &str, label: &str, min_v: f64, max_v: f64| -> Result<f64, String> {
            let norm = raw.trim().replace(',', ".");
            let v = norm
                .parse::<f64>()
                .map_err(|_| format!("{label}: valor numérico inválido ('{raw}')."))?;
            if !v.is_finite() || v < min_v || v > max_v {
                return Err(format!(
                    "{label}: informe um valor entre {min_v:.2} e {max_v:.2} m."
                ));
            }
            Ok(v)
        };

        match (element, key.as_str()) {
            (Element::Room(id), "nome" | "ambiente") => {
                let trimmed = new_value.trim();
                if trimmed.is_empty() {
                    return Err("O nome do ambiente não pode ficar vazio.".to_owned());
                }
                let room = self
                    .rooms
                    .iter_mut()
                    .find(|r| r.id == id)
                    .ok_or_else(|| format!("Ambiente #{id} não encontrado."))?;
                room.name = trimmed.to_owned();
                Ok(())
            }
            (Element::Wall(id), "altura" | "pedireito") => {
                let h = parse_pos_m(new_value, "Altura da parede", 0.20, 20.0)?;
                let wall = self
                    .walls
                    .iter_mut()
                    .find(|w| w.id == id)
                    .ok_or_else(|| format!("Parede #{id} não encontrada."))?;
                wall.height_m = Some(h);
                Ok(())
            }
            (Element::Opening(id), "largura") => {
                let w = parse_pos_m(new_value, "Largura da abertura", 0.20, 12.0)?;
                let op = self
                    .openings
                    .iter_mut()
                    .find(|o| o.id == id)
                    .ok_or_else(|| format!("Abertura #{id} não encontrada."))?;
                op.width = Some(w);
                Ok(())
            }
            (Element::Opening(id), "altura") => {
                let h = parse_pos_m(new_value, "Altura da abertura", 0.20, 8.0)?;
                let op = self
                    .openings
                    .iter_mut()
                    .find(|o| o.id == id)
                    .ok_or_else(|| format!("Abertura #{id} não encontrada."))?;
                op.height = Some(h);
                Ok(())
            }
            (Element::Opening(id), "peitoril") => {
                let s = parse_pos_m(new_value, "Peitoril", 0.0, 5.0)?;
                let op = self
                    .openings
                    .iter_mut()
                    .find(|o| o.id == id)
                    .ok_or_else(|| format!("Abertura #{id} não encontrada."))?;
                op.sill = Some(s);
                Ok(())
            }
            (Element::Fixture(id), "largura") => {
                let w = parse_pos_m(new_value, "Largura", 0.05, 10.0)?;
                let fix = self
                    .fixtures
                    .iter_mut()
                    .find(|f| f.id == id)
                    .ok_or_else(|| format!("Elemento #{id} não encontrado."))?;
                fix.width = w;
                Ok(())
            }
            (Element::Fixture(id), "profundidade") => {
                let d = parse_pos_m(new_value, "Profundidade", 0.05, 10.0)?;
                let fix = self
                    .fixtures
                    .iter_mut()
                    .find(|f| f.id == id)
                    .ok_or_else(|| format!("Elemento #{id} não encontrado."))?;
                fix.depth = d;
                Ok(())
            }
            _ => self.set_custom_parameter(element, parameter_name, new_value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::geometry::Point;

    #[test]
    fn formulas_compute_with_names_functions_and_precedence() {
        let resolve = |name: &str| match fold(name).as_str() {
            "perimetro" => Ok(14.0),
            "pedireito" => Ok(2.8),
            "precom2" => Ok(25.5),
            _ => Err(format!("{name}?")),
        };
        assert!((evaluate("Perímetro * PéDireito", &resolve).unwrap() - 39.2).abs() < 1e-9);
        assert!((evaluate("[Preco m2] * 2 + 1", &resolve).unwrap() - 52.0).abs() < 1e-9);
        assert_eq!(evaluate("2 + 3 * 4 ^ 2", &resolve).unwrap(), 50.0);
        assert_eq!(evaluate("-2^2", &resolve).unwrap(), -4.0);
        assert_eq!(evaluate("(-2)^2", &resolve).unwrap(), 4.0);
        assert_eq!(evaluate("2^-2", &resolve).unwrap(), 0.25);
        assert_eq!(evaluate("2^3^2", &resolve).unwrap(), 512.0);
        assert_eq!(evaluate("2^-2^2", &resolve).unwrap(), 0.0625);
        assert_eq!(evaluate("-(2 - 5)", &resolve).unwrap(), 3.0);
        assert_eq!(evaluate("arred(2,346; 2)", &resolve).unwrap(), 2.35);
        assert_eq!(evaluate("max(1; 7; 3)", &resolve).unwrap(), 7.0);
        assert!(evaluate("1 / 0", &resolve).is_err());
        assert!(evaluate("Inexistente * 2", &resolve).is_err());
        assert!(evaluate("(1 + 2", &resolve).is_err());
        assert!(evaluate("raiz(-4)", &resolve).is_err());
    }

    #[test]
    fn a_room_schedule_with_a_painting_formula_filters_sorts_groups_and_totals() {
        let mut project = Project::default();
        project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        project
            .add_room(Point::new(4.0, 0.0), Point::new(6.0, 3.0), "Quarto")
            .unwrap();
        project
            .add_room(Point::new(6.0, 0.0), Point::new(8.0, 1.5), "WC")
            .unwrap();
        let schedule = CustomSchedule {
            id: 0,
            name: "Pintura".to_owned(),
            categories: vec![StyleCategory::Rooms],
            fields: vec![
                ScheduleField::Parameter {
                    name: "Nome".to_owned(),
                    heading: Some("Ambiente".to_owned()),
                },
                ScheduleField::Parameter {
                    name: "Área".to_owned(),
                    heading: None,
                },
                ScheduleField::Formula {
                    heading: "Pintura (m²)".to_owned(),
                    expression: "Perímetro * PéDireito".to_owned(),
                },
            ],
            filters: vec![ScheduleFilter {
                field: "Área".to_owned(),
                op: FilterOp::Greater,
                value: "4".to_owned(),
            }],
            sort: vec![ScheduleSort {
                field: "Área".to_owned(),
                descending: true,
            }],
            group_by: None,
            totals: true,
            on_sheet: true,
        };
        let id = project.add_schedule(schedule).unwrap();
        let schedule = project
            .schedules
            .custom
            .iter()
            .find(|s| s.id == id)
            .unwrap()
            .clone();
        let result = project.compute_schedule(&schedule);
        // The 3 m² bathroom is filtered out; the 12 m² living room comes first.
        assert_eq!(result.rows.len(), 2);
        assert_eq!(result.rows[0][0], Cell::Text("Sala".to_owned()));
        let painting = result.rows[0][2].number().unwrap();
        assert!((painting - 14.0 * 2.8).abs() < 1e-6, "{painting}");
        assert_eq!(result.numeric, vec![false, true, true]);
        let totals = result.totals.clone().unwrap();
        assert!((totals[1].unwrap() - 18.0).abs() < 1e-6);
        let table = result.as_table();
        assert_eq!(table.footer.as_ref().unwrap()[0], "Total");
        assert!(result.csv().starts_with("Ambiente;Área;Pintura (m²)\n"));

        // Grouped by name: one subtotal per group.
        let mut grouped = schedule.clone();
        grouped.filters.clear();
        grouped.group_by = Some("Ambiente".to_owned());
        let result = project.compute_schedule(&grouped);
        assert_eq!(result.groups.len(), 3);
        assert!(
            result
                .as_table()
                .rows
                .iter()
                .any(|row| row[0].starts_with("Subtotal"))
        );
        // A broken formula is refused up front only when it cannot be read.
        let mut broken = schedule.clone();
        broken.fields.push(ScheduleField::Formula {
            heading: "X".to_owned(),
            expression: "2 $ 3".to_owned(),
        });
        assert!(project.add_schedule(broken).is_err());
    }

    #[test]
    fn bidirectional_schedule_cell_edit_updates_underlying_model_elements() {
        use crate::domain::model::OpeningKind;

        let mut project = Project::default();
        let room_id = project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        let wall_id = project.walls[0].id;
        let op_id = project
            .add_opening(wall_id, OpeningKind::Window, 0.5)
            .unwrap();

        // Rename room directly from schedule cell.
        project
            .edit_schedule_cell(Element::Room(room_id), "Nome", "Estar / Jantar")
            .unwrap();
        assert_eq!(project.rooms[0].name, "Estar / Jantar");

        // Update wall height directly from schedule cell.
        project
            .edit_schedule_cell(Element::Wall(wall_id), "Altura", "3,20")
            .unwrap();
        assert!((project.walls[0].height_m.unwrap() - 3.20).abs() < 1e-6);

        // Update window width and sill directly from schedule cells.
        project
            .edit_schedule_cell(Element::Opening(op_id), "Largura", "1,60")
            .unwrap();
        project
            .edit_schedule_cell(Element::Opening(op_id), "Peitoril", "0,95")
            .unwrap();
        assert!((project.openings[0].width() - 1.60).abs() < 1e-6);
        assert!((project.openings[0].sill() - 0.95).abs() < 1e-6);

        // Out-of-range values are rejected cleanly.
        assert!(
            project
                .edit_schedule_cell(Element::Wall(wall_id), "Altura", "-2")
                .is_err()
        );
    }
}
