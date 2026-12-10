//! ASTM E57 point reader (review 3.1): the paged file with a CRC-32C at the
//! end of every page, the XML section describing each scan, and the
//! compressed-vector binary sections that hold its points, decoded as a
//! stream so a large scan never sits whole in memory.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

/// The largest XML section read, bytes.
const MAX_XML_BYTES: u64 = 16 * 1024 * 1024;

const CRC32C_TABLE: [u32; 256] = crc32c_table();

const fn crc32c_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0x82F6_3B78
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

/// CRC-32C (Castagnoli), the checksum E57 stores at the end of each page.
pub(super) fn crc32c(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in data {
        crc = CRC32C_TABLE[((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

/// Reads the logical bytes of an E57 file: every page minus its checksum,
/// each page checked as it is loaded.
struct PagedReader {
    file: BufReader<File>,
    page_size: u64,
    /// The physical page the file cursor stands before.
    next_page: Option<u64>,
    page: Vec<u8>,
    page_index: Option<u64>,
    /// The current logical position.
    logical: u64,
}

impl PagedReader {
    fn logical_page(&self) -> u64 {
        self.page_size - 4
    }

    /// Moves to a physical offset, as the file's offsets are written.
    fn seek_physical(&mut self, physical: u64) -> Result<(), String> {
        let within = physical % self.page_size;
        if within >= self.logical_page() {
            return Err(format!(
                "E57 inválido: o deslocamento {physical} cai no checksum de uma página."
            ));
        }
        self.logical = (physical / self.page_size) * self.logical_page() + within;
        Ok(())
    }

    fn load(&mut self, index: u64) -> Result<(), String> {
        if self.next_page != Some(index) {
            self.file
                .seek(SeekFrom::Start(index * self.page_size))
                .map_err(|e| format!("Falha ao posicionar no E57: {e}"))?;
        }
        let mut raw = vec![0u8; self.page_size as usize];
        self.file
            .read_exact(&mut raw)
            .map_err(|_| format!("E57 truncado: a página {index} está incompleta."))?;
        self.next_page = Some(index + 1);
        let split = self.logical_page() as usize;
        let stored = raw
            .get(split..)
            .and_then(|tail| <[u8; 4]>::try_from(tail).ok())
            .map(u32::from_be_bytes)
            .unwrap_or_default();
        let data = raw.get(..split).unwrap_or_default();
        if crc32c(data) != stored {
            return Err(format!(
                "E57 corrompido: o checksum da página {index} não confere."
            ));
        }
        raw.truncate(split);
        self.page = raw;
        self.page_index = Some(index);
        Ok(())
    }

    /// Reads `len` logical bytes from the current position.
    fn read(&mut self, len: u64) -> Result<Vec<u8>, String> {
        let mut out = Vec::with_capacity(len as usize);
        while (out.len() as u64) < len {
            let index = self.logical / self.logical_page();
            if self.page_index != Some(index) {
                self.load(index)?;
            }
            let start = (self.logical % self.logical_page()) as usize;
            let want = (len - out.len() as u64) as usize;
            let available = self.page.get(start..).unwrap_or_default();
            let take = want.min(available.len());
            out.extend_from_slice(available.get(..take).unwrap_or_default());
            self.logical += take as u64;
        }
        Ok(out)
    }
}

/// One element of the XML section.
#[derive(Clone, Debug, Default)]
struct XmlNode {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<XmlNode>,
    text: String,
}

impl XmlNode {
    fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    /// The name without its namespace prefix (`las:pointSourceId` → `pointSourceId`).
    fn local_name(&self) -> &str {
        self.name.rsplit(':').next().unwrap_or(&self.name)
    }

    fn child(&self, name: &str) -> Option<&XmlNode> {
        self.children.iter().find(|c| c.name == name)
    }

    fn number(&self) -> Option<f64> {
        self.text.trim().parse().ok()
    }
}

fn decode_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('&') {
        out.push_str(rest.get(..at).unwrap_or_default());
        let tail = rest.get(at..).unwrap_or_default();
        let Some(end) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let entity = tail.get(1..end).unwrap_or_default();
        let decoded = match entity {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => out.push(c),
            None => out.push_str(tail.get(..=end).unwrap_or_default()),
        }
        rest = tail.get(end + 1..).unwrap_or_default();
    }
    out.push_str(rest);
    out
}

/// Parses the XML section into its root element: elements, attributes,
/// text and CDATA; comments, declarations and processing instructions are
/// skipped.
fn parse_xml(text: &str) -> Result<XmlNode, String> {
    let invalid = || "E57 inválido: a seção XML está malformada.".to_owned();
    let mut stack: Vec<XmlNode> = vec![XmlNode::default()];
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("<!--") {
            let end = after.find("-->").ok_or_else(invalid)?;
            rest = after.get(end + 3..).unwrap_or_default();
        } else if let Some(after) = rest.strip_prefix("<![CDATA[") {
            let end = after.find("]]>").ok_or_else(invalid)?;
            if let Some(top) = stack.last_mut() {
                top.text.push_str(after.get(..end).unwrap_or_default());
            }
            rest = after.get(end + 3..).unwrap_or_default();
        } else if rest.starts_with("<?") || rest.starts_with("<!") {
            let end = rest.find('>').ok_or_else(invalid)?;
            rest = rest.get(end + 1..).unwrap_or_default();
        } else if let Some(after) = rest.strip_prefix("</") {
            let end = after.find('>').ok_or_else(invalid)?;
            let name = after.get(..end).unwrap_or_default().trim();
            let node = stack.pop().ok_or_else(invalid)?;
            if node.name != name {
                return Err(invalid());
            }
            stack.last_mut().ok_or_else(invalid)?.children.push(node);
            rest = after.get(end + 1..).unwrap_or_default();
        } else if let Some(after) = rest.strip_prefix('<') {
            let name_end = after
                .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
                .ok_or_else(invalid)?;
            let mut node = XmlNode {
                name: after.get(..name_end).unwrap_or_default().to_owned(),
                ..XmlNode::default()
            };
            let mut tail = after.get(name_end..).unwrap_or_default();
            let self_closing = loop {
                tail = tail.trim_start();
                if let Some(next) = tail.strip_prefix("/>") {
                    tail = next;
                    break true;
                }
                if let Some(next) = tail.strip_prefix('>') {
                    tail = next;
                    break false;
                }
                let eq = tail.find('=').ok_or_else(invalid)?;
                let key = tail.get(..eq).unwrap_or_default().trim().to_owned();
                let value_part = tail.get(eq + 1..).unwrap_or_default().trim_start();
                let quote = value_part.chars().next().ok_or_else(invalid)?;
                if quote != '"' && quote != '\'' {
                    return Err(invalid());
                }
                let body = value_part.get(1..).unwrap_or_default();
                let close = body.find(quote).ok_or_else(invalid)?;
                node.attrs
                    .push((key, decode_entities(body.get(..close).unwrap_or_default())));
                tail = body.get(close + 1..).unwrap_or_default();
            };
            if self_closing {
                stack.last_mut().ok_or_else(invalid)?.children.push(node);
            } else {
                stack.push(node);
            }
            rest = tail;
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            if let Some(top) = stack.last_mut() {
                top.text
                    .push_str(&decode_entities(rest.get(..end).unwrap_or_default()));
            }
            rest = rest.get(end..).unwrap_or_default();
        }
    }
    let document = stack.pop().ok_or_else(invalid)?;
    if !stack.is_empty() {
        return Err(invalid());
    }
    document.children.into_iter().next().ok_or_else(invalid)
}

/// How one prototype field is written in its bytestream.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FieldKind {
    Float { double: bool },
    Integer { min: i64 },
    Scaled { min: i64, scale: f64, offset: f64 },
}

/// One terminal field of a points prototype, in bytestream order.
#[derive(Clone, Debug, PartialEq)]
struct Field {
    name: String,
    kind: FieldKind,
    /// Bits per record in the bytestream.
    width: u32,
    /// The value range, for scaling colours.
    range: (f64, f64),
}

impl Field {
    fn value(&self, raw: u64) -> f64 {
        match self.kind {
            FieldKind::Float { double: true } => f64::from_bits(raw),
            FieldKind::Float { double: false } => f64::from(f32::from_bits(raw as u32)),
            FieldKind::Integer { min } => (i128::from(min) + i128::from(raw)) as f64,
            FieldKind::Scaled { min, scale, offset } => {
                (i128::from(min) + i128::from(raw)) as f64 * scale + offset
            }
        }
    }
}

/// Bits needed for integers from `min` to `max`, as E57's bit-pack codec writes them.
fn bit_width(min: i64, max: i64) -> Result<u32, String> {
    if max < min {
        return Err("E57 inválido: um campo tem máximo menor que o mínimo.".to_owned());
    }
    let span = (i128::from(max) - i128::from(min)) as u128;
    Ok(if span == 0 {
        0
    } else {
        128 - span.leading_zeros()
    })
}

/// The terminal fields of `prototype`, depth first, as their bytestreams follow.
fn prototype_fields(prototype: &XmlNode, out: &mut Vec<Field>) -> Result<(), String> {
    for node in &prototype.children {
        let integer_attr = |key: &str, default: i64| -> Result<i64, String> {
            node.attr(key).map_or(Ok(default), |value| {
                value
                    .trim()
                    .parse()
                    .map_err(|_| format!("E57 inválido: {key} de {} não é inteiro.", node.name))
            })
        };
        let float_attr = |key: &str, default: f64| {
            node.attr(key)
                .and_then(|value| value.trim().parse().ok())
                .unwrap_or(default)
        };
        match node.attr("type") {
            Some("Structure" | "Vector") => prototype_fields(node, out)?,
            Some("Float") => {
                let double = node.attr("precision") != Some("single");
                out.push(Field {
                    name: node.local_name().to_owned(),
                    kind: FieldKind::Float { double },
                    width: if double { 64 } else { 32 },
                    range: (float_attr("minimum", 0.0), float_attr("maximum", 1.0)),
                });
            }
            Some("Integer") => {
                let (min, max) = (
                    integer_attr("minimum", i64::MIN)?,
                    integer_attr("maximum", i64::MAX)?,
                );
                out.push(Field {
                    name: node.local_name().to_owned(),
                    kind: FieldKind::Integer { min },
                    width: bit_width(min, max)?,
                    range: (min as f64, max as f64),
                });
            }
            Some("ScaledInteger") => {
                let (min, max) = (
                    integer_attr("minimum", i64::MIN)?,
                    integer_attr("maximum", i64::MAX)?,
                );
                let (scale, offset) = (float_attr("scale", 1.0), float_attr("offset", 0.0));
                out.push(Field {
                    name: node.local_name().to_owned(),
                    kind: FieldKind::Scaled { min, scale, offset },
                    width: bit_width(min, max)?,
                    range: (min as f64 * scale + offset, max as f64 * scale + offset),
                });
            }
            Some(other) => {
                return Err(format!(
                    "Campo E57 {} do tipo {other} não é suportado em pontos.",
                    node.name
                ));
            }
            None => {}
        }
    }
    Ok(())
}

/// A bytestream being decoded: the bytes received and the bit where the
/// next record starts.
#[derive(Default)]
struct Stream {
    bytes: Vec<u8>,
    bit: u64,
}

impl Stream {
    fn available(&self, width: u32) -> u64 {
        if width == 0 {
            return u64::MAX;
        }
        (self.bytes.len() as u64 * 8).saturating_sub(self.bit) / u64::from(width)
    }

    /// The next `width` bits, least significant first.
    fn take(&mut self, width: u32) -> u64 {
        if width == 0 {
            return 0;
        }
        let start = (self.bit / 8) as usize;
        let shift = (self.bit % 8) as u32;
        let mut acc = 0u128;
        for (k, &byte) in self
            .bytes
            .get(start..)
            .unwrap_or_default()
            .iter()
            .take(9)
            .enumerate()
        {
            acc |= u128::from(byte) << (8 * k);
        }
        self.bit += u64::from(width);
        let mask = if width >= 64 {
            u128::from(u64::MAX)
        } else {
            (1u128 << width) - 1
        };
        ((acc >> shift) & mask) as u64
    }

    /// Drops the bytes every later record is past.
    fn compact(&mut self) {
        let whole = (self.bit / 8) as usize;
        if whole > 0 {
            self.bytes.drain(..whole.min(self.bytes.len()));
            self.bit -= whole as u64 * 8;
        }
    }
}

/// A scan's pose: rotation quaternion `(w, x, y, z)` and translation.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    rotation: [f64; 4],
    translation: [f64; 3],
}

impl Pose {
    const IDENTITY: Self = Self {
        rotation: [1.0, 0.0, 0.0, 0.0],
        translation: [0.0; 3],
    };

    fn of(scan: &XmlNode) -> Self {
        let Some(pose) = scan.child("pose") else {
            return Self::IDENTITY;
        };
        let value = |group: &str, axis: &str, default: f64| {
            pose.child(group)
                .and_then(|g| g.child(axis))
                .map(|node| node.number().unwrap_or(0.0))
                .unwrap_or(default)
        };
        let mut rotation = [
            value("rotation", "w", 1.0),
            value("rotation", "x", 0.0),
            value("rotation", "y", 0.0),
            value("rotation", "z", 0.0),
        ];
        let norm = rotation.iter().map(|v| v * v).sum::<f64>().sqrt();
        if norm > 1e-12 {
            for v in &mut rotation {
                *v /= norm;
            }
        } else {
            rotation = Self::IDENTITY.rotation;
        }
        Self {
            rotation,
            translation: [
                value("translation", "x", 0.0),
                value("translation", "y", 0.0),
                value("translation", "z", 0.0),
            ],
        }
    }

    fn apply(&self, p: [f64; 3]) -> [f64; 3] {
        let [w, qx, qy, qz] = self.rotation;
        let cross = |a: [f64; 3], b: [f64; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let q = [qx, qy, qz];
        let t = cross(q, p).map(|v| 2.0 * v);
        let u = cross(q, t);
        [
            p[0] + w * t[0] + u[0] + self.translation[0],
            p[1] + w * t[1] + u[1] + self.translation[1],
            p[2] + w * t[2] + u[2] + self.translation[2],
        ]
    }
}

/// Where each needed value sits among a scan's fields.
struct Layout {
    cartesian: Option<[usize; 3]>,
    spherical: Option<[usize; 3]>,
    invalid: Option<usize>,
    color: Option<[usize; 3]>,
}

impl Layout {
    fn of(fields: &[Field]) -> Self {
        let find = |name: &str| fields.iter().position(|f| f.name == name);
        let three = |a: &str, b: &str, c: &str| Some([find(a)?, find(b)?, find(c)?]);
        let cartesian = three("cartesianX", "cartesianY", "cartesianZ");
        Self {
            cartesian,
            spherical: three("sphericalRange", "sphericalAzimuth", "sphericalElevation"),
            invalid: if cartesian.is_some() {
                find("cartesianInvalidState")
            } else {
                find("sphericalInvalidState")
            },
            color: three("colorRed", "colorGreen", "colorBlue"),
        }
    }
}

/// What a read found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct E57Summary {
    pub scans: usize,
    pub records: u64,
}

/// Reads every scan of the E57 file at `path`, handing each valid point
/// (posed, in metres) and its colour to `sink`, which returns `false` to stop.
pub(super) fn read_points(
    path: &Path,
    mut sink: impl FnMut([f64; 3], Option<[u8; 3]>) -> bool,
) -> Result<E57Summary, String> {
    let file = File::open(path)
        .map_err(|e| format!("Não foi possível abrir E57 {}: {e}", path.display()))?;
    let mut header = [0u8; 48];
    let mut file = BufReader::new(file);
    file.read_exact(&mut header)
        .map_err(|e| format!("Cabeçalho E57 incompleto: {e}"))?;
    if header.get(..8) != Some(b"ASTM-E57".as_slice()) {
        return Err("Arquivo não é um E57 válido (assinatura 'ASTM-E57' ausente).".to_owned());
    }
    let u64_at = |at: usize| {
        header
            .get(at..at + 8)
            .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
            .map(u64::from_le_bytes)
            .unwrap_or_default()
    };
    let (xml_offset, xml_len, page_size) = (u64_at(24), u64_at(32), u64_at(40));
    if !(64..=1 << 20).contains(&page_size) {
        return Err(format!("E57 inválido: páginas de {page_size} bytes."));
    }
    if xml_len == 0 || xml_len > MAX_XML_BYTES {
        return Err("Seção XML E57 ausente ou excede o limite de 16 MB.".to_owned());
    }
    let mut reader = PagedReader {
        file,
        page_size,
        next_page: None,
        page: Vec::new(),
        page_index: None,
        logical: 0,
    };
    // The header page is checked like every other one.
    reader.seek_physical(0)?;
    reader.read(48)?;
    reader.seek_physical(xml_offset)?;
    let xml_bytes = reader.read(xml_len)?;
    let xml = String::from_utf8(xml_bytes)
        .map_err(|_| "E57 inválido: a seção XML não é UTF-8.".to_owned())?;
    let root = parse_xml(&xml)?;
    let scans: Vec<&XmlNode> = root
        .child("data3D")
        .map(|data| data.children.iter().collect())
        .unwrap_or_default();
    if scans.is_empty() {
        return Err("E57 sem varreduras (data3D).".to_owned());
    }

    let mut summary = E57Summary::default();
    for scan in scans {
        let Some(points) = scan.child("points") else {
            continue;
        };
        if points
            .child("codecs")
            .is_some_and(|codecs| !codecs.children.is_empty())
        {
            return Err("E57 com codec de compressão não suportado (só bitPackCodec).".to_owned());
        }
        let file_offset: u64 = points
            .attr("fileOffset")
            .and_then(|v| v.trim().parse().ok())
            .ok_or("E57 inválido: pontos sem fileOffset.")?;
        let record_count: u64 = points
            .attr("recordCount")
            .and_then(|v| v.trim().parse().ok())
            .ok_or("E57 inválido: pontos sem recordCount.")?;
        let mut fields = Vec::new();
        if let Some(prototype) = points.child("prototype") {
            prototype_fields(prototype, &mut fields)?;
        }
        let layout = Layout::of(&fields);
        if layout.cartesian.is_none() && layout.spherical.is_none() {
            return Err("E57 sem coordenadas cartesianas nem esféricas nos pontos.".to_owned());
        }
        let pose = Pose::of(scan);
        summary.scans += 1;
        if record_count == 0 {
            continue;
        }

        reader.seek_physical(file_offset)?;
        let section_start = reader.logical;
        let section = reader.read(32)?;
        let section_u64 = |at: usize| {
            section
                .get(at..at + 8)
                .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
                .map(u64::from_le_bytes)
                .unwrap_or_default()
        };
        if section.first() != Some(&1) {
            return Err("E57 inválido: a seção de pontos não é um vetor comprimido.".to_owned());
        }
        let section_end = section_start + section_u64(8);
        reader.seek_physical(section_u64(16))?;

        let mut streams: Vec<Stream> = fields.iter().map(|_| Stream::default()).collect();
        let mut remaining = record_count;
        let mut values = vec![0f64; fields.len()];
        while remaining > 0 && reader.logical < section_end {
            let head = reader.read(4)?;
            let packet_type = head.first().copied().unwrap_or_default();
            let length = u64::from(u16::from_le_bytes([
                head.get(2).copied().unwrap_or_default(),
                head.get(3).copied().unwrap_or_default(),
            ])) + 1;
            if length < 4 {
                return Err("E57 inválido: pacote menor que o cabeçalho.".to_owned());
            }
            let body = reader.read(length - 4)?;
            if packet_type != 1 {
                continue;
            }
            let count = u16::from_le_bytes([
                body.first().copied().unwrap_or_default(),
                body.get(1).copied().unwrap_or_default(),
            ]) as usize;
            if count != fields.len() {
                return Err(format!(
                    "E57 inválido: pacote com {count} fluxos para {} campos.",
                    fields.len()
                ));
            }
            let mut cursor = 2 + 2 * count;
            for (k, stream) in streams.iter_mut().enumerate() {
                let len = u16::from_le_bytes([
                    body.get(2 + 2 * k).copied().unwrap_or_default(),
                    body.get(3 + 2 * k).copied().unwrap_or_default(),
                ]) as usize;
                let chunk = body
                    .get(cursor..cursor + len)
                    .ok_or("E57 inválido: fluxo maior que o pacote.")?;
                stream.bytes.extend_from_slice(chunk);
                cursor += len;
            }
            let ready = streams
                .iter()
                .zip(&fields)
                .map(|(stream, field)| stream.available(field.width))
                .min()
                .unwrap_or(0)
                .min(remaining);
            for _ in 0..ready {
                for ((stream, field), value) in
                    streams.iter_mut().zip(&fields).zip(values.iter_mut())
                {
                    *value = field.value(stream.take(field.width));
                }
                summary.records += 1;
                if layout
                    .invalid
                    .and_then(|i| values.get(i))
                    .is_some_and(|state| *state != 0.0)
                {
                    continue;
                }
                let at = |i: usize| values.get(i).copied().unwrap_or_default();
                let local = if let Some([x, y, z]) = layout.cartesian {
                    [at(x), at(y), at(z)]
                } else if let Some([r, azimuth, elevation]) = layout.spherical {
                    let (range, az, el) = (at(r), at(azimuth), at(elevation));
                    [
                        range * el.cos() * az.cos(),
                        range * el.cos() * az.sin(),
                        range * el.sin(),
                    ]
                } else {
                    continue;
                };
                let color = layout.color.map(|channels| {
                    channels.map(|i| {
                        let (lo, hi) = fields.get(i).map_or((0.0, 255.0), |f| f.range);
                        let unit = if hi > lo {
                            (at(i) - lo) / (hi - lo)
                        } else {
                            0.0
                        };
                        (unit.clamp(0.0, 1.0) * 255.0).round() as u8
                    })
                });
                if !sink(pose.apply(local), color) {
                    return Ok(summary);
                }
            }
            remaining -= ready;
            for stream in &mut streams {
                stream.compact();
            }
        }
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32c_matches_the_standard_check_value() {
        assert_eq!(crc32c(b"123456789"), 0xE306_9283);
    }

    #[test]
    fn the_xml_reader_handles_cdata_entities_and_empty_elements() {
        let root = parse_xml(
            "<?xml version=\"1.0\"?>\n<!-- c --><e57Root type=\"Structure\" a='1 &amp; 2'>\
             <name type=\"String\"><![CDATA[x < y]]></name><v type=\"Integer\"/>\
             <las:id type=\"Integer\">7</las:id></e57Root>",
        )
        .expect("well formed");
        assert_eq!(root.name, "e57Root");
        assert_eq!(root.attr("a"), Some("1 & 2"));
        assert_eq!(root.child("name").map(|n| n.text.as_str()), Some("x < y"));
        assert_eq!(root.child("v").map(|n| n.children.len()), Some(0));
        assert_eq!(root.children[2].local_name(), "id");
        assert_eq!(root.children[2].number(), Some(7.0));
        assert!(parse_xml("<a><b></a>").is_err());
    }

    #[test]
    fn integer_fields_take_the_bits_their_range_needs() {
        assert_eq!(bit_width(0, 0), Ok(0));
        assert_eq!(bit_width(0, 1), Ok(1));
        assert_eq!(bit_width(0, 255), Ok(8));
        assert_eq!(bit_width(-100_000, 100_000), Ok(18));
        assert_eq!(bit_width(i64::from(i32::MIN), i64::from(i32::MAX)), Ok(32));
        assert_eq!(bit_width(i64::MIN, i64::MAX), Ok(64));
        assert!(bit_width(1, 0).is_err());
    }
}
