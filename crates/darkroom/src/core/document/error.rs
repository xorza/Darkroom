//! What makes a document or a route not valid.

use scenarium::{GraphId, GraphValidationError};

use crate::core::document::path_holder::PathHolder;
use crate::core::document::reconciled::DocumentRepair;
use crate::core::document::tie::TieId;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum RouteError {
    #[error("a route names at least one tie")]
    Empty,
    #[error("a route names {tie:?} twice")]
    RepeatedTie { tie: TieId },
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum DocumentValidationError {
    #[error("graph {graph:?}")]
    Graph {
        graph: GraphId,
        #[source]
        source: GraphValidationError,
    },
    /// What a load of it would change of the views, the sides and the panes.
    #[error("it is not what a load makes of it: {repairs:?}")]
    Unrepaired { repairs: Vec<DocumentRepair> },
    #[error("{holder} holds the relative path {path:?}, which memory holds resolved")]
    RelativePath { holder: PathHolder, path: String },
}
