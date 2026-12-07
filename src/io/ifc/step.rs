//! Pure-Rust ISO 10303-21 (STEP Physical File) parser and encoder (T-44).
//!
//! Enforces strict nesting depth limits (`MAX_STEP_DEPTH`) and checks Trazo's
//! [`MemoryBudget`] during tokenization and entity construction so hostile or
//! oversized IFC files abort cleanly without touching the open project.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::io::memory::MemoryBudget;

/// Maximum parenthesis nesting depth allowed in STEP attribute lists.
pub const MAX_STEP_DEPTH: usize = 64;
/// Maximum number of STEP entities accepted from a single file.
pub const MAX_STEP_ENTITIES: usize = 5_000_000;

/// One parsed STEP attribute value.
#[derive(Clone, Debug, PartialEq)]
pub enum StepValue {
    /// `$` (unset optional attribute).
    Null,
    /// `*` (derived attribute in subtype).
    Derived,
    /// Integer literal.
    Int(i64),
    /// Floating-point literal.
    Real(f64),
    /// Decoded string literal `'...'`.
    Str(String),
    /// Enumeration or boolean literal (`.WALL.`, `.T.`, `.F.`, `.U.`).
    Enum(String),
    /// Entity instance reference `#123`.
    Ref(u64),
    /// Nested attribute list `(...)`.
    List(Vec<StepValue>),
    /// Inline typed value `IFCLABEL('text')` or `IFCREAL(1.5)`.
    Typed(String, Box<StepValue>),
}

impl StepValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            Self::Typed(_, inner) => inner.as_str(),
            _ => None,
        }
    }

    pub fn as_enum(&self) -> Option<&str> {
        match self {
            Self::Enum(s) => Some(s.as_str()),
            Self::Typed(_, inner) => inner.as_enum(),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Real(v) => v.is_finite().then_some(*v),
            Self::Int(v) => Some(*v as f64),
            Self::Typed(_, inner) => inner.as_f64(),
            _ => None,
        }
    }

    pub fn as_ref(&self) -> Option<u64> {
        match self {
            Self::Ref(id) => Some(*id),
            Self::Typed(_, inner) => StepValue::as_ref(inner),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[StepValue]> {
        match self {
            Self::List(v) => Some(v.as_slice()),
            Self::Typed(_, inner) => inner.as_list(),
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Enum(e) if e.eq_ignore_ascii_case("T") || e.eq_ignore_ascii_case("TRUE") => {
                Some(true)
            }
            Self::Enum(e) if e.eq_ignore_ascii_case("F") || e.eq_ignore_ascii_case("FALSE") => {
                Some(false)
            }
            Self::Typed(_, inner) => inner.as_bool(),
            _ => None,
        }
    }

    /// Formats a scalar attribute value as a human-readable string (for Pset preservation).
    pub fn to_display_string(&self) -> Option<String> {
        match self {
            Self::Null | Self::Derived => None,
            Self::Str(s) => Some(s.clone()),
            Self::Int(i) => Some(i.to_string()),
            Self::Real(r) => Some(format!("{r}")),
            Self::Enum(e) => match e.to_ascii_uppercase().as_str() {
                "T" | "TRUE" => Some("true".to_owned()),
                "F" | "FALSE" => Some("false".to_owned()),
                "U" | "UNKNOWN" => None,
                _ => Some(e.clone()),
            },
            Self::Typed(_, inner) => inner.to_display_string(),
            Self::List(items) => {
                let parts: Vec<String> = items
                    .iter()
                    .filter_map(StepValue::to_display_string)
                    .collect();
                (!parts.is_empty()).then(|| parts.join(", "))
            }
            Self::Ref(id) => Some(format!("#{id}")),
        }
    }
}

/// One STEP `DATA` entity instance (`#id = ENTITY_NAME(args...);`).
#[derive(Clone, Debug, PartialEq)]
pub struct StepEntity {
    pub id: u64,
    /// Uppercase IFC entity type name (e.g. `"IFCWALL"`, `"IFCPROPERTYSET"`).
    pub kind: String,
    pub args: Vec<StepValue>,
}

impl StepEntity {
    pub fn arg(&self, idx: usize) -> Option<&StepValue> {
        self.args.get(idx)
    }

    pub fn arg_str(&self, idx: usize) -> Option<&str> {
        self.arg(idx).and_then(StepValue::as_str)
    }

    pub fn arg_enum(&self, idx: usize) -> Option<&str> {
        self.arg(idx).and_then(StepValue::as_enum)
    }

    pub fn arg_f64(&self, idx: usize) -> Option<f64> {
        self.arg(idx).and_then(StepValue::as_f64)
    }

    pub fn arg_ref(&self, idx: usize) -> Option<u64> {
        self.arg(idx).and_then(StepValue::as_ref)
    }

    pub fn arg_list(&self, idx: usize) -> Option<&[StepValue]> {
        self.arg(idx).and_then(StepValue::as_list)
    }
}

/// Parsed STEP ISO 10303-21 header metadata.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepHeader {
    pub schemas: Vec<String>,
    pub file_name: String,
    pub originating_system: String,
    pub preprocessor_version: String,
    pub description: Vec<String>,
}

/// Complete parsed STEP document.
#[derive(Clone, Debug, Default)]
pub struct StepDocument {
    pub header: StepHeader,
    pub entities: BTreeMap<u64, StepEntity>,
    /// Index of uppercase entity kind -> list of entity IDs for O(1) lookup.
    pub by_kind: BTreeMap<String, Vec<u64>>,
}

impl StepDocument {
    pub fn get(&self, id: u64) -> Option<&StepEntity> {
        self.entities.get(&id)
    }

    pub fn ids_of(&self, kind: &str) -> &[u64] {
        self.by_kind
            .get(&kind.to_ascii_uppercase())
            .map_or(&[], Vec::as_slice)
    }

    pub fn entities_of<'a>(&'a self, kind: &str) -> impl Iterator<Item = &'a StepEntity> {
        self.ids_of(kind)
            .iter()
            .filter_map(|id| self.entities.get(id))
    }
}

/// Parses raw STEP/IFC bytes (UTF-8 or Latin-1 fallback) while checking `budget`.
pub fn parse_step_bytes(bytes: &[u8], budget: &MemoryBudget) -> Result<StepDocument, String> {
    budget.check()?;
    let text = match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    };
    budget.check()?;
    parse_step(&text, budget)
}

/// Parses an ISO 10303-21 STEP string into a [`StepDocument`].
pub fn parse_step(input: &str, budget: &MemoryBudget) -> Result<StepDocument, String> {
    budget.check()?;
    let trimmed = input.trim_start_matches('\u{feff}');
    if !trimmed.contains("ISO-10303-21") {
        return Err("Arquivo não é um STEP ISO-10303-21 (IFC) válido.".to_owned());
    }

    let mut parser = Parser::new(trimmed.as_bytes(), budget);
    let mut doc = StepDocument::default();

    // Advance to HEADER;
    while !parser.eof() {
        parser.skip_ws_and_comments()?;
        if parser.eat_keyword("HEADER") {
            parser.skip_ws_and_comments()?;
            let _ = parser.eat_byte(b';');
            parse_header(&mut parser, &mut doc.header)?;
            break;
        }
        parser.advance_to_semicolon()?;
    }

    // Advance to DATA;
    while !parser.eof() {
        parser.skip_ws_and_comments()?;
        if parser.eat_keyword("DATA") {
            parser.skip_ws_and_comments()?;
            let _ = parser.eat_byte(b';');
            parse_data(&mut parser, &mut doc)?;
            break;
        }
        parser.advance_to_semicolon()?;
    }

    if doc.entities.is_empty() && doc.header.schemas.is_empty() {
        return Err("Arquivo IFC sem seção HEADER/DATA válida.".to_owned());
    }
    Ok(doc)
}

fn parse_header(parser: &mut Parser<'_>, header: &mut StepHeader) -> Result<(), String> {
    loop {
        parser.skip_ws_and_comments()?;
        if parser.eof() || parser.eat_keyword("ENDSEC") {
            let _ = parser.eat_byte(b';');
            return Ok(());
        }
        let ident = parser.read_ident()?;
        if ident.is_empty() {
            parser.advance_to_semicolon()?;
            continue;
        }
        parser.skip_ws_and_comments()?;
        let args = if parser.peek() == Some(b'(') {
            parser.parse_list(0)?
        } else {
            Vec::new()
        };
        parser.skip_ws_and_comments()?;
        let _ = parser.eat_byte(b';');
        match ident.to_ascii_uppercase().as_str() {
            "FILE_SCHEMA" => {
                if let Some(list) = args.first().and_then(StepValue::as_list) {
                    for item in list {
                        if let Some(s) = item.as_str() {
                            header.schemas.push(s.to_owned());
                        }
                    }
                }
            }
            "FILE_NAME" => {
                if let Some(s) = args.first().and_then(StepValue::as_str) {
                    header.file_name = s.to_owned();
                }
                if let Some(s) = args.get(4).and_then(StepValue::as_str) {
                    header.preprocessor_version = s.to_owned();
                }
                if let Some(s) = args.get(5).and_then(StepValue::as_str) {
                    header.originating_system = s.to_owned();
                }
            }
            "FILE_DESCRIPTION" => {
                if let Some(list) = args.first().and_then(StepValue::as_list) {
                    for item in list {
                        if let Some(s) = item.as_str() {
                            header.description.push(s.to_owned());
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn parse_data(parser: &mut Parser<'_>, doc: &mut StepDocument) -> Result<(), String> {
    let mut parsed_count = 0usize;
    loop {
        parser.skip_ws_and_comments()?;
        if parser.eof() || parser.eat_keyword("ENDSEC") {
            let _ = parser.eat_byte(b';');
            return Ok(());
        }
        if parser.peek() != Some(b'#') {
            if parser.eat_keyword("END-ISO-10303-21") {
                return Ok(());
            }
            parser.advance_to_semicolon()?;
            continue;
        }
        parser.pos += 1;
        let id = parser.read_u64()?;
        parser.skip_ws_and_comments()?;
        if !parser.eat_byte(b'=') {
            return Err(format!("Esperado '=' após #{id} na seção DATA do IFC."));
        }
        parser.skip_ws_and_comments()?;
        let (kind, args) = if parser.peek() == Some(b'(') {
            // Complex entity instance `#id = (IFCFOO(...) IFCBAR(...));`
            parser.pos += 1;
            let mut primary_kind = String::new();
            let mut combined_args = Vec::new();
            loop {
                parser.skip_ws_and_comments()?;
                if parser.eat_byte(b')') || parser.eof() {
                    break;
                }
                let sub_kind = parser.read_ident()?;
                parser.skip_ws_and_comments()?;
                let sub_args = if parser.peek() == Some(b'(') {
                    parser.parse_list(1)?
                } else {
                    Vec::new()
                };
                if primary_kind.is_empty() && !sub_kind.is_empty() {
                    primary_kind = sub_kind.to_ascii_uppercase();
                }
                combined_args.extend(sub_args);
            }
            (primary_kind, combined_args)
        } else {
            let kind = parser.read_ident()?.to_ascii_uppercase();
            parser.skip_ws_and_comments()?;
            let args = if parser.peek() == Some(b'(') {
                parser.parse_list(0)?
            } else {
                Vec::new()
            };
            (kind, args)
        };
        parser.skip_ws_and_comments()?;
        let _ = parser.eat_byte(b';');

        if !kind.is_empty() {
            parsed_count += 1;
            if parsed_count > MAX_STEP_ENTITIES {
                return Err(format!(
                    "Arquivo IFC excede o limite de segurança de {MAX_STEP_ENTITIES} entidades."
                ));
            }
            if parsed_count.is_multiple_of(256) {
                parser.budget.check()?;
            }
            doc.by_kind.entry(kind.clone()).or_default().push(id);
            doc.entities.insert(id, StepEntity { id, kind, args });
        }
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    budget: &'a MemoryBudget,
}

impl<'a> Parser<'a> {
    fn new(bytes: &'a [u8], budget: &'a MemoryBudget) -> Self {
        Self {
            bytes,
            pos: 0,
            budget,
        }
    }

    fn eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn eat_byte(&mut self, expected: u8) -> bool {
        if self.peek() == Some(expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_keyword(&mut self, kw: &str) -> bool {
        let len = kw.len();
        if self.pos + len > self.bytes.len() {
            return false;
        }
        let slice = &self.bytes[self.pos..self.pos + len];
        if !slice.eq_ignore_ascii_case(kw.as_bytes()) {
            return false;
        }
        // Ensure keyword is not a prefix of a longer identifier.
        if let Some(&next) = self.bytes.get(self.pos + len)
            && (next.is_ascii_alphanumeric() || next == b'_')
        {
            return false;
        }
        self.pos += len;
        true
    }

    fn skip_ws_and_comments(&mut self) -> Result<(), String> {
        while !self.eof() {
            match self.bytes[self.pos] {
                b' ' | b'\t' | b'\r' | b'\n' => self.pos += 1,
                b'/' if self.bytes.get(self.pos + 1) == Some(&b'*') => {
                    self.pos += 2;
                    let mut closed = false;
                    while self.pos + 1 < self.bytes.len() {
                        if self.bytes[self.pos] == b'*' && self.bytes[self.pos + 1] == b'/' {
                            self.pos += 2;
                            closed = true;
                            break;
                        }
                        self.pos += 1;
                    }
                    if !closed {
                        return Err("Comentário /* ... */ não fechado no arquivo IFC.".to_owned());
                    }
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn advance_to_semicolon(&mut self) -> Result<(), String> {
        let mut in_string = false;
        while !self.eof() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if in_string {
                if b == b'\'' {
                    if self.peek() == Some(b'\'') {
                        self.pos += 1;
                    } else {
                        in_string = false;
                    }
                }
            } else if b == b'\'' {
                in_string = true;
            } else if b == b';' {
                return Ok(());
            }
        }
        Ok(())
    }

    fn read_ident(&mut self) -> Result<String, String> {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || b == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }
        Ok(String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned())
    }

    fn read_u64(&mut self) -> Result<u64, String> {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        let slice = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "Identificador numérico STEP inválido.".to_owned())?;
        slice
            .parse::<u64>()
            .map_err(|_| format!("Identificador STEP inválido: '{slice}'."))
    }

    fn parse_list(&mut self, depth: usize) -> Result<Vec<StepValue>, String> {
        if depth >= MAX_STEP_DEPTH {
            return Err(format!(
                "Arquivo IFC excede a profundidade máxima de aninhamento STEP ({MAX_STEP_DEPTH})."
            ));
        }
        if !self.eat_byte(b'(') {
            return Err("Esperado '(' ao iniciar lista STEP.".to_owned());
        }
        let mut items = Vec::new();
        loop {
            self.skip_ws_and_comments()?;
            if self.eat_byte(b')') {
                return Ok(items);
            }
            if self.eof() {
                return Err("Lista STEP '(' sem fechamento ')'.".to_owned());
            }
            items.push(self.parse_value(depth + 1)?);
            self.skip_ws_and_comments()?;
            if self.eat_byte(b',') {
                continue;
            }
            if self.eat_byte(b')') {
                return Ok(items);
            }
            return Err("Esperado ',' ou ')' em lista de atributos STEP.".to_owned());
        }
    }

    fn parse_value(&mut self, depth: usize) -> Result<StepValue, String> {
        if depth >= MAX_STEP_DEPTH {
            return Err(format!(
                "Arquivo IFC excede a profundidade máxima de aninhamento STEP ({MAX_STEP_DEPTH})."
            ));
        }
        self.skip_ws_and_comments()?;
        let Some(b) = self.peek() else {
            return Err("Fim inesperado do arquivo IFC ao ler atributo.".to_owned());
        };
        match b {
            b'$' => {
                self.pos += 1;
                Ok(StepValue::Null)
            }
            b'*' => {
                self.pos += 1;
                Ok(StepValue::Derived)
            }
            b'#' => {
                self.pos += 1;
                Ok(StepValue::Ref(self.read_u64()?))
            }
            b'(' => Ok(StepValue::List(self.parse_list(depth + 1)?)),
            b'\'' => Ok(StepValue::Str(self.parse_string()?)),
            b'.' => {
                self.pos += 1;
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if c == b'.' {
                        let s = String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned();
                        self.pos += 1;
                        return Ok(StepValue::Enum(s));
                    }
                    self.pos += 1;
                }
                Err("Enumeração STEP '. ... .' não fechada.".to_owned())
            }
            b'-' | b'+' | b'0'..=b'9' => self.parse_number(),
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let name = self.read_ident()?.to_ascii_uppercase();
                self.skip_ws_and_comments()?;
                if self.peek() == Some(b'(') {
                    let list = self.parse_list(depth + 1)?;
                    let inner = if list.len() == 1 {
                        list.into_iter().next().unwrap_or(StepValue::Null)
                    } else {
                        StepValue::List(list)
                    };
                    Ok(StepValue::Typed(name, Box::new(inner)))
                } else {
                    Ok(StepValue::Enum(name))
                }
            }
            other => Err(format!(
                "Caractere inesperado '{}' na posição {} do arquivo IFC.",
                char::from(other),
                self.pos
            )),
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if !self.eat_byte(b'\'') {
            return Err("Esperado apóstrofo ao ler string STEP.".to_owned());
        }
        let mut raw = Vec::new();
        while !self.eof() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if b == b'\'' {
                if self.peek() == Some(b'\'') {
                    self.pos += 1;
                    raw.push(b'\'');
                } else {
                    let s = String::from_utf8(raw).unwrap_or_else(|err| {
                        err.into_bytes().into_iter().map(char::from).collect()
                    });
                    return Ok(decode_step_string(&s));
                }
            } else {
                raw.push(b);
            }
        }
        Err("String STEP não fechada.".to_owned())
    }

    fn parse_number(&mut self) -> Result<StepValue, String> {
        let start = self.pos;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.pos += 1;
        }
        let mut is_real = false;
        while let Some(b) = self.peek() {
            match b {
                b'0'..=b'9' => self.pos += 1,
                b'.' => {
                    is_real = true;
                    self.pos += 1;
                }
                b'e' | b'E' => {
                    is_real = true;
                    self.pos += 1;
                    if matches!(self.peek(), Some(b'+' | b'-')) {
                        self.pos += 1;
                    }
                }
                _ => break,
            }
        }
        let slice = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "Número STEP inválido.".to_owned())?;
        if is_real {
            let v = slice
                .parse::<f64>()
                .map_err(|_| format!("Número real STEP inválido: '{slice}'."))?;
            Ok(StepValue::Real(v))
        } else if let Ok(i) = slice.parse::<i64>() {
            Ok(StepValue::Int(i))
        } else {
            let v = slice
                .parse::<f64>()
                .map_err(|_| format!("Número STEP inválido: '{slice}'."))?;
            Ok(StepValue::Real(v))
        }
    }
}

/// Decodes ISO 10303-21 escape sequences (`\X2\HHHH...\X0\`, `\X\HH`, `\S\c`, `\\`).
pub fn decode_step_string(raw: &str) -> String {
    if !raw.contains('\\') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            if raw[i..].starts_with("\\X2\\") {
                if let Some(end_rel) = raw[i + 4..].find("\\X0\\") {
                    let hex_block = &raw[i + 4..i + 4 + end_rel];
                    let mut j = 0usize;
                    let mut utf16 = Vec::new();
                    while j + 4 <= hex_block.len() {
                        // `get`, not indexing: a malformed block may hold UTF-8
                        // text, and slicing inside a character would panic.
                        if let Some(unit) = hex_block
                            .get(j..j + 4)
                            .and_then(|hex| u16::from_str_radix(hex, 16).ok())
                        {
                            utf16.push(unit);
                        }
                        j += 4;
                    }
                    out.push_str(&String::from_utf16_lossy(&utf16));
                    i += 4 + end_rel + 4;
                    continue;
                }
            } else if raw[i..].starts_with("\\X\\") {
                // Files from other tools may break the rules with UTF-8 text
                // here: read only what is plainly hex, so `i` stays on a
                // character boundary instead of panicking mid-character.
                if let Some(byte) = raw
                    .get(i + 3..i + 5)
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                {
                    out.push(char::from(byte));
                    i += 5;
                    continue;
                }
            } else if raw[i..].starts_with("\\S\\") {
                if let Some(&code) = bytes.get(i + 3).filter(|code| code.is_ascii()) {
                    out.push(char::from(code.wrapping_add(128)));
                    i += 4;
                    continue;
                }
            } else if bytes.get(i + 1) == Some(&b'\\') {
                out.push('\\');
                i += 2;
                continue;
            }
        }
        if let Some(ch) = raw[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

/// Encodes a UTF-8 string into an ISO 10303-21 quoted string literal using
/// `\X2\...\X0\` for non-ASCII characters (fully compliant with IFC2x3/IFC4/IFC4.3).
pub fn encode_step_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    let mut non_ascii_buf: Vec<u16> = Vec::new();
    let flush_u16 = |out: &mut String, buf: &mut Vec<u16>| {
        if !buf.is_empty() {
            out.push_str("\\X2\\");
            for unit in buf.drain(..) {
                let _ = write!(out, "{unit:04X}");
            }
            out.push_str("\\X0\\");
        }
    };
    for ch in text.chars() {
        let code = ch as u32;
        if (0x20..=0x7E).contains(&code) {
            flush_u16(&mut out, &mut non_ascii_buf);
            match ch {
                '\'' => out.push_str("''"),
                '\\' => out.push_str("\\\\"),
                _ => out.push(ch),
            }
        } else if ch == '\n' || ch == '\r' || ch == '\t' {
            flush_u16(&mut out, &mut non_ascii_buf);
            out.push(' ');
        } else {
            let mut u16_pair = [0u16; 2];
            for unit in ch.encode_utf16(&mut u16_pair) {
                non_ascii_buf.push(*unit);
            }
        }
    }
    flush_u16(&mut out, &mut non_ascii_buf);
    out.push('\'');
    out
}

/// Formats an `Option<&str>` as a STEP string literal or `$`.
pub fn encode_opt_string(text: Option<&str>) -> String {
    match text.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => encode_step_string(s),
        None => "$".to_owned(),
    }
}

/// Formats an `f64` cleanly for ISO 10303-21 (always containing a decimal point `.`).
pub fn encode_real(value: f64) -> String {
    let v = if !value.is_finite() || value.abs() < 1e-12 {
        0.0
    } else {
        value
    };
    let s = format!("{v:.6}");
    let trimmed = s.trim_end_matches('0');
    if trimmed.ends_with('.') {
        format!("{trimmed}0")
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_decodes_portuguese_unicode_round_trip() {
        let original = "Parede de alvenaria · Cômodo São José (m² / Ø25) 'teste'";
        let encoded = encode_step_string(original);
        assert!(
            encoded.is_ascii(),
            "STEP output must be pure ASCII: {encoded}"
        );
        let inner = &encoded[1..encoded.len() - 1].replace("''", "'");
        assert_eq!(decode_step_string(inner), original);
    }

    #[test]
    fn malformed_escapes_with_utf8_text_decode_without_panicking() {
        // The rules want ASCII after each escape; some exporters write UTF-8.
        for raw in [
            "Sala \\X\\É",
            "Sala \\X\\Éx",
            "Cômodo \\S\\é fim",
            "\\X2\\00É9\\X0\\ quarto",
        ] {
            let decoded = decode_step_string(raw);
            assert!(!decoded.is_empty(), "{raw:?}");
        }
        // Well-formed escapes still decode.
        assert_eq!(decode_step_string("\\X2\\00E7\\X0\\"), "ç");
        assert_eq!(decode_step_string("\\X\\E9"), "é");
        assert_eq!(decode_step_string("S\\S\\co"), "São");
    }

    #[test]
    fn parses_step_document_comments_and_typed_values() {
        let step = r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('ViewDefinition [ReferenceView_V1.2]'),'2;1');
FILE_NAME('casa.ifc','2026-12-06T12:00:00',('Trazo'),('Trazo'),'Trazo','Trazo','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
/* Comment with ; inside */
#1=IFCPROJECT('0000000000000000000001',$,'Casa T\X2\00E9\X0\rrea',$,$,$,$,(#2),#3);
#2=IFCPROPERTYSINGLEVALUE('LoadBearing',$,IFCBOOLEAN(.T.),$);
#3=IFCUNITASSIGNMENT((#4));
#4=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);
ENDSEC;
END-ISO-10303-21;
"#;
        let doc = parse_step(step, &MemoryBudget::none()).unwrap();
        assert_eq!(doc.header.schemas, vec!["IFC4".to_owned()]);
        assert_eq!(doc.entities.len(), 4);
        assert_eq!(doc.get(1).unwrap().arg_str(2), Some("Casa Térrea"));
        assert_eq!(
            doc.get(2).unwrap().arg(2).and_then(StepValue::as_bool),
            Some(true)
        );
    }

    #[test]
    fn rejects_excessive_nesting_depth_without_panicking() {
        let mut deep = String::from(
            "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n#1=IFCWALL(",
        );
        for _ in 0..80 {
            deep.push('(');
        }
        deep.push('1');
        for _ in 0..80 {
            deep.push(')');
        }
        deep.push_str(");\nENDSEC;\nEND-ISO-10303-21;\n");
        let err = parse_step(&deep, &MemoryBudget::none()).unwrap_err();
        assert!(err.contains("profundidade máxima"), "{err}");
    }
}
