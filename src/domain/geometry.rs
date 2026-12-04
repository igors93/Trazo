//! Geometry used by the project model and the editor.

pub use trazo_geometry::{
    EPSILON, POINT_TOLERANCE, Point, cdt, distance_to_segment, interior_box, line_intersection,
    nearest_point_on_segment, polygon_area, polygon_centroid, polygon_contains_point,
    polygon_is_simple, polygon_perimeter, round_to_resolution, simplify_polygon,
    triangulate_polygon,
};

pub const GRID_METERS: f64 = 0.25;
pub const WALL_THICKNESS_METERS: f64 = 0.12;

/// Wall ends closer than this are joined (a centimetre).
pub const JOIN_TOLERANCE: f64 = 0.01;

pub fn format_meters(value: f64) -> String {
    format!("{value:.2} m").replace('.', ",")
}
