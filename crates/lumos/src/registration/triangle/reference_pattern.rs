//! [`ReferencePattern`]: a reference catalog's brightest stars and the triangles they form.

use crate::registration::kd_tree::KdTree;
use crate::registration::triangle::matching;
use crate::registration::triangle::reference_triangles::ReferenceTriangles;
use crate::registration::triangle::triangle_config::TriangleConfig;
use crate::registration::triangle::voting::{PointMatch, Votes};

/// A reference catalog's brightest stars and the triangles they form, made once for every target
/// matched to them.
#[derive(Debug)]
pub(crate) struct ReferencePattern {
    stars: KdTree,
    /// `None` when no three stars form a triangle.
    triangles: Option<ReferenceTriangles>,
}

impl ReferencePattern {
    /// The triangles of `stars` at least `noise_scale` high over their longest side.
    pub(crate) fn new(stars: KdTree, noise_scale: f64) -> Self {
        Self {
            triangles: ReferenceTriangles::new(matching::form_triangles_kdtree(
                &stars,
                noise_scale,
            )),
            stars,
        }
    }

    pub(crate) const fn stars(&self) -> &KdTree {
        &self.stars
    }

    /// The reference stars and `target`'s matched by triangle pattern, with each match's
    /// confidence. Only the target's triangles at least `noise_scale` high over their longest side
    /// take part.
    pub(crate) fn matches(
        &self,
        target: &KdTree,
        noise_scale: f64,
        config: &TriangleConfig,
    ) -> Vec<PointMatch> {
        let Some(triangles) = &self.triangles else {
            return Vec::new();
        };
        triangles
            .vote(
                &matching::form_triangles_kdtree(target, noise_scale),
                config,
                Votes::new(self.stars.len(), target.len()),
            )
            .resolve(config.min_votes)
    }
}
