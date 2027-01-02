//! Editing the document's graph, from a widget's request to undoable history: the intents every
//! surface raises ([`graph_intent`]), the gate that validates them, the reversible steps they
//! land as ([`step`]), and the packed history those steps are stored in ([`undo_history`]).

pub(crate) mod bring_in;
pub(crate) mod collapse;
pub(crate) mod compound_intent;
pub(crate) mod const_target;
pub(crate) mod document_queue;
pub(crate) mod document_request;
pub(crate) mod error;
pub(crate) mod expose_port;
pub(crate) mod fragment;
pub(crate) mod gesture_id;
pub(crate) mod graph_intent;
pub(crate) mod image_loader;
pub(crate) mod keeps_boundary;
pub(crate) mod landing;
pub(crate) mod make_unique;
pub(crate) mod plan;
pub(crate) mod port_edit;
pub(crate) mod preview_spawn;
pub(crate) mod replace_plan;
pub(crate) mod repoint;
pub(crate) mod step;
pub(crate) mod step_facts;
pub(crate) mod stretch_home;
pub(crate) mod undo_history;
mod unwired;
mod validate;
