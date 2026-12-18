//! `machining.simulate`: a setup's posted program replayed against its stock, up to a moment.
//!
//! The last simulation is kept, so asking for a later moment of the same program carries on
//! from where it stopped (a slider dragged forward costs only the new part). Any change to the
//! design, the setup or the detail starts afresh.

use std::sync::{Mutex, OnceLock};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_engine::params::bad;
use solidcraft_engine::{Result, Session};
use solidcraft_feature_machining::sim::{self, Simulation, WarningKind};

use crate::post::{Posted, program};
use crate::reply;

/// Columns along the drawing's longer side when the caller asks for none in particular.
const DEFAULT_SIDE: usize = 160;
/// The most columns along the drawing's longer side.
const MAX_SIDE: usize = 1000;

/// `machining.simulate`'s parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SimulateParams {
    pub setup: u32,
    /// Minutes into the program; missing: the end.
    #[serde(default)]
    pub minutes: Option<f64>,
    /// Columns in the stock's height map (detail); missing or 0: about a million.
    #[serde(default)]
    pub cells: Option<usize>,
    /// Columns along the longer side of the returned drawing; missing: 160.
    #[serde(default)]
    pub side: Option<usize>,
}

/// A problem the program would have on the machine.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SimWarning {
    /// `rapid_into_stock` or `above_flutes`.
    pub kind: String,
    /// The operation's name.
    pub operation: String,
    /// The tip (design coordinates).
    pub at: [f64; 3],
    /// The thickest material in the way (mm).
    pub depth: f64,
    /// Minutes into the program.
    pub minutes: f64,
    /// The problem in words.
    pub text: String,
}

/// The stock's remaining height, row by row: `ny` rows of `nx`, column centres at
/// `x0 + (i + 0.5) * cell`, `y0 + (j + 0.5) * cell` (design coordinates).
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Heights {
    pub x0: f64,
    pub y0: f64,
    pub cell: f64,
    pub nx: usize,
    pub ny: usize,
    /// Heights (mm), rounded to 0.001.
    pub z: Vec<f64>,
}

/// What `machining.simulate` returns.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SimulateReport {
    pub setup: u32,
    /// How far the replay got, and the whole program's length (minutes).
    pub minutes: f64,
    pub total_minutes: f64,
    /// The operation the cutter is in, and its name.
    pub operation: u32,
    pub operation_name: String,
    /// The tip (design coordinates) and the cutter's radius (mm).
    pub position: [f64; 3],
    pub tool_radius: f64,
    /// Material removed so far, and the stock's whole volume (mm³).
    pub removed: f64,
    pub stock_volume: f64,
    /// The stock's top and bottom heights (design Z).
    pub stock_top: f64,
    pub stock_bottom: f64,
    /// Problems so far (at most 100), and how many there were.
    pub warnings: Vec<SimWarning>,
    pub warning_count: usize,
    /// The column size simulated at (mm).
    pub detail: f64,
    pub heights: Heights,
}

/// The kept simulation: whose it is, what it was made from, and the replay.
struct Kept {
    key: (u64, u64, String, usize),
    names: Vec<String>,
    stock: solidcraft_feature_machining::Bounds,
    sim: Simulation,
}

fn kept() -> &'static Mutex<Option<Kept>> {
    static KEPT: OnceLock<Mutex<Option<Kept>>> = OnceLock::new();
    KEPT.get_or_init(Default::default)
}

pub(crate) fn simulate(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "machining.simulate";
    let params: SimulateParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    if let Some(m) = params.minutes
        && !m.is_finite()
    {
        return Err(bad(CMD, "minutes must be a number"));
    }
    let cells = params.cells.unwrap_or(0).min(sim::MAX_CELLS);
    let side = params.side.unwrap_or(DEFAULT_SIDE).clamp(2, MAX_SIDE);
    let setup = crate::store::with(s, CMD, |entry| {
        entry.project.setups.iter().find(|x| x.id == params.setup).cloned().ok_or_else(|| bad(CMD, format!("no setup {}", params.setup)))
    })?;
    let fingerprint = serde_json::to_string(&setup).map_err(|e| bad(CMD, e.to_string()))?;
    let key = (s.uid, s.revision, fingerprint, cells);
    let mut guard = kept().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let wanted = params.minutes.unwrap_or(f64::INFINITY);
    let reusable = guard.as_ref().is_some_and(|k| k.key == key && k.sim.minutes() <= wanted.max(0.0));
    if !reusable {
        let Posted { setup, stock, program, .. } = program(s, CMD, params.setup)?;
        let tools: Vec<&solidcraft_feature_machining::Tool> = setup.operations.iter().map(|o| &o.tool).collect();
        let sim = Simulation::new(&stock, &tools, &program.moves, cells).map_err(|e| bad(CMD, e.to_string()))?;
        let names = setup.operations.iter().map(|o| o.name.clone()).collect();
        *guard = Some(Kept { key, names, stock, sim });
    }
    let Some(k) = guard.as_mut() else {
        return Err(bad(CMD, "the simulation could not be kept"));
    };
    k.sim.run_to(wanted);
    let report = report(params.setup, k, side);
    drop(guard);
    reply(CMD, report)
}

fn report(setup: u32, k: &Kept, side: usize) -> SimulateReport {
    let name = |i: usize| k.names.get(i).cloned().unwrap_or_default();
    let (position, op) = k.sim.position();
    let (warnings, warning_count) = k.sim.warnings();
    let warnings = warnings
        .iter()
        .map(|w| {
            let text = match w.kind {
                WarningKind::RapidIntoStock => format!("{}: a rapid move goes {:.2} mm into the stock", name(w.operation), w.depth),
                WarningKind::AboveFlutes => format!("{}: {:.2} mm of stock stands above the flutes, so the shank rubs", name(w.operation), w.depth),
            };
            let kind = match w.kind {
                WarningKind::RapidIntoStock => "rapid_into_stock",
                WarningKind::AboveFlutes => "above_flutes",
            };
            SimWarning { kind: kind.into(), operation: name(w.operation), at: w.at, depth: w.depth, minutes: w.minutes, text }
        })
        .collect();
    let map = k.sim.heights(side);
    let size = k.stock.size();
    SimulateReport {
        setup,
        minutes: k.sim.minutes(),
        total_minutes: k.sim.total_minutes(),
        operation: u32::try_from(op).unwrap_or(u32::MAX),
        operation_name: name(op),
        position,
        tool_radius: k.sim.radius(op).unwrap_or(0.0),
        removed: k.sim.removed(),
        stock_volume: size[0] * size[1] * size[2],
        stock_top: k.stock.max[2],
        stock_bottom: k.stock.min[2],
        warnings,
        warning_count,
        detail: k.sim.cell(),
        heights: Heights {
            x0: map.x0,
            y0: map.y0,
            cell: map.cell,
            nx: map.nx,
            ny: map.ny,
            z: map.z.iter().map(|z| (f64::from(*z) * 1000.0).round() / 1000.0).collect(),
        },
    }
}
