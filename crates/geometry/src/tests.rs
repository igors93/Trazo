use super::{segment::segments_cross, *};

#[test]
fn double_precision_keeps_fractions_of_a_millimetre() {
    // 2 km from the origin a tenth of a millimetre still shows.
    let far = Point::new(2000.0001, 0.0);
    assert!((far.x - 2000.0).abs() > 5e-5);
    assert_eq!(
        Point::new(4.1200004, -0.0000001).rounded(),
        Point::new(4.12, 0.0)
    );
    assert!(Point::new(1.0, 1.0).near(Point::new(1.0004, 1.0), POINT_TOLERANCE));
}

#[test]
fn lines_cross_where_expected_and_parallels_never() {
    assert!(segments_cross(
        Point::new(0.0, 0.0),
        Point::new(4.0, 0.0),
        Point::new(1.0, -1.0),
        Point::new(1.0, 1.0),
    ));
    // Sharing an end is not crossing.
    assert!(!segments_cross(
        Point::new(0.0, 0.0),
        Point::new(4.0, 0.0),
        Point::new(4.0, 0.0),
        Point::new(4.0, 3.0),
    ));
    let (beyond, t, _) = line_intersection(
        Point::new(0.0, 0.0),
        Point::new(4.0, 0.0),
        Point::new(5.0, -1.0),
        Point::new(5.0, 1.0),
    )
    .unwrap();
    assert!(beyond.near(Point::new(5.0, 0.0), 1e-12) && (t - 1.25).abs() < 1e-12);
    assert!(
        line_intersection(
            Point::new(0.0, 0.0),
            Point::new(1.0, 0.0),
            Point::new(0.0, 1.0),
            Point::new(1.0, 1.0),
        )
        .is_none()
    );

    let gap = distance_to_segment(
        Point::new(2.0, 3.0),
        Point::new(0.0, 0.0),
        Point::new(4.0, 0.0),
    );
    assert!((gap - 3.0).abs() < 1e-12);
}

#[test]
fn projection_stays_on_segment() {
    let (point, t) = nearest_point_on_segment(
        Point::new(5.0, 3.0),
        Point::new(0.0, 0.0),
        Point::new(4.0, 0.0),
    );
    assert_eq!(point, Point::new(4.0, 0.0));
    assert_eq!(t, 1.0);
}

#[test]
fn polygon_area_and_point_in_polygon() {
    let poly = vec![
        Point::new(0.0, 0.0),
        Point::new(4.0, 0.0),
        Point::new(4.0, 3.0),
        Point::new(0.0, 3.0),
    ];
    assert_eq!(polygon_area(&poly), 12.0);
    assert_eq!(polygon_centroid(&poly), Point::new(2.0, 1.5));
    assert!(polygon_contains_point(&poly, Point::new(2.0, 1.5)));
    assert!(!polygon_contains_point(&poly, Point::new(5.0, 1.5)));

    let tris = triangulate_polygon(&poly);
    assert_eq!(tris.len(), 2);
}

#[test]
fn triangulate_concave_quad_and_complex_polygons() {
    // Concave quad (dart)
    let dart = vec![
        Point::new(0.0, 0.0),
        Point::new(4.0, 0.0),
        Point::new(2.0, 1.0),
        Point::new(4.0, 2.0),
    ];
    let tris = triangulate_polygon(&dart);
    assert_eq!(tris.len(), 2);
    let area: f64 = tris
        .iter()
        .map(|t| {
            ((t[1].x - t[0].x) * (t[2].y - t[0].y) - (t[1].y - t[0].y) * (t[2].x - t[0].x)).abs()
                / 2.0
        })
        .sum();
    assert!((area - polygon_area(&dart)).abs() < 1e-3);

    // L-shaped concave 6-vertex polygon
    let l_shape = vec![
        Point::new(0.0, 0.0),
        Point::new(4.0, 0.0),
        Point::new(4.0, 2.0),
        Point::new(2.0, 2.0),
        Point::new(2.0, 4.0),
        Point::new(0.0, 4.0),
    ];
    let l_tris = triangulate_polygon(&l_shape);
    assert_eq!(l_tris.len(), 4);
    let l_area: f64 = l_tris
        .iter()
        .map(|t| {
            ((t[1].x - t[0].x) * (t[2].y - t[0].y) - (t[1].y - t[0].y) * (t[2].x - t[0].x)).abs()
                / 2.0
        })
        .sum();
    assert!((l_area - 12.0).abs() < 1e-3);

    // Degenerate collinear polygon (area ≈ 0)
    let degen = vec![
        Point::new(0.0, 0.0),
        Point::new(1.0, 0.0),
        Point::new(2.0, 0.0),
    ];
    assert!(triangulate_polygon(&degen).is_empty());

    // Self-intersecting polygon (hourglass/bowtie)
    let bowtie = vec![
        Point::new(0.0, 0.0),
        Point::new(4.0, 4.0),
        Point::new(4.0, 0.0),
        Point::new(0.0, 4.0),
    ];
    assert!(triangulate_polygon(&bowtie).is_empty());
}
