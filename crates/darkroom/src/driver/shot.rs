//! [`Shot`]: a picture of the window as a user's capture gives it, sized for an agent to read,
//! with a legend of where each node and port is in it.

use std::num::NonZeroU32;
use std::path::PathBuf;

use glam::UVec2;
use palantir::ShownFrame;
use palantir::{AgentWindow, DockView, Found, Image, LocateError, PlayError, Rect, Screenshot};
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

/// The characters of a region's name a shot's file name keeps: with its number and kind, well
/// under the 255 bytes a file name may take.
const SLUG_NAME_CUT: usize = 64;

/// The space a node's shot leaves around its body, in logical pixels, so its wires' ends and
/// its shadow show.
pub const NODE_MARGIN: f32 = 24.0;

/// What a shot covers.
#[derive(Clone, Debug, PartialEq)]
pub enum EditorRegion {
    Window,
    /// The pane whose visible tab has this name, with its tab strip.
    Pane(String),
    /// A node's body, by its name or its id, and [`NODE_MARGIN`] around it.
    Node(String),
    /// A rect of the graph canvas, in the canvas's own coordinates, where nodes are placed.
    World(Rect),
    /// The match at `index`, from 0, of a region several places have the name of. Of one inside
    /// another the outer index counts, as of [`Locator::with_nth`].
    Nth {
        of: Box<Self>,
        index: usize,
    },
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

impl EditorRegion {
    /// The logical rect to ask a screenshot of, `None` for the whole window.
    pub(crate) fn rect(
        &self,
        app: &App,
        frame: ShownFrame<'_>,
    ) -> Result<Option<Rect>, DriverError> {
        self.resolve(app, frame, None)
    }

    /// [`Self::rect`] of the match at `nth`, or of the only one for none.
    fn resolve(
        &self,
        app: &App,
        frame: ShownFrame<'_>,
        nth: Option<usize>,
    ) -> Result<Option<Rect>, DriverError> {
        match self {
            Self::Window => {
                self.refuse_past_one(nth)?;
                Ok(None)
            }
            Self::Pane(name) => pane(app, frame, name, nth).map(Some),
            Self::Node(node) => {
                let card = Locator::app(EditorTarget::NodeFrame(node.clone()));
                let card = match nth {
                    None => card,
                    Some(index) => card.with_nth(index),
                };
                Ok(Some(card.find(app, frame)?.rect.inflated(NODE_MARGIN)))
            }
            Self::Nth { of, index } => of.resolve(app, frame, Some(nth.unwrap_or(*index))),
            Self::World(world) => {
                self.refuse_past_one(nth)?;
                // On or off the canvas: the picture is what of the rect shows.
                let point = |at| {
                    locator::canvas_point(app, frame, at)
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

    /// Refuse an index past the one match this region has.
    fn refuse_past_one(&self, nth: Option<usize>) -> Result<(), LocateError> {
        if nth.is_some_and(|index| index > 0) {
            return Err(LocateError::NoNth {
                locator: format!("{self:?}"),
                count: 1,
            });
        }
        Ok(())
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
            Self::Nth { of, index } => format!("{}-{index}", of.slug()),
        }
    }
}

/// The pane rect of the group that shows whose visible tab is named `name`: the one at `nth`, or
/// the only one for none.
fn pane(
    app: &App,
    frame: ShownFrame<'_>,
    name: &str,
    nth: Option<usize>,
) -> Result<Rect, DriverError> {
    let document = app.open_document().document();
    let layout = document.workspace().layout();
    let locator = format!("{:?}", EditorRegion::Pane(name.to_string()));
    let label = |tab: TabRef| dock_panes::tab_label(document, app.library(), tab).to_string();
    let mut named = layout
        .groups()
        .filter(|group| label(group.active_tab()) == name)
        .peekable();
    if named.peek().is_none() {
        return Err(LocateError::NotFound {
            locator,
            nearest: document.workspace().shown_tabs().map(label).collect(),
        }
        .into());
    }
    let shown: Vec<Rect> = named
        .filter_map(|group| {
            let pane = if document.workspace().filled() == Some(group.active_tab()) {
                MainWindow::FILLED_WID
            } else {
                DockView::pane_id(MainWindow::DOCK_WID, group.id())
            };
            locator::visible(frame.response_for(pane).rect)
        })
        .collect();
    let found = match (nth, shown.as_slice()) {
        (_, []) => Err(LocateError::OffScreen { locator }),
        (None, [one]) => Ok(*one),
        (None, _) => Err(LocateError::Ambiguous {
            locator,
            matches: shown.iter().copied().map(Found::center_of).collect(),
        }),
        (Some(index), _) => shown.get(index).copied().ok_or(LocateError::NoNth {
            locator,
            count: shown.len(),
        }),
    };
    Ok(found?)
}

/// A picture of a screenshot, fitted, and the legend of what it shows, which the driver encodes.
#[derive(Debug)]
pub(crate) struct ShotCapture {
    picture: Image,
    legend: Vec<LegendNode>,
}

impl ShotCapture {
    /// A shot of `region` as a later frame paints it: the region resolved against the last frame,
    /// the image taken by the frame it lands in, the fit made here off a window's thread, and the
    /// legend read against that frame or a later one. See [`crate::driver::Driver::shot`].
    pub(crate) fn take(
        window: &mut impl AgentWindow<App>,
        region: &EditorRegion,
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
            .read(move |app, frame| asked.rect(app, frame))
            .map_err(played)??;
        let screenshot = window.screenshot(rect).map_err(played)?;
        let picture = screenshot.image().fitted(max_side);
        window
            .read(move |app, frame| Self::of(&screenshot, picture, app, frame))
            .map_err(played)
    }

    /// `picture`, a fit of `screenshot`, with the legend of `app`'s nodes as `frame` lays
    /// them out, placed in it.
    fn of(screenshot: &Screenshot, picture: Image, app: &App, frame: ShownFrame<'_>) -> Self {
        let legend = legend(screenshot, picture.size(), app, frame);
        Self { picture, legend }
    }

    /// This capture of `region` as a PNG, kept in `files` too.
    pub(crate) fn save(
        self,
        region: &EditorRegion,
        files: &mut ShotFiles,
    ) -> Result<Shot, DriverError> {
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

/// The nodes each graph's pane shows, as `frame` lays them out, each placed in a picture of
/// `picture` texels that fits `screenshot`.
fn legend(
    screenshot: &Screenshot,
    picture: UVec2,
    app: &App,
    frame: ShownFrame<'_>,
) -> Vec<LegendNode> {
    let place = |rect: Option<Rect>| {
        let placed = screenshot.place(locator::visible(rect)?, picture)?;
        Some([placed.min.x, placed.min.y, placed.size.w, placed.size.h])
    };
    let document = app.open_document().document();
    let mut nodes = Vec::new();
    for id in document.workspace().shown_tabs().filter_map(TabRef::graph) {
        let graph = document.graphs.graph(id);
        let scope = document.graphs.scope(app.library(), id);
        for (node_id, title) in state::cards(graph, scope) {
            let Some(rect) = place(frame.response_for(wid::body(id, node_id)).rect) else {
                continue;
            };
            let port = |port: PortRef, name: &str| {
                place(frame.response_for(wid::port_circle(id, port)).rect).map(|rect| LegendPort {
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
    use crate::driver::shot::EditorRegion;

    /// A slug keeps a name's ASCII letters and digits in lower case, a dash for anything else,
    /// and the first 64 characters of a longer name; a region with no name is its kind.
    #[test]
    fn a_slug_names_the_region_in_a_file_name() {
        let long = "a".repeat(100);
        for (region, slug) in [
            (EditorRegion::Window, "window".to_string()),
            (
                EditorRegion::Node("Brightness / Contrast".to_string()),
                "node-brightness---contrast".to_string(),
            ),
            (
                EditorRegion::Pane("Graph é".to_string()),
                "pane-graph--".to_string(),
            ),
            (EditorRegion::Node(long), format!("node-{}", "a".repeat(64))),
            (
                EditorRegion::Nth {
                    of: Box::new(EditorRegion::Pane("main".to_string())),
                    index: 1,
                },
                "pane-main-1".to_string(),
            ),
        ] {
            assert_eq!(region.slug(), slug, "{region:?}");
        }
    }
}
