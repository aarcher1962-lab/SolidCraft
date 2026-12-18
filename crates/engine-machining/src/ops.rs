//! Operation commands (`machining.operation.*`) and `machining.toolpath`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_engine::params::bad;
use solidcraft_engine::{Result, Session};
use solidcraft_feature_machining::toolpath::{self, Move};
use solidcraft_feature_machining::{Contour, Direction, FaceRef, Kind, Operation, Project, Side};

use crate::{ProjectReport, geometry, model_bounds, reply, report, store, tools};

/// `machining.operation.add`'s parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddParams {
    pub setup: u32,
    /// The library tool it cuts with; a copy is kept in the operation.
    pub tool: u32,
    /// The face whose outline is cut: `{body, index}`. Missing: the face picked in the design.
    #[serde(default)]
    #[schemars(with = "Option<Value>")]
    pub face: Option<FaceRef>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub side: Option<Side>,
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub direction: Option<Direction>,
    #[serde(default)]
    pub bottom_offset: Option<f64>,
    #[serde(default)]
    pub stock_to_leave: Option<f64>,
    #[serde(default)]
    pub clearance: Option<f64>,
    /// Holding tabs: any of count, width, height (mm).
    #[serde(default)]
    pub tabs: Option<TabsChange>,
}

/// Holding-tab values to change; missing ones keep their value.
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TabsChange {
    #[serde(default)]
    pub count: Option<u32>,
    #[serde(default)]
    pub width: Option<f64>,
    #[serde(default)]
    pub height: Option<f64>,
}

/// `machining.operation.edit`'s parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditParams {
    pub operation: u32,
    #[serde(default)]
    pub name: Option<String>,
    /// A library tool to copy in, replacing the operation's copy.
    #[serde(default)]
    pub tool: Option<u32>,
    #[serde(default)]
    #[schemars(with = "Option<Value>")]
    pub face: Option<FaceRef>,
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub side: Option<Side>,
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub direction: Option<Direction>,
    #[serde(default)]
    pub bottom_offset: Option<f64>,
    #[serde(default)]
    pub stock_to_leave: Option<f64>,
    #[serde(default)]
    pub clearance: Option<f64>,
    /// Holding tabs: any of count, width, height (mm).
    #[serde(default)]
    pub tabs: Option<TabsChange>,
}

/// `machining.operation.remove`'s parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveParams {
    pub operation: u32,
}

/// `machining.toolpath`'s parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolpathParams {
    pub operation: u32,
    /// Also return every move (G0/G1/G2/G3), not just the drawing.
    #[serde(default)]
    pub moves: bool,
}

/// What the operation commands return.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct OperationChanged {
    pub operation: u32,
    pub project: ProjectReport,
}

/// One stroke of the toolpath drawing.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Stroke {
    /// A rapid move (G0), not a cut.
    pub rapid: bool,
    pub points: Vec<[f64; 3]>,
}

/// What `machining.toolpath` returns.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ToolpathReport {
    pub operation: u32,
    /// Depth passes.
    pub passes: usize,
    /// Distance cut at a feed (mm).
    pub cut_length: f64,
    /// Distance at the rapid rate (mm).
    pub rapid_length: f64,
    /// Estimated running time (minutes).
    pub minutes: f64,
    /// The toolpath as strokes to draw, in design coordinates.
    pub preview: Vec<Stroke>,
    /// Every move, when asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Vec<Value>>")]
    pub moves: Option<Vec<Move>>,
}

/// An operation's toolpath from the model as it is now, below a stock top at `stock_top`.
pub(crate) fn compute(s: &mut Session, cmd: &str, op: &Operation, stock_top: f64) -> Result<toolpath::Toolpath> {
    let Kind::Contour(c) = &op.kind;
    let profile = geometry::face_profile(s, cmd, &c.face)?;
    toolpath::contour(&profile, c, &op.tool, stock_top).map_err(|e| bad(cmd, format!("{}: {e}", op.name)))
}

fn contour_of(op: &mut Operation) -> &mut Contour {
    match &mut op.kind {
        Kind::Contour(c) => c,
    }
}

/// Applies the contour fields a command was given.
fn apply(
    c: &mut Contour,
    side: Option<Side>,
    direction: Option<Direction>,
    bottom_offset: Option<f64>,
    stock_to_leave: Option<f64>,
    clearance: Option<f64>,
    tabs: Option<TabsChange>,
) {
    if let Some(t) = tabs {
        if let Some(v) = t.count {
            c.tabs.count = v;
        }
        if let Some(v) = t.width {
            c.tabs.width = v;
        }
        if let Some(v) = t.height {
            c.tabs.height = v;
        }
    }
    if let Some(v) = side {
        c.side = v;
    }
    if let Some(v) = direction {
        c.direction = v;
    }
    if let Some(v) = bottom_offset {
        c.bottom_offset = v;
    }
    if let Some(v) = stock_to_leave {
        c.stock_to_leave = v;
    }
    if let Some(v) = clearance {
        c.clearance = v;
    }
}

fn parse<T: serde::de::DeserializeOwned>(cmd: &str, p: &Value) -> Result<T> {
    serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))
}

pub(crate) fn add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "machining.operation.add";
    let a: AddParams = parse(CMD, p)?;
    let face = match a.face {
        Some(f) => f,
        None => geometry::selected_face(s).ok_or_else(|| bad(CMD, "select the flat face to cut round first, then add the contour"))?,
    };
    // Read the outline now, so a face that can't be cut is refused before anything is added.
    geometry::face_profile(s, CMD, &face)?;
    let tool = tools::tool(CMD, a.tool)?;
    let mut contour = Contour { face, ..Contour::default() };
    apply(&mut contour, a.side, a.direction, a.bottom_offset, a.stock_to_leave, a.clearance, a.tabs);
    let model = model_bounds(s);
    let (operation, entry) = store::edit(s, CMD, |project: &mut Project| {
        project.add_operation(a.setup, a.name.as_deref(), tool, Kind::Contour(contour)).map_err(|e| bad(CMD, e.to_string()))
    })?;
    reply(CMD, OperationChanged { operation, project: report(&entry, model) })
}

pub(crate) fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "machining.operation.edit";
    let e: EditParams = parse(CMD, p)?;
    if let Some(face) = &e.face {
        geometry::face_profile(s, CMD, face)?;
    }
    let tool = e.tool.map(|id| tools::tool(CMD, id)).transpose()?;
    let model = model_bounds(s);
    let ((), entry) = store::edit(s, CMD, |project: &mut Project| {
        project
            .edit_operation(e.operation, |op| {
                if let Some(name) = &e.name {
                    op.name.clone_from(name);
                }
                if let Some(tool) = tool {
                    op.tool = tool;
                }
                let c = contour_of(op);
                if let Some(face) = e.face {
                    c.face = face;
                }
                apply(c, e.side, e.direction, e.bottom_offset, e.stock_to_leave, e.clearance, e.tabs);
            })
            .map_err(|err| bad(CMD, err.to_string()))
    })?;
    reply(CMD, OperationChanged { operation: e.operation, project: report(&entry, model) })
}

pub(crate) fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "machining.operation.remove";
    let r: RemoveParams = parse(CMD, p)?;
    let model = model_bounds(s);
    let ((), entry) = store::edit(s, CMD, |project: &mut Project| project.remove_operation(r.operation).map_err(|e| bad(CMD, e.to_string())))?;
    reply(CMD, OperationChanged { operation: r.operation, project: report(&entry, model) })
}

/// The toolpath of an operation, worked out from the model as it is now.
pub(crate) fn toolpath(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "machining.toolpath";
    let t: ToolpathParams = parse(CMD, p)?;
    let (setup, op) = store::with(s, CMD, |entry| {
        entry.project.operation(t.operation).map(|(s, o)| (s.clone(), o.clone())).ok_or_else(|| bad(CMD, format!("no operation {}", t.operation)))
    })?;
    let model = model_bounds(s);
    let stock = setup.stock.place(model).map_err(|e| bad(CMD, format!("the setup's stock can't be placed: {e}")))?;
    let path = compute(s, CMD, &op, stock.max[2])?;
    let preview = toolpath::preview(&path, 0.05).into_iter().map(|(rapid, points)| Stroke { rapid, points }).collect();
    reply(
        CMD,
        ToolpathReport {
            operation: op.id,
            passes: path.passes,
            cut_length: path.cut_length,
            rapid_length: path.rapid_length,
            minutes: path.minutes,
            preview,
            moves: t.moves.then_some(path.moves),
        },
    )
}
