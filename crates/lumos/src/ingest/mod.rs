//! The ingest stage: how each entry point reads its frames, checks them and measures them.

pub(crate) mod error;
pub(crate) mod file_set;
pub(crate) mod frame_check;
pub(crate) mod frame_intake;
pub(crate) mod ingest_config;
pub(crate) mod ingest_run;
pub(crate) mod parked_image;
pub(crate) mod set_facts;
