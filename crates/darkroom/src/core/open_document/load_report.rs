//! [`LoadReport`]: what a load changed to make a decoded document consistent with itself and
//! the library.

use std::fmt;
use std::fmt::{Display, Formatter};

use common::ErrorChain;
use scenarium::UnknownType;

use crate::core::document::reconciled::{ForeignPath, Reconciled};
use crate::core::document_file::resources::RefusedEntry;
use crate::core::status_log::{StatusFamily, StatusLog};

/// What a load repaired and kept, and what of its archive it could not unpack.
#[derive(Debug, Default)]
pub(crate) struct LoadReport {
    pub(crate) reconciled: Reconciled,
    /// Each archive resource the document names that was not unpacked; its paths
    /// name the place it would have.
    pub(crate) refused_entries: Vec<RefusedEntry>,
}

impl LoadReport {
    pub(crate) const fn is_empty(&self) -> bool {
        self.reconciled.is_empty() && self.refused_entries.is_empty()
    }

    /// Log each change and each foreign path, and put one status line saying how many there
    /// were. The next save clears it, as a save accepts the changes.
    pub(crate) fn report(&self, status: &mut StatusLog) {
        if self.is_empty() {
            return;
        }
        let Reconciled {
            repairs,
            foreign_paths,
            unknown_types,
        } = &self.reconciled;
        for repair in repairs {
            tracing::warn!(target: "darkroom::load", "{repair}");
        }
        for ForeignPath { holder, path } in foreign_paths {
            tracing::warn!(
                target: "darkroom::load",
                "{holder} names {path:?}, a path this system cannot read as written, kept as it is"
            );
        }
        for UnknownType { data_type, ports } in unknown_types {
            tracing::warn!(
                target: "darkroom::load",
                "{data_type:?} is no type this build registers, kept as it is on {ports:?}"
            );
        }
        for refused in &self.refused_entries {
            tracing::warn!(target: "darkroom::load", "{}", ErrorChain::new(refused));
        }
        status.warn(StatusFamily::Document, self.to_string());
    }
}

/// The status line of a load with something to report: how many changes it made, unreadable
/// paths it kept, and unregistered types it names.
impl Display for LoadReport {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let Reconciled {
            repairs,
            foreign_paths,
            unknown_types,
        } = &self.reconciled;
        let ghosts = repairs.iter().filter(|repair| repair.ghosts()).count();
        let parts = [
            (
                repairs.len() - ghosts,
                "the load made ",
                " repair(s) to the document; save to keep them",
            ),
            (
                ghosts,
                "the load kept ",
                " node(s), wire(s) or value(s) as ghosts",
            ),
            (
                foreign_paths.len(),
                "the document names ",
                " path(s) this system cannot read as written",
            ),
            (
                unknown_types.len(),
                "the document names ",
                " type(s) this build does not register",
            ),
            (
                self.refused_entries.iter().map(RefusedEntry::count).sum(),
                "the archive holds ",
                " resource(s) that were not unpacked",
            ),
        ];
        let mut separator = "";
        for (count, before, after) in parts {
            if count > 0 {
                write!(f, "{separator}{before}{count}{after}")?;
                separator = "; ";
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use scenarium::{
        CompoundId, CustomTypeId, DataType, DetachReason, GraphId, InterfacePort, NodeAddr, NodeId,
        PortId, PortList, Repair, UnknownType,
    };

    use crate::core::document::path_holder::PathHolder;
    use crate::core::document::reconciled::{DocumentRepair, ForeignPath, Reconciled};
    use crate::core::document_file::resources::RefusedEntry;
    use crate::core::open_document::load_report::LoadReport;

    #[test]
    fn the_status_line_names_each_kind() {
        let repairs = vec![DocumentRepair::ActiveReset {
            graph: GraphId::Main,
        }];
        let foreign_paths: Vec<ForeignPath> = ["/a", "/b"]
            .map(|path| ForeignPath {
                holder: PathHolder::Input(NodeAddr::new(GraphId::Main, NodeId::unique())),
                path: path.to_string(),
            })
            .into();
        let unknown_types = vec![UnknownType {
            data_type: DataType::Custom(CustomTypeId::from_u128(1)),
            ports: vec![InterfacePort {
                compound: CompoundId::from_u128(1),
                list: PortList::Inputs,
                port: PortId::new(1),
            }],
        }];
        assert!(LoadReport::default().is_empty());
        let refused = LoadReport {
            refused_entries: vec![
                RefusedEntry::Missing {
                    name: "a".to_owned(),
                },
                RefusedEntry::NoSpace {
                    path: "/b".into(),
                    count: 2,
                    size: 10,
                    free: 9,
                },
            ],
            ..LoadReport::default()
        };
        assert!(!refused.is_empty());
        assert_eq!(
            refused.to_string(),
            "the archive holds 3 resource(s) that were not unpacked"
        );
        let report = |repairs: &[DocumentRepair], paths: &[ForeignPath], types: &[UnknownType]| {
            let report = LoadReport {
                reconciled: Reconciled {
                    repairs: repairs.to_vec(),
                    foreign_paths: paths.to_vec(),
                    unknown_types: types.to_vec(),
                },
                refused_entries: Vec::new(),
            };
            assert!(!report.is_empty());
            report.to_string()
        };
        assert_eq!(
            report(&repairs, &[], &[]),
            "the load made 1 repair(s) to the document; save to keep them"
        );
        assert_eq!(
            report(&[], &foreign_paths, &[]),
            "the document names 2 path(s) this system cannot read as written"
        );
        assert_eq!(
            report(&[], &[], &unknown_types),
            "the document names 1 type(s) this build does not register"
        );
        let ghost = DocumentRepair::Graph {
            graph: GraphId::Main,
            repair: Repair::GhostedNode {
                node_id: NodeId::unique(),
                reason: DetachReason::TooLarge,
            },
        };
        assert_eq!(
            report(&[ghost.clone(), ghost], &[], &[]),
            "the load kept 2 node(s), wire(s) or value(s) as ghosts"
        );
        assert_eq!(
            report(&repairs, &foreign_paths, &unknown_types),
            "the load made 1 repair(s) to the document; save to keep them; the document names 2 \
             path(s) this system cannot read as written; the document names 1 type(s) this build \
             does not register"
        );
    }
}
