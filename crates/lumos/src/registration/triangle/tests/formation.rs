use super::*;

#[test]
fn form_triangles_from_neighbors_single_triangle() {
    let points = vec![
        DVec2::new(0.0, 0.0),
        DVec2::new(1.0, 0.0),
        DVec2::new(0.5, 0.866),
    ];
    let tree = KdTree::build(points).unwrap();

    let triangles = form_triangles_from_neighbors(&tree, 3);
    assert_eq!(triangles.len(), 1);
    assert_eq!(triangles[0], [0, 1, 2]);
}

#[test]
fn form_triangles_from_neighbors_square() {
    let points = vec![
        DVec2::new(0.0, 0.0),
        DVec2::new(1.0, 0.0),
        DVec2::new(1.0, 1.0),
        DVec2::new(0.0, 1.0),
    ];
    let tree = KdTree::build(points).unwrap();

    let triangles = form_triangles_from_neighbors(&tree, 3);

    assert_eq!(triangles.len(), 4);

    for tri in &triangles {
        assert!(tri[0] < tri[1] && tri[1] < tri[2]);
        assert!(tri[2] < 4);
    }
}

#[test]
fn form_triangles_from_neighbors_too_few_points() {
    let points = vec![DVec2::new(0.0, 0.0), DVec2::new(1.0, 0.0)];
    let tree = KdTree::build(points).unwrap();
    let triangles = form_triangles_from_neighbors(&tree, 3);
    assert!(triangles.is_empty());
}

/// With `k` = 1 each point has one neighbour, and a triangle needs two: none form.
#[test]
fn form_triangles_from_neighbors_k1_insufficient() {
    let points = vec![
        DVec2::new(0.0, 0.0),
        DVec2::new(100.0, 0.0),
        DVec2::new(200.0, 0.0),
        DVec2::new(0.0, 100.0),
        DVec2::new(100.0, 100.0),
    ];
    let triangles = form_triangles_from_neighbors(&tree(&points), 1);
    assert!(triangles.is_empty(), "{triangles:?}");
}

/// With every point a neighbour of every other, the triangles are all `C(n, 3)` of them, each once:
/// `C(6, 3)` = 20 distinct sorted index triples.
#[test]
fn form_triangles_full_k_equals_brute_force() {
    let points = vec![
        DVec2::new(0.0, 0.0),
        DVec2::new(1.0, 0.0),
        DVec2::new(2.0, 0.0),
        DVec2::new(0.0, 1.0),
        DVec2::new(1.0, 1.0),
        DVec2::new(2.0, 1.0),
    ];

    let n = points.len();
    let brute_force_count = 20;

    let triangles = form_triangles_from_neighbors(&tree(&points), n - 1);
    assert_eq!(triangles.len(), brute_force_count);
    let mut distinct = triangles.clone();
    distinct.dedup();
    assert_eq!(distinct, triangles);
    assert!(
        triangles
            .iter()
            .all(|t| t[0] < t[1] && t[1] < t[2] && t[2] < n)
    );
}

#[test]
fn form_triangles_kdtree_empty() {
    let poss: Vec<DVec2> = vec![];
    let triangles = triangles_of(&poss);
    assert!(triangles.is_empty());
}

#[test]
fn form_triangles_kdtree_too_few() {
    let poss = vec![DVec2::new(0.0, 0.0), DVec2::new(1.0, 1.0)];
    let triangles = triangles_of(&poss);
    assert!(triangles.is_empty());
}

#[test]
fn form_triangles_kdtree_single_triangle() {
    let triangles = triangles_of(&THREE_FOUR_FIVE);
    assert_eq!(triangles.len(), 1);
    assert_eq!(triangles[0].ratios, DVec2::new(0.6, 0.8));
}

#[test]
fn form_triangles_kdtree_all_collinear() {
    let poss = vec![
        DVec2::new(0.0, 0.0),
        DVec2::new(1.0, 0.0),
        DVec2::new(2.0, 0.0),
        DVec2::new(3.0, 0.0),
    ];
    let triangles = triangles_of(&poss);
    assert!(triangles.is_empty());
}

/// A square and its centre have ten triples, two of them the diagonals: eight triangles, each half
/// or a quarter of the square, right and isosceles, of ratios `1/√2` both.
#[test]
fn a_square_and_its_centre_form_eight_right_triangles() {
    let triangles = triangles_of(&SQUARE_AND_CENTRE);
    assert_eq!(triangles.len(), 8);
    for triangle in &triangles {
        for ratio in triangle.ratios.to_array() {
            let off = (ratio - std::f64::consts::FRAC_1_SQRT_2).abs();
            assert!(off <= 4.0 * f64::EPSILON / 2.0, "{triangle:?}");
        }
    }
}
