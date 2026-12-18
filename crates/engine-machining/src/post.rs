//! `machining.post`: a setup's operations as a GRBL 1.1f program, written beside the design.

use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_engine::params::bad;
use solidcraft_engine::{Result, Session};
use solidcraft_feature_machining::post::{self, PostInput, PostOperation, Program};
use solidcraft_feature_machining::{Bounds, OriginCorner, OriginHeight, Setup, Toolpath, WorkOrigin};

use crate::{model_bounds, ops, reply, store};

/// Largest program written (bytes): far beyond any 2.5D job, and a bound on hostile input.
const MAX_PROGRAM_BYTES: usize = 64 * 1024 * 1024;

/// `machining.post`'s parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PostParams {
    pub setup: u32,
    /// The file to write. Missing: `<design>-<setup>.nc` beside the saved design.
    #[serde(default)]
    pub path: Option<String>,
    /// Also return the program's text.
    #[serde(default)]
    pub text: bool,
}

/// What `machining.post` returns.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PostReport {
    pub setup: u32,
    /// The file written.
    pub file: String,
    pub lines: usize,
    /// Operations in the program.
    pub operations: usize,
    /// Pauses for the operator to change the cutter.
    pub tool_changes: usize,
    /// Estimated running time (minutes).
    pub minutes: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// The default program file: `<design stem>-<setup name>.nc` beside the design, the setup's name
/// cut down to letters, digits, `-` and `_`.
pub fn default_file(design: &Path, setup: &str) -> Option<PathBuf> {
    let stem = design.file_stem()?.to_str()?;
    if stem.is_empty() {
        return None;
    }
    let name: String = setup
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .take(60)
        .collect();
    let name = name.trim_matches('-');
    let file = if name.is_empty() { format!("{stem}.nc") } else { format!("{stem}-{name}.nc") };
    Some(design.with_file_name(file))
}

/// The work zero in the operator's words.
fn zero_notes(origin: &WorkOrigin, at: [f64; 3]) -> Vec<String> {
    let corner = match origin.corner {
        OriginCorner::FrontLeft => "front left corner",
        OriginCorner::FrontRight => "front right corner",
        OriginCorner::BackLeft => "back left corner",
        OriginCorner::BackRight => "back right corner",
        OriginCorner::Centre => "centre",
    };
    let height = match origin.height {
        OriginHeight::StockTop => "top",
        OriginHeight::StockBottom => "bottom",
    };
    vec![
        format!("Zero X Y: stock {corner}. Zero Z: stock {height}"),
        format!("Design point {} {} {}", post::number(at[0]), post::number(at[1]), post::number(at[2])),
    ]
}

/// A setup's program as the post writes it, with what it was made from.
pub(crate) struct Posted {
    pub setup: Setup,
    /// The stock box (design coordinates).
    pub stock: Bounds,
    /// Each operation's toolpath, in the setup's order.
    pub paths: Vec<Toolpath>,
    pub program: Program,
}

/// The setup's program, worked out from the model as it is now.
pub(crate) fn program(s: &mut Session, cmd: &str, setup: u32) -> Result<Posted> {
    let setup: Setup = store::with(s, cmd, |entry| {
        entry.project.setups.iter().find(|x| x.id == setup).cloned().ok_or_else(|| bad(cmd, format!("no setup {setup}")))
    })?;
    if setup.operations.is_empty() {
        return Err(bad(cmd, format!("{} has no operations", setup.name)));
    }
    let model = model_bounds(s);
    let stock = setup.stock.place(model).map_err(|e| bad(cmd, format!("the setup's stock can't be placed: {e}")))?;
    let origin = setup.origin.point(&stock);
    let mut paths = Vec::with_capacity(setup.operations.len());
    let mut safe_z = stock.max[2];
    for op in &setup.operations {
        safe_z = safe_z.max(stock.max[2] + op.kind.clearance());
        paths.push(ops::compute(s, cmd, op, stock.max[2])?);
    }
    let operations: Vec<PostOperation> =
        setup.operations.iter().zip(&paths).map(|(op, path)| PostOperation { name: &op.name, tool: &op.tool, path }).collect();
    let design = s.path.as_deref().and_then(|d| Path::new(d).file_stem()).and_then(|n| n.to_str()).unwrap_or("unsaved design").to_string();
    let title = format!("{design}, {}", setup.name);
    let notes = zero_notes(&setup.origin, origin);
    let program = post::grbl(&PostInput { title: &title, zero_notes: &notes, origin, safe_z, operations: &operations })
        .map_err(|e| bad(cmd, e.to_string()))?;
    Ok(Posted { setup, stock, paths, program })
}

pub(crate) fn post(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "machining.post";
    let params: PostParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let Posted { setup, paths, program, .. } = program(s, CMD, params.setup)?;
    let file = match (&params.path, s.path.as_deref()) {
        (Some(path), _) if !path.trim().is_empty() => PathBuf::from(path),
        (_, Some(design)) => default_file(Path::new(design), &setup.name).ok_or_else(|| bad(CMD, "the design's file name can't name a program"))?,
        _ => return Err(bad(CMD, "save the design first: the program is written beside it (or give `path`)")),
    };
    if program.text.len() > MAX_PROGRAM_BYTES {
        return Err(bad(CMD, "the program is too large to write"));
    }
    write(&file, &program.text).map_err(|e| bad(CMD, format!("could not write {}: {e}", file.display())))?;
    reply(
        CMD,
        PostReport {
            setup: setup.id,
            file: file.display().to_string(),
            lines: program.lines,
            operations: setup.operations.len(),
            tool_changes: program.tool_changes,
            minutes: paths.iter().map(|p| p.minutes).sum(),
            text: params.text.then_some(program.text),
        },
    )
}

/// Writes through a temporary file, so a failed write never leaves half a program.
fn write(file: &Path, text: &str) -> std::io::Result<()> {
    let tmp = file.with_extension("nc.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, file).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_is_named_after_the_design_and_setup() {
        let f = default_file(Path::new("/work/plate.solidcraft"), "Setup 1").expect("named");
        assert_eq!(f, Path::new("/work/plate-Setup-1.nc"));
        let f = default_file(Path::new("/work/plate.solidcraft"), "../../etc/passwd").expect("named");
        assert_eq!(f.parent(), Some(Path::new("/work")), "a setup name can't leave the folder");
        assert_eq!(default_file(Path::new("/work/plate.solidcraft"), "()").expect("named"), Path::new("/work/plate.nc"));
    }

    #[test]
    fn zero_notes_fit_a_grbl_comment_whole() {
        for corner in [OriginCorner::FrontLeft, OriginCorner::FrontRight, OriginCorner::BackLeft, OriginCorner::BackRight, OriginCorner::Centre] {
            for height in [OriginHeight::StockTop, OriginHeight::StockBottom] {
                for note in zero_notes(&WorkOrigin { corner, height }, [-12345.678, -12345.678, -12345.678]) {
                    assert_eq!(post::comment(&note), format!("({note})"), "cut short: {note}");
                }
            }
        }
    }
}
