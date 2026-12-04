//! Points, segments and polygons in metres, computed in double precision.

pub mod cdt;
mod point;
mod polygon;
mod segment;
mod triangulation;

pub use point::{EPSILON, POINT_TOLERANCE, Point, round_to_resolution};
pub use polygon::{
    interior_box, polygon_area, polygon_centroid, polygon_contains_point, polygon_is_simple,
    polygon_perimeter, simplify_polygon,
};
pub use segment::{distance_to_segment, line_intersection, nearest_point_on_segment};
pub use triangulation::triangulate_polygon;

#[cfg(test)]
mod property_tests;
#[cfg(test)]
mod tests;
