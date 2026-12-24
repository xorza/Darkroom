//! [`EditorTarget`]: the places only the editor can name, a node, its title, a port and a point
//! of the canvas, which palantir's [`Locator`] carries beside a widget's text and a window point.

use glam::Vec2;
use palantir::{Found, InspectedWidget, Locate, LocateMiss, Rect, Sense, Ui, WidgetId};
use scenarium::{GraphId, NodeId, PortId};

use crate::driver::state;
use crate::gui::app::App;
use crate::gui::pane::graph_ui::canvas;
use crate::gui::pane::graph_ui::wid;
use crate::gui::port_ref::PortRef;

/// A place in the window, by what the editor shows: palantir's locator with the editor's places.
pub type Locator = palantir::Locator<EditorTarget>;

/// A place the editor names, by meaning rather than by text or position. A press on a node, its
/// title or a port lands where that widget takes it; one that another widget covers is refused, as
/// palantir refuses a covered widget named by its text.
#[derive(Clone, Debug, PartialEq)]
pub enum EditorTarget {
    /// A node, by its name or its id; a press lands on the middle of its footer, where no widget
    /// takes it, or on the middle of its body when that is covered.
    Node(String),
    /// A node's body as it shows, covered or not: what a picture takes. No press aims at it.
    NodeFrame(String),
    /// A node's title, which drags the node and double-clicks to rename it.
    NodeHeader(String),
    /// A port circle: the node by name or id, the side, and the port by name or index.
    Port {
        node: String,
        side: Side,
        port: String,
    },
    /// A point of the graph canvas, in the canvas's own coordinates, where nodes are placed.
    World(Vec2),
}

/// Which column of a node a port sits in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    In,
    Out,
}

/// Every place a target names in the frame `ui` ran of `app`, in the active graph's pane: each
/// node of that name, in the document's order and the ghosts last, that a press reaches, so
/// `Locator::nth` picks among them.
impl Locate<App> for EditorTarget {
    fn find_all(&self, app: &App, ui: &Ui, out: &mut Vec<Found>) -> Result<(), LocateMiss> {
        let document = app.open_document().document();
        let graph = document.active();
        let node = match self {
            Self::World(point) => {
                let CanvasPoint { at, canvas } =
                    canvas_point(app, ui, *point).ok_or(LocateMiss::OffScreen)?;
                if !canvas.contains(at) {
                    return Err(LocateMiss::OffScreen);
                }
                out.push(Found {
                    rect: Rect::new(at.x, at.y, 0.0, 0.0),
                    point: at,
                });
                return Ok(());
            }
            Self::Node(node)
            | Self::NodeFrame(node)
            | Self::NodeHeader(node)
            | Self::Port { node, .. } => node,
        };
        let scope = document.graphs.scope(app.library(), graph);
        let cards = || state::cards(document.graphs.graph(graph), scope);
        let ids: Vec<NodeId> = cards()
            .filter(|(id, title)| title == node || id.to_string() == *node)
            .map(|(id, _)| id)
            .collect();
        if ids.is_empty() {
            return Err(LocateMiss::not_found(node, cards().map(|(_, title)| title)));
        }
        let mut widgets = Vec::new();
        ui.inspect(&mut widgets);
        let shown = |wid: WidgetId| visible(ui.response_for(wid).rect);
        let mut covered = false;
        for id in ids {
            let (body, rename) = (wid::body(graph, id), wid::rename(graph, id));
            // Where it shows, the points to press it at, and the widgets that take the press.
            let (rect, points, own) = match self {
                // Past the footer, the body's middle can land on a port row's field.
                Self::Node(_) => (
                    shown(body),
                    [wid::footer(graph, id), body].map(shown),
                    [body, rename],
                ),
                Self::NodeFrame(_) => {
                    out.extend(shown(body).map(Found::center_of));
                    continue;
                }
                Self::NodeHeader(_) => (shown(rename), [shown(rename), None], [rename; 2]),
                Self::Port { side, port, .. } => {
                    let circle = wid::port_circle(graph, find_port(app, graph, id, *side, port)?);
                    (shown(circle), [shown(circle), None], [circle; 2])
                }
                Self::World(_) => unreachable!("answered above"),
            };
            let Some(rect) = rect else { continue };
            let point = points
                .into_iter()
                .flatten()
                .map(Rect::center)
                .find(|&at| reaches(&widgets, at, &own));
            match point {
                Some(point) => out.push(Found { rect, point }),
                None => covered = true,
            }
        }
        if !out.is_empty() {
            Ok(())
        } else if covered {
            Err(LocateMiss::Refused {
                reason: "another widget covers it; move that one, or press a screen point"
                    .to_owned(),
            })
        } else {
            Err(LocateMiss::OffScreen)
        }
    }
}

/// A point of the canvas in the window.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CanvasPoint {
    pub(crate) at: Vec2,
    /// The visible canvas, which `at` may lie outside of.
    pub(crate) canvas: Rect,
}

/// Where the canvas of the active graph draws `world`, on or off its pane; `None` while the graph
/// has no pane.
pub(crate) fn canvas_point(app: &App, ui: &Ui, world: Vec2) -> Option<CanvasPoint> {
    let document = app.open_document().document();
    let graph = document.active();
    let canvas = ui.response_for(canvas::outer_wid(graph)).rect?;
    // The camera the canvas draws through, so a world point lands where it paints.
    let camera = document.view(graph).viewport.landed(ui.display());
    Some(CanvasPoint {
        at: canvas.min + camera.pan + world * camera.zoom,
        canvas,
    })
}

/// `rect` when it shows: `None` is a widget that did not record or that its clip hides.
pub(crate) fn visible(rect: Option<Rect>) -> Option<Rect> {
    rect.filter(|rect| !rect.is_paint_empty())
}

/// Whether a press at `at` reaches one of `own`: the topmost of `widgets`, in paint order, there
/// that clicks or drags.
fn reaches(widgets: &[InspectedWidget], at: Vec2, own: &[WidgetId]) -> bool {
    widgets
        .iter()
        .rev()
        .find(|widget| {
            widget.rect.contains(at)
                && (widget.sense.contains(Sense::CLICK) || widget.sense.contains(Sense::DRAG))
        })
        .is_some_and(|top| own.contains(&top.id))
}

/// The port of `node_id` of `graph` on `side` named `port`, or at that index.
fn find_port(
    app: &App,
    graph: GraphId,
    node_id: NodeId,
    side: Side,
    port: &str,
) -> Result<PortRef, LocateMiss> {
    let graphs = &app.open_document().document().graphs;
    let Some(node) = graphs.graph(graph).find(node_id) else {
        return Err(LocateMiss::Refused {
            reason: "it is a ghost node, whose ports take no wire".to_owned(),
        });
    };
    let decl = graphs.scope(app.library(), graph).decl(node);
    let ports: Vec<(PortId, &str)> = match side {
        Side::In => decl
            .inputs()
            .iter()
            .map(|input| (input.id, input.name.as_str()))
            .collect(),
        Side::Out => decl
            .outputs()
            .iter()
            .map(|output| (output.id, output.name.as_str()))
            .collect(),
    };
    let idx = ports
        .iter()
        .position(|&(_, name)| name == port)
        .or_else(|| port.parse().ok().filter(|idx| *idx < ports.len()))
        .ok_or_else(|| LocateMiss::not_found(port, ports.iter().map(|&(_, name)| name)))?;
    let (id, _) = ports[idx];
    Ok(match side {
        Side::In => PortRef::input(node_id, id),
        Side::Out => PortRef::output(node_id, id),
    })
}
