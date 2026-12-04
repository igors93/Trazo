//! Built-in catalogue of EN 10365 (`IPE`, `HEA`, `HEB`), Gerdau / ASTM (`W`, `HP`, `U`, `L`),
//! ABNT NBR 6355 LSF (`Ue`, `U LSF`), and circular/rectangular hollow steel sections (`RHS`, `SHS`, `CHS`).

use super::{SectionProfile, Shape, SteelGrade};

/// Catalog row: `(name, depth_mm, width_mm, web_mm, flange_mm, radius_mm)`.
type RolledRow = (&'static str, f64, f64, f64, f64, f64);

const IPE: &[RolledRow] = &[
    ("IPE 80", 80.0, 46.0, 3.8, 5.2, 5.0),
    ("IPE 100", 100.0, 55.0, 4.1, 5.7, 7.0),
    ("IPE 120", 120.0, 64.0, 4.4, 6.3, 7.0),
    ("IPE 140", 140.0, 73.0, 4.7, 6.9, 7.0),
    ("IPE 160", 160.0, 82.0, 5.0, 7.4, 9.0),
    ("IPE 180", 180.0, 91.0, 5.3, 8.0, 9.0),
    ("IPE 200", 200.0, 100.0, 5.6, 8.5, 12.0),
    ("IPE 220", 220.0, 110.0, 5.9, 9.2, 12.0),
    ("IPE 240", 240.0, 120.0, 6.2, 9.8, 15.0),
    ("IPE 270", 270.0, 135.0, 6.6, 10.2, 15.0),
    ("IPE 300", 300.0, 150.0, 7.1, 10.7, 15.0),
    ("IPE 330", 330.0, 160.0, 7.5, 11.5, 18.0),
    ("IPE 360", 360.0, 170.0, 8.0, 12.7, 18.0),
    ("IPE 400", 400.0, 180.0, 8.6, 13.5, 21.0),
    ("IPE 450", 450.0, 190.0, 9.4, 14.6, 21.0),
    ("IPE 500", 500.0, 200.0, 10.2, 16.0, 21.0),
    ("IPE 550", 550.0, 210.0, 11.1, 17.2, 24.0),
    ("IPE 600", 600.0, 220.0, 12.0, 19.0, 24.0),
];

const HEA: &[RolledRow] = &[
    ("HEA 100", 96.0, 100.0, 5.0, 8.0, 12.0),
    ("HEA 120", 114.0, 120.0, 5.0, 8.0, 12.0),
    ("HEA 140", 133.0, 140.0, 5.5, 8.5, 12.0),
    ("HEA 160", 152.0, 160.0, 6.0, 9.0, 15.0),
    ("HEA 180", 171.0, 180.0, 6.0, 9.5, 15.0),
    ("HEA 200", 190.0, 200.0, 6.5, 10.0, 18.0),
    ("HEA 220", 210.0, 220.0, 7.0, 11.0, 18.0),
    ("HEA 240", 230.0, 240.0, 7.5, 12.0, 21.0),
    ("HEA 260", 250.0, 260.0, 7.5, 12.5, 24.0),
    ("HEA 280", 270.0, 280.0, 8.0, 13.0, 24.0),
    ("HEA 300", 290.0, 300.0, 8.5, 14.0, 27.0),
    ("HEA 320", 310.0, 300.0, 9.0, 15.5, 27.0),
    ("HEA 360", 350.0, 300.0, 10.0, 17.5, 27.0),
    ("HEA 400", 390.0, 300.0, 11.0, 19.0, 27.0),
];

const HEB: &[RolledRow] = &[
    ("HEB 100", 100.0, 100.0, 6.0, 10.0, 12.0),
    ("HEB 120", 120.0, 120.0, 6.5, 11.0, 12.0),
    ("HEB 140", 140.0, 140.0, 7.0, 12.0, 12.0),
    ("HEB 160", 160.0, 160.0, 8.0, 13.0, 15.0),
    ("HEB 180", 180.0, 180.0, 8.5, 14.0, 15.0),
    ("HEB 200", 200.0, 200.0, 9.0, 15.0, 18.0),
    ("HEB 220", 220.0, 220.0, 9.5, 16.0, 18.0),
    ("HEB 240", 240.0, 240.0, 10.0, 17.0, 21.0),
    ("HEB 260", 260.0, 260.0, 10.0, 17.5, 24.0),
    ("HEB 280", 280.0, 280.0, 10.5, 18.0, 24.0),
    ("HEB 300", 300.0, 300.0, 11.0, 19.0, 27.0),
    ("HEB 320", 320.0, 300.0, 11.5, 20.5, 27.0),
    ("HEB 360", 360.0, 300.0, 12.5, 22.5, 27.0),
    ("HEB 400", 400.0, 300.0, 13.5, 24.0, 27.0),
];

/// Gerdau / ASTM A6 Brazilian W and HP wide-flange sections (NBR 15980).
const GERDAU_W_HP: &[RolledRow] = &[
    ("W 150x13.0", 148.0, 100.0, 4.3, 4.9, 8.0),
    ("W 150x18.0", 153.0, 102.0, 5.8, 7.1, 8.0),
    ("W 150x22.5", 152.0, 152.0, 5.8, 6.6, 8.0),
    ("W 200x15.0", 200.0, 100.0, 4.3, 5.2, 8.0),
    ("W 200x19.3", 203.0, 102.0, 5.8, 6.5, 8.0),
    ("W 200x22.5", 206.0, 102.0, 6.2, 8.0, 8.0),
    ("W 200x26.6", 207.0, 133.0, 5.8, 8.4, 8.0),
    ("W 200x31.3", 210.0, 134.0, 6.4, 10.2, 8.0),
    ("W 200x35.9", 201.0, 165.0, 6.2, 10.2, 8.0),
    ("W 200x41.7", 205.0, 166.0, 7.2, 11.8, 8.0),
    ("W 200x46.1", 203.0, 203.0, 7.2, 11.0, 10.0),
    ("W 250x17.9", 251.0, 101.0, 4.8, 5.3, 8.0),
    ("W 250x22.3", 254.0, 102.0, 5.8, 6.9, 8.0),
    ("W 250x25.3", 257.0, 102.0, 6.1, 8.4, 8.0),
    ("W 250x28.4", 260.0, 102.0, 6.4, 10.0, 8.0),
    ("W 250x32.7", 258.0, 146.0, 6.1, 9.1, 8.0),
    ("W 250x38.5", 262.0, 147.0, 6.6, 11.2, 8.0),
    ("W 250x44.8", 266.0, 148.0, 7.6, 13.0, 8.0),
    ("W 310x21.0", 303.0, 101.0, 5.1, 5.7, 10.0),
    ("W 310x28.3", 309.0, 102.0, 6.0, 8.9, 10.0),
    ("W 310x32.7", 313.0, 102.0, 6.6, 10.8, 10.0),
    ("W 310x38.7", 310.0, 165.0, 5.8, 9.7, 10.0),
    ("W 310x44.5", 313.0, 166.0, 6.6, 11.2, 10.0),
    ("W 310x52.0", 317.0, 167.0, 7.6, 13.2, 10.0),
    ("W 360x32.9", 349.0, 127.0, 5.8, 8.5, 10.0),
    ("W 360x39.0", 353.0, 128.0, 6.5, 10.7, 10.0),
    ("W 360x44.0", 352.0, 171.0, 6.9, 9.8, 10.0),
    ("W 360x51.0", 355.0, 171.0, 7.2, 11.6, 10.0),
    ("W 410x38.8", 399.0, 140.0, 6.4, 8.8, 10.0),
    ("W 410x46.1", 403.0, 140.0, 7.0, 11.2, 10.0),
    ("W 410x53.0", 403.0, 177.0, 7.5, 10.9, 10.0),
    ("HP 200x53.0", 204.0, 207.0, 11.3, 11.3, 10.0),
    ("HP 250x62.0", 246.0, 256.0, 10.5, 10.7, 12.0),
    ("HP 310x79.0", 299.0, 306.0, 11.0, 11.0, 15.0),
];

/// Rolled U channels (Gerdau / ASTM).
const CHANNELS_U: &[RolledRow] = &[
    ("U 75x6.1", 76.2, 35.8, 4.3, 6.9, 6.0),
    ("U 100x8.0", 101.6, 40.2, 4.7, 7.5, 6.0),
    ("U 127x10.0", 127.0, 44.4, 4.8, 8.1, 7.0),
    ("U 152x12.2", 152.4, 48.8, 5.1, 8.7, 8.0),
    ("U 203x17.1", 203.2, 57.4, 5.6, 9.9, 10.0),
    ("U 254x22.8", 254.0, 66.0, 6.1, 11.1, 10.0),
];

/// Rolled equal-leg angles (L, cantoneiras Gerdau).
const ANGLES_L: &[(&str, f64, f64, f64)] = &[
    ("L 38x4.8", 38.1, 4.76, 5.0),
    ("L 51x4.8", 50.8, 4.76, 6.0),
    ("L 51x6.4", 50.8, 6.35, 6.0),
    ("L 64x6.4", 63.5, 6.35, 7.0),
    ("L 76x6.4", 76.2, 6.35, 8.0),
    ("L 76x9.5", 76.2, 9.52, 8.0),
    ("L 102x9.5", 101.6, 9.52, 10.0),
];

/// Hollow structural sections RHS, SHS and CHS.
const TUBES: &[(&str, Shape, f64, f64, f64)] = &[
    ("RHS 100x50x3.0", Shape::Rhs, 100.0, 50.0, 3.0),
    ("RHS 150x100x4.75", Shape::Rhs, 150.0, 100.0, 4.75),
    ("RHS 200x100x6.3", Shape::Rhs, 200.0, 100.0, 6.3),
    ("SHS 80x80x3.0", Shape::Rhs, 80.0, 80.0, 3.0),
    ("SHS 100x100x4.75", Shape::Rhs, 100.0, 100.0, 4.75),
    ("SHS 150x150x6.3", Shape::Rhs, 150.0, 150.0, 6.3),
    ("CHS 76.1x3.2", Shape::Chs, 76.1, 76.1, 3.2),
    ("CHS 101.6x4.0", Shape::Chs, 101.6, 101.6, 4.0),
    ("CHS 114.3x4.5", Shape::Chs, 114.3, 114.3, 4.5),
    ("CHS 168.3x6.3", Shape::Chs, 168.3, 168.3, 6.3),
];

/// Cold-formed LSF profiles (ABNT NBR 6355 / NBR 15253): `(name, depth, width, lip, thickness)`.
const LSF_SECTIONS: &[(&str, f64, f64, f64, f64)] = &[
    ("Ue 90x40x12x0.95", 90.0, 40.0, 12.0, 0.95),
    ("Ue 90x40x12x1.25", 90.0, 40.0, 12.0, 1.25),
    ("Ue 140x40x12x0.95", 140.0, 40.0, 12.0, 0.95),
    ("Ue 140x40x12x1.25", 140.0, 40.0, 12.0, 1.25),
    ("Ue 200x50x17x1.50", 200.0, 50.0, 17.0, 1.50),
    ("U 90x30x0.95", 90.0, 30.0, 0.0, 0.95),
    ("U 140x30x0.95", 140.0, 30.0, 0.0, 0.95),
];

fn norm_key(raw: &str) -> String {
    let key: String = raw
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_uppercase()
        .replace(',', ".");
    if let Some(rest) = key.strip_prefix("HE")
        && (rest.ends_with('A') || rest.ends_with('B'))
    {
        let (size, series) = rest.split_at(rest.len().saturating_sub(1));
        return format!("HE{series}{size}");
    }
    key
}

fn strip_dot_zero(s: &str) -> &str {
    s.strip_suffix(".0").unwrap_or(s)
}

fn match_row(name: &str, query: &str) -> bool {
    let a = norm_key(name);
    if a == query {
        return true;
    }
    strip_dot_zero(&a) == strip_dot_zero(query)
}

/// Looks up a profile from EN 10365, Gerdau/ASTM, NBR 6355 LSF, or hollow tube tables.
pub fn lookup(name: &str) -> Option<SectionProfile> {
    let query = norm_key(name);
    if query.is_empty() {
        return None;
    }
    for (shape, table) in [
        (Shape::I, IPE),
        (Shape::I, HEA),
        (Shape::I, HEB),
        (Shape::I, GERDAU_W_HP),
        (Shape::U, CHANNELS_U),
    ] {
        if let Some(&(canonical, d, b, web, flange, radius)) =
            table.iter().find(|r| match_row(r.0, &query))
        {
            return Some(SectionProfile {
                shape,
                name: canonical.to_owned(),
                width_mm: b,
                depth_mm: d,
                web_mm: web,
                flange_mm: flange,
                thickness_mm: 0.0,
                lip_mm: 0.0,
                radius_mm: radius,
                turned: false,
            });
        }
    }
    if let Some(&(canonical, leg, t, radius)) = ANGLES_L.iter().find(|r| match_row(r.0, &query)) {
        return Some(SectionProfile {
            shape: Shape::L,
            name: canonical.to_owned(),
            width_mm: leg,
            depth_mm: leg,
            web_mm: 0.0,
            flange_mm: 0.0,
            thickness_mm: t,
            lip_mm: 0.0,
            radius_mm: radius,
            turned: false,
        });
    }
    if let Some(&(canonical, shape, depth, width, t)) =
        TUBES.iter().find(|r| match_row(r.0, &query))
    {
        return Some(SectionProfile {
            shape,
            name: canonical.to_owned(),
            width_mm: width,
            depth_mm: depth,
            web_mm: 0.0,
            flange_mm: 0.0,
            thickness_mm: t,
            lip_mm: 0.0,
            radius_mm: 0.0,
            turned: false,
        });
    }
    if let Some(&(canonical, depth, width, lip, t)) =
        LSF_SECTIONS.iter().find(|r| match_row(r.0, &query))
    {
        return Some(SectionProfile {
            shape: if lip > 0.0 { Shape::Ue } else { Shape::U },
            name: canonical.to_owned(),
            width_mm: width,
            depth_mm: depth,
            web_mm: t,
            flange_mm: t,
            thickness_mm: t,
            lip_mm: lip,
            radius_mm: 0.0,
            turned: false,
        });
    }
    None
}

/// Recommended default steel grade for a catalogued profile name.
pub fn recommended_grade(name: &str) -> SteelGrade {
    let q = norm_key(name);
    if q.starts_with("UE") || q.starts_with("U90") || q.starts_with("U140") {
        SteelGrade::Zar230
    } else if q.starts_with('W') || q.starts_with("HP") {
        SteelGrade::A572Gr50
    } else {
        SteelGrade::A36
    }
}

/// Every catalogued section name in display order.
pub fn all_names() -> Vec<&'static str> {
    let mut names = Vec::new();
    for r in GERDAU_W_HP {
        names.push(r.0);
    }
    for r in IPE {
        names.push(r.0);
    }
    for r in HEA {
        names.push(r.0);
    }
    for r in HEB {
        names.push(r.0);
    }
    for r in TUBES {
        names.push(r.0);
    }
    for r in CHANNELS_U {
        names.push(r.0);
    }
    for r in ANGLES_L {
        names.push(r.0);
    }
    for r in LSF_SECTIONS {
        names.push(r.0);
    }
    names
}

/// Common structural sections surfaced first in UI selectors for beams and columns.
pub fn beam_column_presets() -> Vec<&'static str> {
    vec![
        "W 150x13.0",
        "W 150x18.0",
        "W 150x22.5",
        "W 200x15.0",
        "W 200x19.3",
        "W 200x26.6",
        "W 200x35.9",
        "W 250x25.3",
        "W 250x32.7",
        "W 310x28.3",
        "W 310x38.7",
        "W 360x44.0",
        "HP 200x53.0",
        "HP 250x62.0",
        "IPE 160",
        "IPE 200",
        "IPE 240",
        "IPE 300",
        "HEA 140",
        "HEA 180",
        "HEA 200",
        "HEB 140",
        "HEB 200",
        "RHS 150x100x4.75",
        "RHS 200x100x6.3",
        "SHS 100x100x4.75",
        "SHS 150x150x6.3",
        "CHS 114.3x4.5",
        "CHS 168.3x6.3",
        "Ue 140x40x12x1.25",
        "Ue 200x50x17x1.50",
    ]
}
