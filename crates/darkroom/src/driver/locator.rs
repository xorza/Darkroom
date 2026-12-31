//! [`EditorTarget`]: the places only the editor can name, a node, its title, a port and a point
//! of the canvas, which palantir's [`Locator`] carries beside a widget's text and a window point.

use glam::Vec2;
use palantir::ShownFrame;
use palantir::{Found, InspectedWidget, Locate, LocateMiss, Rect, Sense, WidgetId};
use scenarium::{EventPort, GraphId, NodeId, TriggerPort};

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
    /// A port's glyph: the node by name or id, the side, and the port by name or index.
    Port {
        node: String,
        side: Side,
        port: String,
    },
    /// A point of the graph canvas, in the canvas's own coordinates, where nodes are placed.
    World(Vec2),
}

/// Which of a node's ports a name is looked up among.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    In,
    Out,
    /// The events the node fires, which an event wire leaves.
    Event,
    /// Where an event wire lands: the node's own trigger, named
    /// [`OWN_TRIGGER`](state::OWN_TRIGGER), or an `Outputs` node's, one per interface event.
    Trigger,
}

/// Every place a target names in `frame`, which `app` ran, in the active graph's pane: each
/// node of that name, in the document's order and the ghosts last, that a press reaches, and of a
/// port each of that name on it, so `Locator::with_nth` picks among them.
impl Locate<App> for EditorTarget {
    fn find_all(
        &self,
        app: &App,
        frame: ShownFrame<'_>,
        out: &mut Vec<Found>,
    ) -> Result<(), LocateMiss> {
        let document = app.open_document().document();
        let graph = document.workspace().active();
        let node = match self {
            Self::World(point) => {
                let CanvasPoint { at, canvas } =
                    canvas_point(app, frame, *point).ok_or(LocateMiss::OffScreen)?;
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
        frame.inspect(&mut widgets);
        let shown = |wid: WidgetId| visible(frame.response_for(wid).rect);
        let mut covered = false;
        let mut no_port = None;
        for id in ids {
            let (body, rename) = (wid::body(graph, id), wid::rename(graph, id));
            let places = match self {
                // Past the footer, the body's middle can land on a port row's field.
                Self::Node(_) => vec![Place {
                    rect: shown(body),
                    points: [wid::footer(graph, id), body].map(shown),
                    own: [body, rename],
                }],
                Self::NodeFrame(_) => {
                    out.extend(shown(body).map(Found::center_of));
                    continue;
                }
                Self::NodeHeader(_) => vec![Place::of(rename, shown(rename))],
                Self::Port { side, port, .. } => match find_ports(app, graph, id, *side, port) {
                    Ok(glyphs) => glyphs
                        .into_iter()
                        .map(|glyph| Place::of(glyph, shown(glyph)))
                        .collect(),
                    // Another node of the name may have it.
                    Err(miss) => {
                        no_port.get_or_insert(miss);
                        continue;
                    }
                },
                Self::World(_) => unreachable!("answered above"),
            };
            for Place { rect, points, own } in places {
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
        }
        if !out.is_empty() {
            Ok(())
        } else if covered {
            Err(LocateMiss::Refused {
                reason: "another widget covers it; move that one, or press a screen point"
                    .to_owned(),
            })
        } else {
            Err(no_port.unwrap_or(LocateMiss::OffScreen))
        }
    }
}

/// One place of a node, as the frame laid it out.
#[derive(Debug)]
struct Place {
    /// Where it shows, or `None` out of view.
    rect: Option<Rect>,
    /// The rects whose middle a press may land on, the first that reaches it taken.
    points: [Option<Rect>; 2],
    /// The widgets that take the press.
    own: [WidgetId; 2],
}

impl Place {
    /// The place of one widget, which shows at `rect` and takes the press itself.
    const fn of(wid: WidgetId, rect: Option<Rect>) -> Self {
        Self {
            rect,
            points: [rect, None],
            own: [wid; 2],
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
pub(crate) fn canvas_point(app: &App, frame: ShownFrame<'_>, world: Vec2) -> Option<CanvasPoint> {
    let document = app.open_document().document();
    let graph = document.workspace().active();
    let canvas = frame.response_for(canvas::outer_wid(graph)).rect?;
    // The camera the canvas draws through, so a world point lands where it paints.
    let camera = document.view(graph).viewport.landed(frame.display());
    Some(CanvasPoint {
        at: canvas.min + camera.to_local(world),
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

/// The glyph of each port of `node_id` of `graph` on `side` named `port`, or of the one at that
/// index where none has the name.
fn find_ports(
    app: &App,
    graph: GraphId,
    node_id: NodeId,
    side: Side,
    port: &str,
) -> Result<Vec<WidgetId>, LocateMiss> {
    let graphs = &app.open_document().document().graphs;
    let Some(node) = graphs.graph(graph).find(node_id) else {
        return Err(LocateMiss::Refused {
            reason: "it is a ghost node, whose ports take no wire".to_owned(),
        });
    };
    let decl = graphs.scope(app.library(), graph).decl(node);
    let circle = |port| wid::port_circle(graph, port);
    let ports: Vec<(&str, WidgetId)> = match side {
        Side::In => decl
            .inputs()
            .iter()
            .map(|input| (&*input.name, circle(PortRef::input(node_id, input.id))))
            .collect(),
        Side::Out => decl
            .outputs()
            .iter()
            .map(|output| (&*output.name, circle(PortRef::output(node_id, output.id))))
            .collect(),
        Side::Event => decl
            .events()
            .iter()
            .map(|event| {
                let port = EventPort::new(node_id, event.id);
                (&*event.name, wid::event_glyph(graph, port))
            })
            .collect(),
        Side::Trigger => state::triggers(decl)
            .into_iter()
            .map(|(id, name)| {
                let trigger = TriggerPort::new(node_id, id);
                (name, wid::trigger_glyph(graph, trigger))
            })
            .collect(),
    };
    let named: Vec<WidgetId> = ports
        .iter()
        .filter(|&&(name, _)| name == port)
        .map(|&(_, glyph)| glyph)
        .collect();
    if !named.is_empty() {
        return Ok(named);
    }
    port.parse()
        .ok()
        .and_then(|idx: usize| ports.get(idx))
        .map(|&(_, glyph)| vec![glyph])
        .ok_or_else(|| LocateMiss::not_found(port, ports.iter().map(|&(name, _)| name)))
}
