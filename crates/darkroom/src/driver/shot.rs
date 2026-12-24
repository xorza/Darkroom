//! [`Shot`]: a picture of the window as a user's capture gives it, sized for an agent to read,
//! with a legend of where each node and port is in it.

use std::path::PathBuf;

use glam::UVec2;
use palantir::{AgentWindow, Found, Image, LocateError, PlayError, Rect, Screenshot, Ui};
use serde::Serialize;

use crate::core::document::tab_ref::TabRef;
use crate::driver::error::DriverError;
use crate::driver::locator::{self, EditorTarget, Locator};
use crate::driver::shot_files::ShotFiles;
use crate::driver::state;
use crate::gui::app::App;
use crate::gui::main_window::MainWindow;
use crate::gui::main_window::dock_panes;
use crate::gui::pane::graph_ui::wid;
use crate::gui::port_ref::PortRef;
use std::num::NonZeroU32;

/// The characters of a region's name a shot's file name keeps: with its number and kind, well
/// under the 255 bytes a file name may take.
const SLUG_NAME_CUT: usize = 64;

/// The space a node's shot leaves around its body, in logical pixels, so its wires' ends and
/// its shadow show.
pub const NODE_MARGIN: f32 = 24.0;

/// What a shot covers.
#[derive(Clone, Debug, PartialEq)]
pub enum Region {
    Window,
    /// The pane whose visible tab has this name, with its tab strip.
    Pane(String),
    /// A node's body, by its name or its id, and [`NODE_MARGIN`] around it.
    Node(String),
    /// A rect of the graph canvas, in the canvas's own coordinates, where nodes are placed.
    World(Rect),
}

/// A picture of the window.
#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    pub png: Vec<u8>,
    /// Where the PNG is, in the session directory.
    pub path: PathBuf,
    pub size: UVec2,
    pub legend: Vec<LegendNode>,
}

/// Where one node shows in a [`Shot`], a ghost node with no ports.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LegendNode {
    /// The graph whose pane shows it, `main` or the compound's name; a locator reaches the nodes of
    /// the active one.
    pub graph: String,
    pub name: String,
    /// The visible part of its body, `[x, y, w, h]` in the picture's pixels.
    pub rect: [f32; 4],
    pub inputs: Vec<LegendPort>,
    pub outputs: Vec<LegendPort>,
}

/// Where one visible port circle shows in a [`Shot`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LegendPort {
    pub name: String,
    pub rect: [f32; 4],
}

impl Region {
    /// The logical rect to ask a screenshot of, `None` for the whole window.
    pub(crate) fn rect(&self, app: &App, ui: &Ui) -> Result<Option<Rect>, DriverError> {
        match self {
            Self::Window => Ok(None),
            Self::Pane(name) => pane(app, ui, name).map(Some),
            Self::Node(node) => Ok(Some(
                Locator::app(EditorTarget::NodeFrame(node.clone()))
                    .find(app, ui)?
                    .rect
                    .inflated(NODE_MARGIN),
            )),
            Self::World(world) => {
                // On or off the canvas: the picture is what of the rect shows.
                let point = |at| {
                    locator::canvas_point(app, ui, at)
                        .map(|point| point.at)
                        .ok_or_else(|| LocateError::OffScreen {
                            locator: format!("{self:?}"),
                        })
                };
                let min = point(world.min)?;
                let max = point(world.max())?;
                // Not `from_min_max`: a rect of negative size is a caller's empty region.
                let size = max - min;
                // A finite rect of the canvas can overflow under the camera.
                if !min.is_finite() || !size.is_finite() {
                    return Err(DriverError::EmptyRegion {
                        region: format!("{self:?}"),
                    });
                }
                Ok(Some(Rect::new(min.x, min.y, size.x, size.y)))
            }
        }
    }

    /// The name a shot of this region is written under: lowercase letters, digits and dashes, a
    /// name cut at [`SLUG_NAME_CUT`] characters so the file name fits every file system.
    pub(crate) fn slug(&self) -> String {
        let named = |kind: &str, name: &str| {
            let mut slug = format!("{kind}-");
            slug.extend(name.chars().take(SLUG_NAME_CUT).map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            }));
            slug
        };
        match self {
            Self::Window => "window".to_string(),
            Self::Pane(name) => named("pane", name),
            Self::Node(name) => named("node", name),
            Self::World(_) => "world".to_string(),
        }
    }
}

/// The pane rect of the one group whose visible tab is named `name`.
fn pane(app: &App, ui: &Ui, name: &str) -> Result<Rect, DriverError> {
    let document = app.open_document().document();
    let layout = &document.layout;
    let locator = format!("{:?}", Region::Pane(name.to_string()));
    let label = |tab: TabRef| dock_panes::tab_label(document, app.library(), tab);
    let groups: Vec<_> = layout
        .groups()
        .filter(|group| label(group.active_tab()).to_string() == name)
        .collect();
    let group = match groups.as_slice() {
        [one] => one,
        [] => {
            return Err(LocateError::NotFound {
                locator,
                nearest: layout
                    .active_tabs()
                    .map(|tab| label(tab).to_string())
                    .collect(),
            }
            .into());
        }
        _ => {
            return Err(LocateError::Ambiguous {
                locator,
                matches: groups
                    .iter()
                    .filter_map(|group| {
                        ui.response_for(group.id().pane_id(MainWindow::dock_wid()))
                            .rect
                            .map(Found::center_of)
                    })
                    .collect(),
            }
            .into());
        }
    };
    ui.response_for(group.id().pane_id(MainWindow::dock_wid()))
        .rect
        .filter(|rect| !rect.is_paint_empty())
        .ok_or_else(|| LocateError::OffScreen { locator }.into())
}

/// A picture of a screenshot, fitted, and the legend of what it shows, which the driver encodes.
#[derive(Debug)]
pub(crate) struct Capture {
    picture: Image,
    legend: Vec<LegendNode>,
}

impl Capture {
    /// A shot of `region` as a later frame paints it: the region resolved against the last frame,
    /// the image taken by the frame it lands in, the fit made here off a window's thread, and the
    /// legend read against that frame or a later one. See [`crate::driver::Driver::shot`].
    pub(crate) fn take(
        window: &mut impl AgentWindow<App>,
        region: &Region,
        max_side: NonZeroU32,
    ) -> Result<Self, DriverError> {
        let played = |error| match error {
            PlayError::EmptyRegion => DriverError::EmptyRegion {
                region: format!("{region:?}"),
            },
            error => DriverError::played(&format!("the shot of {region:?}"), error),
        };
        let asked = region.clone();
        let rect = window
            .read(move |app, ui| asked.rect(app, ui))
            .map_err(played)??;
        let screenshot = window.shot(rect).map_err(played)?;
        let picture = screenshot.image().fitted(max_side);
        window
            .read(move |app, ui| Self::of(&screenshot, picture, app, ui))
            .map_err(played)
    }

    /// `picture`, a fit of `screenshot`, with the legend of `app`'s nodes as `ui`'s frame lays
    /// them out, placed in it.
    fn of(screenshot: &Screenshot, picture: Image, app: &App, ui: &Ui) -> Self {
        let legend = legend(screenshot, picture.size(), app, ui);
        Self { picture, legend }
    }

    /// This capture of `region` as a PNG, kept in `files` too.
    pub(crate) fn save(self, region: &Region, files: &mut ShotFiles) -> Result<Shot, DriverError> {
        let Self { picture, legend } = self;
        let mut png = Vec::new();
        picture
            .write_png(&mut png)
            .expect("a PNG encodes into memory");
        Ok(Shot {
            path: files.write(region, &png)?,
            png,
            size: picture.size(),
            legend,
        })
    }
}

/// The nodes each graph's pane shows, as `ui`'s frame lays them out, each placed in a picture of
/// `picture` texels that fits `screenshot`.
fn legend(screenshot: &Screenshot, picture: UVec2, app: &App, ui: &Ui) -> Vec<LegendNode> {
    let place = |rect: Option<Rect>| {
        let placed = screenshot.place(locator::visible(rect)?, picture)?;
        Some([placed.min.x, placed.min.y, placed.size.w, placed.size.h])
    };
    let document = app.open_document().document();
    let mut nodes = Vec::new();
    for id in document.layout.active_tabs().filter_map(TabRef::graph) {
        let graph = document.graphs.graph(id);
        let scope = document.graphs.scope(app.library(), id);
        for (node_id, title) in state::cards(graph, scope) {
            let Some(rect) = place(ui.response_for(wid::body(id, node_id)).rect) else {
                continue;
            };
            let port = |port: PortRef, name: &str| {
                place(ui.response_for(wid::port_circle(id, port)).rect).map(|rect| LegendPort {
                    name: name.to_string(),
                    rect,
                })
            };
            let mut node = LegendNode {
                graph: state::graph_name(document, id).to_owned(),
                name: title.to_owned(),
                rect,
                inputs: Vec::new(),
                outputs: Vec::new(),
            };
            // A ghost node's ports take no wire.
            if let Some(live) = graph.find(node_id) {
                let decl = scope.decl(live);
                node.inputs.extend(
                    decl.inputs()
                        .iter()
                        .filter_map(|input| port(PortRef::input(node_id, input.id), &input.name)),
                );
                node.outputs.extend(
                    decl.outputs().iter().filter_map(|output| {
                        port(PortRef::output(node_id, output.id), &output.name)
                    }),
                );
            }
            nodes.push(node);
        }
    }
    nodes
}

#[cfg(test)]
mod tests {
    use crate::driver::shot::Region;

    /// A slug keeps a name's ASCII letters and digits in lower case, a dash for anything else,
    /// and the first 64 characters of a longer name; a region with no name is its kind.
    #[test]
    fn a_slug_names_the_region_in_a_file_name() {
        let long = "a".repeat(100);
        for (region, slug) in [
            (Region::Window, "window".to_string()),
            (
                Region::Node("Brightness / Contrast".to_string()),
                "node-brightness---contrast".to_string(),
            ),
            (
                Region::Pane("Graph é".to_string()),
                "pane-graph--".to_string(),
            ),
            (Region::Node(long), format!("node-{}", "a".repeat(64))),
        ] {
            assert_eq!(region.slug(), slug, "{region:?}");
        }
    }
}
