use super::*;
use common::Libm;

#[test]
fn match_triangles_too_few_points() {
    let two = vec![DVec2::new(0.0, 0.0), DVec2::new(1.0, 0.0)];
    let three = vec![
        DVec2::new(0.0, 0.0),
        DVec2::new(1.0, 0.0),
        DVec2::new(0.0, 1.0),
    ];

    assert!(match_points(&two, &three, &TriangleConfig::default()).is_empty());
    assert!(match_points(&three, &two, &TriangleConfig::default()).is_empty());
    assert!(match_points(&two, &two, &TriangleConfig::default()).is_empty());
}

#[test]
fn match_triangles_empty_inputs() {
    let empty: Vec<DVec2> = vec![];
    let three = vec![
        DVec2::new(0.0, 0.0),
        DVec2::new(1.0, 0.0),
        DVec2::new(0.0, 1.0),
    ];
    assert!(match_points(&empty, &three, &TriangleConfig::default()).is_empty());
    assert!(match_points(&three, &empty, &TriangleConfig::default()).is_empty());
}

/// Each star finds its own among the target's, whatever moved the field and however its stars are
/// ordered. `IRREGULAR`'s triangles are alike to none but themselves, so a star draws one vote a
/// triangle it is a vertex of, `C(4, 2)` = 6 of five stars and `C(3, 2)` = 3 of four, and none for
/// another star: every pair matches at that many votes and none at one more.
#[test]
fn each_star_finds_its_own() {
    let moved =
        |to: fn(DVec2) -> DVec2| -> Vec<DVec2> { IRREGULAR.iter().rev().map(|&p| to(p)).collect() };
    let reversed = moved(|p| p);
    let mut with_strays = reversed.clone();
    with_strays.extend(
        [
            (300.0, 300.0),
            (450.0, 150.0),
            (225.0, 375.0),
            (600.0, 600.0),
        ]
        .map(|(x, y)| DVec2::new(x, y)),
    );
    let five: &[(usize, usize)] = &[(0, 4), (1, 3), (2, 2), (3, 1), (4, 0)];
    let without_the_first: &[(usize, usize)] = &[(1, 0), (2, 1), (3, 2), (4, 3)];
    for (reference, target, pairs, votes, why) in [
        (&IRREGULAR[..], reversed.clone(), five, 6, "reversed"),
        (
            &IRREGULAR,
            moved(|p| p + DVec2::new(100.0, 50.0)),
            five,
            6,
            "shifted",
        ),
        (&IRREGULAR, moved(|p| 2.0 * p), five, 6, "scaled"),
        (
            &IRREGULAR,
            moved(|p| DVec2::new(-p.y, p.x)),
            five,
            6,
            "turned",
        ),
        (
            &IRREGULAR,
            moved(|p| DVec2::new(100.0 - 2.0 * p.y, 50.0 + 2.0 * p.x)),
            five,
            6,
            "all three",
        ),
        (
            &IRREGULAR,
            IRREGULAR[1..].to_vec(),
            without_the_first,
            3,
            "a star the target misses",
        ),
        (
            &IRREGULAR[..4],
            reversed,
            &five[..4],
            3,
            "a star the reference misses",
        ),
        (&IRREGULAR, with_strays, five, 6, "strays in the target"),
    ] {
        let at = |min_votes| {
            let config = TriangleConfig {
                min_votes,
                ..Default::default()
            };
            match_points(reference, &target, &config)
        };
        let expected: Vec<PointMatch> = pairs
            .iter()
            .map(|&(reference, target)| PointMatch {
                idxs: MatchIdxs { reference, target },
                confidence: 1.0,
            })
            .collect();
        assert_eq!(at(votes), expected, "{why}");
        assert_eq!(at(votes + 1), [], "{why}");
    }
}

/// A mirror image flips every triangle's orientation: `IRREGULAR` against its mirror, no triangle
/// pair agrees and nothing matches.
#[test]
fn a_mirror_image_matches_nothing() {
    let mirrored = IRREGULAR.map(|p| DVec2::new(-p.x, p.y));
    let matches = match_points(&IRREGULAR, &mirrored, &TriangleConfig::default());
    assert!(matches.is_empty());
}

/// The ratio tolerance decides whether two triangles agree. The 3-4-5 triangle has ratios
/// (0.6, 0.8); a triangle of sides 3, 4.05 and 5 has (0.6, 0.81). Its third vertex sits where
/// circles of radius 3 about one end of the 5-side and 4.05 about the other meet:
/// `x = (25 + 9 − 4.05²)/10`, `y = −√(9 − x²)`, below the 5-side so the triangle turns as the
/// reference does. A tolerance of 0.005 refuses the pair and nothing matches; 0.02 accepts it and
/// its three vertices match, a vote each.
#[test]
fn the_ratio_tolerance_decides_whether_triangles_agree() {
    let x = (25.0 + 9.0 - 4.05 * 4.05) / 10.0;
    let stretched = [
        DVec2::ZERO,
        DVec2::new(x, -(9.0 - x * x).sqrt()),
        DVec2::new(5.0, 0.0),
    ];
    let reference = [DVec2::ZERO, DVec2::new(0.0, 3.0), DVec2::new(4.0, 0.0)];
    for (ratio_tolerance, matched) in [(0.005, 0), (0.02, 3)] {
        let config = TriangleConfig {
            ratio_tolerance,
            min_votes: 1,
        };
        let matches = match_points(&reference, &stretched, &config);
        assert_eq!(matches.len(), matched, "tolerance {ratio_tolerance}");
    }
}

/// `min_votes` is the evidence a pair needs. Four of `IRREGULAR`'s points against themselves form
/// all four triangles, each point a vertex of three: every point draws exactly three votes, so all
/// four match at `min_votes` 3 and none at 4.
#[test]
fn min_votes_is_the_evidence_a_pair_needs() {
    let four = &IRREGULAR[..4];
    for (min_votes, matched) in [(3, 4), (4, 0)] {
        let config = TriangleConfig {
            min_votes,
            ..Default::default()
        };
        let matches = match_points(four, four, &config);
        assert_eq!(matches.len(), matched, "min_votes {min_votes}");
        assert!(matches.iter().all(|m| m.idxs.reference == m.idxs.target));
    }
}

#[test]
fn match_sparse_field_10_stars() {
    // 10 stars in a grid-like pattern with one off-grid point for asymmetry
    let ref_poss = vec![
        DVec2::new(0.0, 0.0),
        DVec2::new(50.0, 0.0),
        DVec2::new(100.0, 0.0),
        DVec2::new(0.0, 50.0),
        DVec2::new(50.0, 50.0),
        DVec2::new(100.0, 50.0),
        DVec2::new(0.0, 100.0),
        DVec2::new(50.0, 100.0),
        DVec2::new(100.0, 100.0),
        DVec2::new(50.0, 25.0), // Breaks grid symmetry
    ];

    let offset = DVec2::new(10.0, 20.0);
    let target_poss: Vec<DVec2> = ref_poss.iter().map(|p| *p + offset).collect();

    let config = TriangleConfig {
        min_votes: 2,
        ..Default::default()
    };

    let matches = match_points(&ref_poss, &target_poss, &config);

    assert_eq!(matches.len(), 10);
    for m in &matches {
        assert_eq!(m.idxs.reference, m.idxs.target);
    }
}

#[test]
fn match_with_subpixel_noise() {
    // 25 irregular positions with +-0.3 pixel noise
    let ref_poss: Vec<DVec2> = (0..25)
        .map(|i| {
            let base_x = f64::from(i % 5) * 80.0 + 100.0;
            let base_y = f64::from(i / 5) * 80.0 + 100.0;
            let jitter_x = (f64::from(i * 13 + 7) * 0.37).libm_sin() * 15.0;
            let jitter_y = (f64::from(i * 17 + 3) * 0.53).libm_cos() * 15.0;
            DVec2::new(base_x + jitter_x, base_y + jitter_y)
        })
        .collect();

    let target_poss: Vec<DVec2> = ref_poss
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let noise_x = ((i * 7 + 3) as f64 * 0.73).libm_sin() * 0.3;
            let noise_y = ((i * 11 + 5) as f64 * 0.91).libm_cos() * 0.3;
            DVec2::new(p.x + noise_x, p.y + noise_y)
        })
        .collect();

    let config = TriangleConfig::default();
    let matches = match_points(&ref_poss, &target_poss, &config);

    // The noise moves the ratios of the wider triangles by less than the 0.005 tolerance, and each
    // star is a vertex of enough of them.
    let own: Vec<MatchIdxs> = (0..25)
        .map(|idx| MatchIdxs {
            reference: idx,
            target: idx,
        })
        .collect();
    let mut found: Vec<MatchIdxs> = matches.iter().map(|m| m.idxs).collect();
    found.sort_unstable_by_key(|idxs| idxs.reference);
    assert_eq!(found, own);
}
