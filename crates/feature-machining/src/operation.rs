//! Machining operations. Each one carries a copy of its tool, so editing the tool library later
//! never changes a saved toolpath.

use serde::{Deserialize, Serialize};

use crate::tools::Tool;
use crate::{MachiningError, Result};

/// Longest operation name, in characters.
pub const MAX_NAME_CHARS: usize = 120;

/// Most operations one setup holds.
pub const MAX_OPERATIONS: usize = 512;

/// The model face an operation follows: by body and face, with the face's name when it has one
/// (names survive a rebuild that renumbers faces).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FaceRef {
    pub body: String,
    pub index: usize,
    pub name: Option<String>,
}

/// Which side of the outline the cutter runs on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Around the outside: the part is kept (cutting a part out).
    #[default]
    Outside,
    /// Inside the outline: the inside is cut away to the outline.
    Inside,
    /// The cutter's centre on the outline (engraving a line).
    On,
}

/// Which way the cutter travels round, for a spindle turning clockwise (M3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// The usual choice for a router: a cleaner edge.
    #[default]
    Climb,
    /// Gentler on a flexible machine or a loose tool.
    Conventional,
}

/// Most holding tabs on one contour.
pub const MAX_TABS: u32 = 64;

/// Holding tabs: short bridges of material left on the deepest passes so a part cut right
/// through stays held to the stock. Spread evenly round the outline.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tabs {
    /// How many; 0 leaves none.
    pub count: u32,
    /// Each tab's length along the outline (mm).
    pub width: f64,
    /// Each tab's height above the cut's bottom (mm).
    pub height: f64,
}

impl Default for Tabs {
    fn default() -> Self {
        Self { count: 0, width: 6.0, height: 1.5 }
    }
}

impl Tabs {
    /// Refuses tabs that can't be cut.
    pub fn validate(&self) -> Result<()> {
        if self.count > MAX_TABS {
            return Err(MachiningError::Invalid(format!("a contour can have at most {MAX_TABS} tabs")));
        }
        if !(self.width >= 0.5 && self.width <= 100.0) {
            return Err(MachiningError::Invalid("the tab width must be between 0.5 and 100 mm".into()));
        }
        if !(self.height >= 0.1 && self.height <= 100.0) {
            return Err(MachiningError::Invalid("the tab height must be between 0.1 and 100 mm".into()));
        }
        Ok(())
    }
}

/// How an operation's depth is split into passes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepMode {
    /// The operation's own choice: the tool's stepdown (adaptive clearing: levels twice the
    /// tool deep, within its flutes; drilling: pecks as set, boring the tool's stepdown a turn).
    #[default]
    Auto,
    /// This many equal passes.
    Passes,
    /// Equal passes no deeper than this.
    Depth,
}

/// Most passes an operation may be asked for.
pub const MAX_STEP_PASSES: u32 = 10_000;

/// An operation's stepdown: automatic, a number of passes or a pass depth. Both numbers are
/// kept whichever is chosen, so switching back and forth keeps what was typed (0: not set yet).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stepdown {
    pub mode: StepMode,
    pub passes: u32,
    /// mm.
    pub depth: f64,
}

impl Stepdown {
    /// Refuses a pass count or depth that can't be cut with.
    pub fn validate(&self) -> Result<()> {
        if self.passes > MAX_STEP_PASSES || (self.mode == StepMode::Passes && self.passes == 0) {
            return Err(MachiningError::Invalid(format!("the number of passes must be between 1 and {MAX_STEP_PASSES}")));
        }
        if !(self.depth == 0.0 || (self.depth >= 0.01 && self.depth <= 500.0)) || (self.mode == StepMode::Depth && self.depth == 0.0) {
            return Err(MachiningError::Invalid("the pass depth must be between 0.01 and 500 mm".into()));
        }
        Ok(())
    }

    /// The deepest step for a cut `total` mm deep: `auto` unless a count or depth is chosen.
    pub fn step(&self, total: f64, auto: f64) -> f64 {
        match self.mode {
            StepMode::Auto => auto,
            StepMode::Passes => total / f64::from(self.passes.max(1)),
            StepMode::Depth => self.depth,
        }
    }
}

/// A 2D contour: follow a face's outer outline down to its height, in depth passes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Contour {
    /// The face whose outer outline is cut.
    pub face: FaceRef,
    pub side: Side,
    pub direction: Direction,
    /// The cut's bottom below (negative) or above the face (mm): -0.3 cuts through into the spoilboard.
    pub bottom_offset: f64,
    /// Material left on the wall for a finishing pass (mm). Not used for `On`.
    pub stock_to_leave: f64,
    /// Rapid moves run this far above the stock top (mm).
    pub clearance: f64,
    /// Holding tabs left on the deepest passes.
    pub tabs: Tabs,
    /// How the depth is split into passes.
    pub stepdown: Stepdown,
}

impl Default for Contour {
    fn default() -> Self {
        Self {
            face: FaceRef::default(),
            side: Side::Outside,
            direction: Direction::Climb,
            bottom_offset: 0.0,
            stock_to_leave: 0.0,
            clearance: 5.0,
            tabs: Tabs::default(),
            stepdown: Stepdown::default(),
        }
    }
}

impl Contour {
    /// Refuses values a contour can't cut with.
    pub fn validate(&self) -> Result<()> {
        if !self.bottom_offset.is_finite() || self.bottom_offset.abs() > 1000.0 {
            return Err(MachiningError::Invalid("the bottom offset must be between -1000 and 1000 mm".into()));
        }
        if !(self.stock_to_leave >= 0.0 && self.stock_to_leave <= 100.0) {
            return Err(MachiningError::Invalid("stock to leave must be between 0 and 100 mm".into()));
        }
        if !(self.clearance >= 0.5 && self.clearance <= 500.0) {
            return Err(MachiningError::Invalid("the clearance must be between 0.5 and 500 mm".into()));
        }
        self.tabs.validate()?;
        self.stepdown.validate()
    }
}

/// A pocket: clear everything inside a floor face's outline down to the floor, in depth passes and
/// rings that step out from the middle to the wall, leaving islands (bosses standing on the floor).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pocket {
    /// The pocket's floor: a flat face whose outer outline is the pocket's wall.
    pub face: FaceRef,
    pub direction: Direction,
    /// The floor's height below (negative) or above the face (mm).
    pub bottom_offset: f64,
    /// Material left on the walls and islands (mm).
    pub stock_to_leave: f64,
    /// Rapid moves run this far above the stock top (mm).
    pub clearance: f64,
    /// How the depth is split into passes.
    pub stepdown: Stepdown,
}

impl Default for Pocket {
    fn default() -> Self {
        Self {
            face: FaceRef::default(),
            direction: Direction::Climb,
            bottom_offset: 0.0,
            stock_to_leave: 0.0,
            clearance: 5.0,
            stepdown: Stepdown::default(),
        }
    }
}

impl Pocket {
    /// Refuses values a pocket can't cut with (the same ranges as a contour's).
    pub fn validate(&self) -> Result<()> {
        Contour {
            bottom_offset: self.bottom_offset,
            stock_to_leave: self.stock_to_leave,
            clearance: self.clearance,
            stepdown: self.stepdown,
            ..Contour::default()
        }
        .validate()
    }
}

/// Adaptive clearing: clears a floor face's area like a pocket, but the cutter only ever takes a
/// narrow sideways bite (the load width), so it can cut deep levels without slotting. It enters each
/// region in a helix, then follows the edge of the material, a little at a time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adaptive {
    /// The floor: a flat face whose outer outline is the wall; bosses standing on it are left.
    pub face: FaceRef,
    pub direction: Direction,
    /// The floor's height below (negative) or above the face (mm).
    pub bottom_offset: f64,
    /// Material left on the walls and islands (mm).
    pub stock_to_leave: f64,
    /// Rapid moves run this far above the stock top (mm).
    pub clearance: f64,
    /// The widest sideways bite (mm); 0 takes a tenth of the tool's diameter.
    pub load: f64,
    /// Read from older projects only: the deepest level (mm), now kept as the stepdown's depth
    /// (see [`Adaptive::upgrade`]); 0 once read.
    #[serde(skip_serializing_if = "is_zero")]
    pub level_depth: f64,
    /// How the depth is split into levels; automatic: twice the tool, within its flutes.
    pub stepdown: Stepdown,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

impl Default for Adaptive {
    fn default() -> Self {
        Self {
            face: FaceRef::default(),
            direction: Direction::Climb,
            bottom_offset: 0.0,
            stock_to_leave: 0.0,
            clearance: 5.0,
            load: 0.0,
            level_depth: 0.0,
            stepdown: Stepdown::default(),
        }
    }
}

impl Adaptive {
    /// Refuses values adaptive clearing can't cut with.
    pub fn validate(&self) -> Result<()> {
        if !(self.load == 0.0 || (self.load >= 0.01 && self.load <= 100.0)) {
            return Err(MachiningError::Invalid("the load width must be 0 (automatic) or between 0.01 and 100 mm".into()));
        }
        if !(self.level_depth == 0.0 || (self.level_depth >= 0.05 && self.level_depth <= 500.0)) {
            return Err(MachiningError::Invalid("the level depth must be 0 (automatic) or between 0.05 and 500 mm".into()));
        }
        Contour {
            bottom_offset: self.bottom_offset,
            stock_to_leave: self.stock_to_leave,
            clearance: self.clearance,
            stepdown: self.stepdown,
            ..Contour::default()
        }
        .validate()
    }

    /// Moves an older project's level depth into the stepdown: a level depth was a pass depth.
    pub fn upgrade(&mut self) {
        if self.level_depth > 0.0 {
            if self.stepdown.mode == StepMode::Auto {
                self.stepdown.mode = StepMode::Depth;
            }
            self.stepdown.depth = self.level_depth;
            self.level_depth = 0.0;
        }
    }
}

/// Most holes one drilling operation cuts.
pub const MAX_HOLES: usize = 1000;

/// Drilling or boring: holes picked by their round walls. A tool as wide as the hole (or a drill)
/// plunges, pecking when asked; a smaller end mill bores the hole in a helix, with more rings for a
/// hole wider than twice the tool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Drill {
    /// The holes' round walls.
    pub faces: Vec<FaceRef>,
    /// Boring's turning: climb (anticlockwise, the default) or conventional.
    pub direction: Direction,
    /// The bottom below (negative) or above the hole's bottom (mm): -0.5 breaks through a through hole.
    pub bottom_offset: f64,
    /// Plunging only: the depth drilled between lifts to clear chips (mm); 0 drills in one go.
    pub peck: f64,
    /// Rapid moves run this far above the stock top (mm).
    pub clearance: f64,
    /// How each hole's depth is split: pecks for a plunge, turns for a helix. Automatic: the
    /// peck depth above, and the tool's stepdown a turn.
    pub stepdown: Stepdown,
}

impl Default for Drill {
    fn default() -> Self {
        Self { faces: Vec::new(), direction: Direction::Climb, bottom_offset: 0.0, peck: 0.0, clearance: 5.0, stepdown: Stepdown::default() }
    }
}

impl Drill {
    /// Refuses values the holes can't be cut with.
    pub fn validate(&self) -> Result<()> {
        if self.faces.is_empty() {
            return Err(MachiningError::Invalid("drilling needs at least one hole".into()));
        }
        if self.faces.len() > MAX_HOLES {
            return Err(MachiningError::Invalid(format!("one drilling operation cuts at most {MAX_HOLES} holes")));
        }
        if !(self.peck >= 0.0 && self.peck <= 100.0) {
            return Err(MachiningError::Invalid("the peck depth must be between 0 and 100 mm".into()));
        }
        Contour { bottom_offset: self.bottom_offset, clearance: self.clearance, stepdown: self.stepdown, ..Contour::default() }.validate()
    }
}

/// What an operation does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Kind {
    Contour(Contour),
    Pocket(Pocket),
    Drill(Drill),
    Adaptive(Adaptive),
}

impl Kind {
    pub fn validate(&self) -> Result<()> {
        match self {
            Kind::Contour(c) => c.validate(),
            Kind::Pocket(p) => p.validate(),
            Kind::Drill(d) => d.validate(),
            Kind::Adaptive(a) => a.validate(),
        }
    }

    /// How far above the stock top its rapids run (mm).
    pub fn clearance(&self) -> f64 {
        match self {
            Kind::Contour(c) => c.clearance,
            Kind::Pocket(p) => p.clearance,
            Kind::Drill(d) => d.clearance,
            Kind::Adaptive(a) => a.clearance,
        }
    }

    /// How its depth is split into passes.
    pub fn stepdown(&self) -> Stepdown {
        match self {
            Kind::Contour(c) => c.stepdown,
            Kind::Pocket(p) => p.stepdown,
            Kind::Drill(d) => d.stepdown,
            Kind::Adaptive(a) => {
                let mut a = a.clone();
                a.upgrade();
                a.stepdown
            }
        }
    }

    /// Where its stepdown is kept, to change it.
    pub fn stepdown_mut(&mut self) -> &mut Stepdown {
        match self {
            Kind::Contour(c) => &mut c.stepdown,
            Kind::Pocket(p) => &mut p.stepdown,
            Kind::Drill(d) => &mut d.stepdown,
            Kind::Adaptive(a) => {
                a.upgrade();
                &mut a.stepdown
            }
        }
    }

    /// The kind's name for new operations ("Contour 2").
    pub fn label(&self) -> &'static str {
        match self {
            Kind::Contour(_) => "Contour",
            Kind::Pocket(_) => "Pocket",
            Kind::Drill(_) => "Drill",
            Kind::Adaptive(_) => "Adaptive",
        }
    }
}

/// One operation of a setup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    pub id: u32,
    pub name: String,
    /// A copy of the tool it cuts with, taken from the library when chosen.
    pub tool: Tool,
    #[serde(flatten)]
    pub kind: Kind,
}

impl Operation {
    /// Refuses an operation whose tool or values are out of range.
    pub fn validate(&self) -> Result<()> {
        self.tool.validate()?;
        self.kind.validate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::Library;

    #[test]
    fn a_contour_round_trips_with_its_tool() {
        let tool = Library::starter().tools.first().cloned().expect("starter tool");
        let op = Operation { id: 3, name: "Contour 1".into(), tool, kind: Kind::Contour(Contour { bottom_offset: -0.3, ..Contour::default() }) };
        let text = serde_json::to_string(&op).expect("json");
        assert!(text.contains("\"kind\":\"contour\""), "{text}");
        let back: Operation = serde_json::from_str(&text).expect("read back");
        assert_eq!(back, op);
        assert!(back.validate().is_ok());
    }

    #[test]
    fn contour_values_out_of_range_are_refused() {
        for bad in [
            Contour { bottom_offset: f64::NAN, ..Contour::default() },
            Contour { stock_to_leave: -1.0, ..Contour::default() },
            Contour { clearance: 0.0, ..Contour::default() },
            Contour { clearance: f64::INFINITY, ..Contour::default() },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }
}
