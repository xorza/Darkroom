//! [`RunMode`]: when a run starts unasked.

use serde::{Deserialize, Serialize};

/// When a run starts unasked: an editor setting, not a document's, so it follows a person across
/// documents.
///
/// - **In On Change an open runs the previews**, as Houdini cooks the display node of a file it
///   loads ([cooking](https://www.sidefx.com/docs/houdini/basics/cooking.html)).
/// - **On Change starts.** A change shows by itself, as Houdini's Auto Update, Dynamo's
///   Automatic ([interface](https://primer2.dynamobim.org/3_user_interface)) and Blender's
///   compositor run; a scrub runs on release, as Houdini's On Mouse Up does. Refused: Manual as
///   the start, ComfyUI's and PixInsight's; the mode in the document, Dynamo's.
/// - **A change runs the previews' cones alone.** A sink that is not a preview, a Save Image,
///   runs on Run alone, so moving a field writes no file. Refused: every sink, as Run does.
/// - **A change replaces only the run an earlier change started.** Run, Run to Selected Node and a
///   fired event go on to their end, as nothing would start them again. Refused: stopping whatever
///   runs, by which moving a field during a Run left its Save Image unwritten.
/// - **In On Change an edit reaches a running event loop, with or without a preview.** What fires
///   next uses what the canvas shows, as TouchDesigner cooks a node with the changed parameter when
///   its data is next asked for ([Cook](https://derivative.ca/UserGuide/Cook)). In Manual the loop
///   keeps its program until a run, as Node-RED restarts nodes on a deploy ([N.
///   O'Leary](https://discourse.nodered.org/t/does-deploy-stops-currently-running-flows/26157)).
///   Refused: a loop that keeps its program in On Change while the previews move, which needs two
///   installed programs; an install at each edit whatever runs, which compiles for nobody and
///   prunes the store at an open.
/// - **Only the previews the change reaches run.** A preview whose inputs fold to the digest it
///   last showed pulls nothing upstream, as TouchDesigner cooks a requested node only for a
///   reason ([cook](https://derivative.ca/UserGuide/Cook)). Refused: darkroom working out what
///   an edit reaches, a second record of change beside scenarium's digests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RunMode {
    Manual,
    /// An edit that changes what a run reads starts a run of the previews' cones.
    #[default]
    OnChange,
}

impl RunMode {
    pub(crate) const fn toggled(self) -> Self {
        match self {
            Self::Manual => Self::OnChange,
            Self::OnChange => Self::Manual,
        }
    }
}
