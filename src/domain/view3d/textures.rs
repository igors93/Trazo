//! Real-world metric procedural textures, custom PNG/JPEG texture loading and
//! per-face `Paint` (`PT`) overrides for Trazo 3D views (T-34).

use base64::Engine as _;
use serde::{Deserialize, Serialize};

/// Surface texture kind applied in 3D (both CPU rasterizer and GPU shader).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextureKind {
    #[default]
    Flat,
    Brick,
    ConcreteBlock,
    Wood,
    CeramicTile,
    Concrete,
    FloorTile,
    CustomImage,
}

impl TextureKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Flat => "Pintura lisa",
            Self::Brick => "Tijolo cerâmico",
            Self::ConcreteBlock => "Bloco de concreto",
            Self::Wood => "Madeira",
            Self::CeramicTile => "Telha cerâmica",
            Self::Concrete => "Concreto aparente",
            Self::FloorTile => "Piso cerâmico / Porcelanato",
            Self::CustomImage => "Imagem personalizada (PNG/JPEG)",
        }
    }

    pub fn gpu_material_id(self) -> u32 {
        match self {
            Self::Flat | Self::CustomImage => 0,
            Self::Brick | Self::ConcreteBlock => 1,
            Self::Wood => 2,
            Self::FloorTile => 3,
            Self::CeramicTile => 4,
            Self::Concrete => 5,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "lisa" | "flat" | "pintura" => Some(Self::Flat),
            "tijolo" | "brick" => Some(Self::Brick),
            "bloco" | "concrete_block" => Some(Self::ConcreteBlock),
            "madeira" | "wood" => Some(Self::Wood),
            "telha" | "ceramic_tile" => Some(Self::CeramicTile),
            "concreto" | "concrete" => Some(Self::Concrete),
            "piso" | "porcelanato" | "floor_tile" => Some(Self::FloorTile),
            "imagem" | "custom_image" => Some(Self::CustomImage),
            _ => None,
        }
    }
}

/// Reusable material/texture specification with real-world physical repeat size (metres).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialPaintSpec {
    pub name: String,
    #[serde(default)]
    pub texture: TextureKind,
    pub base_rgba: [f32; 4],
    /// Physical size of one texture tile in metres (e.g. `0.60` for 60×60 cm porcelain).
    #[serde(default = "default_tile_size_m")]
    pub tile_size_m: f32,
    /// Optional embedded PNG/JPEG bytes encoded as base64 for custom image textures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_base64: Option<String>,
}

fn default_tile_size_m() -> f32 {
    0.60
}

impl Default for MaterialPaintSpec {
    fn default() -> Self {
        Self::preset_palette()[0].clone()
    }
}

impl MaterialPaintSpec {
    /// Curated Brazilian architectural surface palette for the `Paint` (`PT`) tool.
    pub fn preset_palette() -> Vec<Self> {
        vec![
            Self {
                name: "Reboco Branco".to_owned(),
                texture: TextureKind::Flat,
                base_rgba: [0.95, 0.95, 0.93, 1.0],
                tile_size_m: 1.0,
                image_base64: None,
            },
            Self {
                name: "Tijolo Aparente".to_owned(),
                texture: TextureKind::Brick,
                base_rgba: [0.74, 0.37, 0.25, 1.0],
                tile_size_m: 0.40,
                image_base64: None,
            },
            Self {
                name: "Bloco de Concreto".to_owned(),
                texture: TextureKind::ConcreteBlock,
                base_rgba: [0.66, 0.67, 0.65, 1.0],
                tile_size_m: 0.40,
                image_base64: None,
            },
            Self {
                name: "Madeira Cumaru".to_owned(),
                texture: TextureKind::Wood,
                base_rgba: [0.58, 0.38, 0.22, 1.0],
                tile_size_m: 0.30,
                image_base64: None,
            },
            Self {
                name: "Telha Cerâmica".to_owned(),
                texture: TextureKind::CeramicTile,
                base_rgba: [0.76, 0.40, 0.26, 1.0],
                tile_size_m: 0.35,
                image_base64: None,
            },
            Self {
                name: "Concreto Aparente".to_owned(),
                texture: TextureKind::Concrete,
                base_rgba: [0.62, 0.64, 0.66, 1.0],
                tile_size_m: 1.20,
                image_base64: None,
            },
            Self {
                name: "Porcelanato 60×60".to_owned(),
                texture: TextureKind::FloorTile,
                base_rgba: [0.88, 0.87, 0.84, 1.0],
                tile_size_m: 0.60,
                image_base64: None,
            },
            Self {
                name: "Pintura Azul Trazo".to_owned(),
                texture: TextureKind::Flat,
                base_rgba: [0.16, 0.44, 0.82, 1.0],
                tile_size_m: 1.0,
                image_base64: None,
            },
            Self {
                name: "Pintura Terracota".to_owned(),
                texture: TextureKind::Flat,
                base_rgba: [0.78, 0.42, 0.32, 1.0],
                tile_size_m: 1.0,
                image_base64: None,
            },
        ]
    }

    /// Loads an external PNG/JPEG image into a metric-tiled [`MaterialPaintSpec`].
    pub fn from_image_bytes(name: String, bytes: &[u8], tile_size_m: f32) -> Result<Self, String> {
        let _img = image::load_from_memory(bytes)
            .map_err(|e| format!("Imagem de textura inválida (use PNG ou JPEG): {e}"))?;
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        Ok(Self {
            name,
            texture: TextureKind::CustomImage,
            base_rgba: [1.0, 1.0, 1.0, 1.0],
            tile_size_m: tile_size_m.clamp(0.05, 20.0),
            image_base64: Some(encoded),
        })
    }
}

/// Identifies a single planar face on an element for `Paint` (`PT`) overrides.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FacePaintKey {
    /// Canonical element identifier, e.g. `"wall:12"`, `"room:3"`, `"fixture:5"`.
    pub element_key: String,
    pub plane_id: u32,
}

/// One persisted per-face paint override on a project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FacePaint {
    pub key: FacePaintKey,
    pub material: MaterialPaintSpec,
}

/// Evaluates a real-world-metric procedural texture at surface coordinates `(u_m, v_m)`.
pub fn sample_procedural_texture(
    kind: TextureKind,
    u_m: f32,
    v_m: f32,
    base: [f32; 4],
    tile_size_m: f32,
) -> [f32; 4] {
    let tile = tile_size_m.clamp(0.05, 20.0);
    let u = (u_m / tile).rem_euclid(1.0);
    let v = (v_m / tile).rem_euclid(1.0);
    let mul = |f: f32| {
        [
            (base[0] * f).clamp(0.0, 1.0),
            (base[1] * f).clamp(0.0, 1.0),
            (base[2] * f).clamp(0.0, 1.0),
            base[3],
        ]
    };
    match kind {
        TextureKind::Flat | TextureKind::CustomImage => base,
        TextureKind::Brick => {
            let row = (v_m / (tile * 0.25)).floor();
            let shift = if (row as i32).rem_euclid(2) == 1 {
                0.5
            } else {
                0.0
            };
            let bx = (u_m / (tile * 0.5) + shift).rem_euclid(1.0);
            let by = (v_m / (tile * 0.25)).rem_euclid(1.0);
            if bx > 0.92 || by > 0.86 {
                [0.80, 0.79, 0.76, base[3]]
            } else {
                let shade = 0.93 + 0.12 * ((row * 1.7 + bx * 3.1).sin() * 0.5 + 0.5);
                mul(shade)
            }
        }
        TextureKind::ConcreteBlock => {
            let row = (v_m / (tile * 0.5)).floor();
            let shift = if (row as i32).rem_euclid(2) == 1 {
                0.5
            } else {
                0.0
            };
            let bx = (u_m / tile + shift).rem_euclid(1.0);
            let by = (v_m / (tile * 0.5)).rem_euclid(1.0);
            if bx > 0.95 || by > 0.92 {
                mul(0.80)
            } else {
                mul(0.96 + 0.06 * ((u * 13.0 + v * 17.0).sin() * 0.5 + 0.5))
            }
        }
        TextureKind::Wood => {
            let grain = (u_m * 24.0 + (v_m * 4.0).sin() * 1.6).sin() * 0.5 + 0.5;
            let plank = if (u_m / (tile * 0.5)).rem_euclid(1.0) > 0.96 {
                0.78
            } else {
                1.0
            };
            mul((0.88 + 0.18 * grain) * plank)
        }
        TextureKind::CeramicTile => {
            let wave = (u_m / (tile * 0.45) * std::f32::consts::TAU).sin() * 0.5 + 0.5;
            let lap = if (v_m / tile).rem_euclid(1.0) > 0.93 {
                0.82
            } else {
                1.0
            };
            mul((0.86 + 0.20 * wave) * lap)
        }
        TextureKind::Concrete => {
            let n = ((u_m * 9.3).sin() * (v_m * 11.7).cos()) * 0.05;
            let joint = if u > 0.985 || v > 0.985 { 0.86 } else { 1.0 };
            mul((0.98 + n) * joint)
        }
        TextureKind::FloorTile => {
            if u > 0.96 || v > 0.96 {
                mul(0.82)
            } else {
                mul(0.99)
            }
        }
    }
}

/// Decoded custom PNG/JPEG texture image sampled in real-world metres.
#[derive(Clone, Debug)]
pub struct DecodedTexture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub tile_size_m: f32,
}

impl DecodedTexture {
    pub fn from_spec(spec: &MaterialPaintSpec) -> Option<Self> {
        let b64 = spec.image_base64.as_deref()?;
        let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
        let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
        let (width, height) = img.dimensions();
        (width > 0 && height > 0).then(|| Self {
            width,
            height,
            rgba: img.into_raw(),
            tile_size_m: spec.tile_size_m.clamp(0.05, 20.0),
        })
    }

    pub fn sample(&self, u_m: f32, v_m: f32) -> [f32; 4] {
        let u = (u_m / self.tile_size_m).rem_euclid(1.0);
        let v = (v_m / self.tile_size_m).rem_euclid(1.0);
        let x = ((u * self.width as f32) as u32).min(self.width - 1) as usize;
        let y = ((v * self.height as f32) as u32).min(self.height - 1) as usize;
        let idx = (y * self.width as usize + x) * 4;
        [
            f32::from(self.rgba[idx]) / 255.0,
            f32::from(self.rgba[idx + 1]) / 255.0,
            f32::from(self.rgba[idx + 2]) / 255.0,
            f32::from(self.rgba[idx + 3]) / 255.0,
        ]
    }
}

/// Canonical string key for a domain [`Element`] used in [`FacePaintKey`].
pub fn element_paint_key(el: crate::domain::element::Element) -> String {
    match el {
        crate::domain::element::Element::Wall(id) => format!("wall:{id}"),
        crate::domain::element::Element::Room(id) => format!("room:{id}"),
        crate::domain::element::Element::Opening(id) => format!("opening:{id}"),
        crate::domain::element::Element::Fixture(id) => format!("fixture:{id}"),
        crate::domain::element::Element::Terrain(id) => format!("terrain:{id}"),
        crate::domain::element::Element::Drawing(id) => format!("drawing:{id}"),
        crate::domain::element::Element::Run(id) => format!("run:{id}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_textures_produce_distinct_metric_patterns() {
        let base = [0.74, 0.37, 0.25, 1.0];
        let brick_center = sample_procedural_texture(TextureKind::Brick, 0.08, 0.04, base, 0.40);
        let brick_mortar = sample_procedural_texture(TextureKind::Brick, 0.195, 0.04, base, 0.40);
        assert_ne!(brick_center, brick_mortar);

        let tile_body = sample_procedural_texture(TextureKind::FloorTile, 0.30, 0.30, base, 0.60);
        let tile_grout = sample_procedural_texture(TextureKind::FloorTile, 0.59, 0.30, base, 0.60);
        assert!(tile_grout[0] < tile_body[0]);
    }

    #[test]
    fn custom_png_texture_round_trips_and_samples_in_metres() {
        let mut img = image::RgbaImage::new(4, 4);
        for p in img.pixels_mut() {
            *p = image::Rgba([200, 100, 50, 255]);
        }
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let spec = MaterialPaintSpec::from_image_bytes("Custom".to_owned(), png.get_ref(), 0.50)
            .expect("valid png");
        let decoded = DecodedTexture::from_spec(&spec).expect("decodes");
        let c = decoded.sample(0.25, 0.25);
        assert!((c[0] - 200.0 / 255.0).abs() < 0.01);
        assert!((c[1] - 100.0 / 255.0).abs() < 0.01);
    }
}
