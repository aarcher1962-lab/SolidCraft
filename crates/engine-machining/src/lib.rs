//! CamCraft's commands (`machining.*`). The CAM project lives beside the design in its sidecar
//! file ([`solidcraft_feature_machining::sidecar_path`]), never in the design, so SolidCraft's
//! design format and undo history are untouched: these commands change no design data.
//!
//! The project of each open design is kept in [`store`], keyed by the session, and written to
//! the sidecar after every change once the design has been saved somewhere.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_engine::cmd::CommandSpec;
use solidcraft_engine::params::bad;
use solidcraft_engine::schema::{TypedContract, output_schema_for};
use solidcraft_engine::{Result, Session};
use solidcraft_feature_machining::Project;

pub mod store;

const PROJECT_CONTRACT: TypedContract<ProjectParams> = TypedContract::new();
const SAVE_CONTRACT: TypedContract<SaveParams> = TypedContract::new();
const SETUP_ADD_CONTRACT: TypedContract<SetupAddParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("machining.project", "CamCraft Project", solidcraft_engine::checked!("machining.project", project))
        .icon("list")
        .read_only()
        .noundo()
        .doc_only()
        .contract(&PROJECT_CONTRACT)
        .output(output_schema_for::<ProjectReport>)
        .params("→ the design's CamCraft project: setups, the sidecar file it is kept in (sidecar?) and whether it is written (saved)"),
    CommandSpec::new("machining.save", "Save CamCraft Project", solidcraft_engine::checked!("machining.save", save))
        .icon("save")
        .read_only()
        .noundo()
        .doc_only()
        .contract(&SAVE_CONTRACT)
        .output(output_schema_for::<ProjectReport>)
        .params("→ writes the CamCraft project beside the design (`<design>.camcraft.json`); refused until the design is saved"),
    CommandSpec::new("machining.setup.add", "New Setup", solidcraft_engine::checked!("machining.setup.add", setup_add))
        .icon("new")
        .read_only()
        .noundo()
        .doc_only()
        .contract(&SETUP_ADD_CONTRACT)
        .output(output_schema_for::<SetupAdded>)
        .params("name? (default Setup N) → setup (its id), project"),
];

/// `machining.project` takes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectParams {}

/// `machining.save` takes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveParams {}

/// `machining.setup.add`'s parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetupAddParams {
    /// The setup's name; blank or missing gives "Setup N".
    #[serde(default)]
    pub name: Option<String>,
}

/// A setup as commands report it.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SetupReport {
    pub id: u32,
    pub name: String,
}

/// The project as commands report it.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ProjectReport {
    pub setups: Vec<SetupReport>,
    /// The sidecar file the project is kept in; missing until the design is saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidecar: Option<String>,
    /// The sidecar holds every change.
    pub saved: bool,
}

/// What `machining.setup.add` returns.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SetupAdded {
    pub setup: u32,
    pub project: ProjectReport,
}

/// The report of a project kept in `entry`.
pub fn report(entry: &store::Entry) -> ProjectReport {
    ProjectReport {
        setups: entry.project.setups.iter().map(|s| SetupReport { id: s.id, name: s.name.clone() }).collect(),
        sidecar: entry.sidecar.as_ref().map(|p| p.display().to_string()),
        saved: !entry.dirty,
    }
}

fn reply<T: Serialize>(cmd: &str, value: T) -> Result<Value> {
    serde_json::to_value(value).map_err(|e| bad(cmd, e.to_string()))
}

fn project(s: &mut Session, _p: &Value) -> Result<Value> {
    let r = store::with(s, "machining.project", |entry| Ok(report(entry)))?;
    reply("machining.project", r)
}

fn save(s: &mut Session, _p: &Value) -> Result<Value> {
    const CMD: &str = "machining.save";
    let r = store::with(s, CMD, |entry| {
        if entry.sidecar.is_none() {
            return Err(bad(CMD, "save the design first: the CamCraft project is kept beside it"));
        }
        store::write(entry, CMD)?;
        Ok(report(entry))
    })?;
    reply(CMD, r)
}

fn setup_add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "machining.setup.add";
    let name = match p.get("name") {
        None | Some(Value::Null) => None,
        Some(Value::String(n)) => Some(n.clone()),
        Some(_) => return Err(bad(CMD, "`name` must be text")),
    };
    let r = store::edit(s, CMD, |project: &mut Project| project.add_setup(name.as_deref()).map_err(|e| bad(CMD, e.to_string())))?;
    let (setup, project) = r;
    reply(CMD, SetupAdded { setup, project })
}
