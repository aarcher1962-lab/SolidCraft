# CamCraft notes (fork-only, `arlen` branch)

A 2.5D CAM workspace for a 6040 router on GRBL 1.1f. These are short working notes, not a design doc.

## Where things live
- `crates/feature-machining`: the project model and toolpath maths on plain values. No UI, no kernel.
- `crates/engine-machining`: the `machining.*` commands and the per-design project store.
- `crates/ui-egui/src/camcraft/`: the CamCraft ribbon tab's card.
- `assets/locales/pending/camcraft.json`: every CamCraft string.
- Upstream files touched, with a few lines each:
  - `Cargo.toml` and `crates/engine-app` (install the family)
  - `crates/engine/src/cmd/mod.rs` (the `machining` family key)
  - `xtask/src/layers.rs`
  - `crates/ui-egui/src/{lib.rs, workspace.rs, command_help.rs}`

## Decisions
- **Crate names**: `feature-machining` and `engine-machining`, so they can't collide with upstream's planned CamCraft or its `feature-cam` / `engine-cam` (lift cams).
- **Toolpath maths in `feature-machining`, not `solidcore/`**: this deliberately breaks the upstream layering rule, to keep the fork separate.
- **Sidecar file, not the design file**: the project is saved as `<design stem>.camcraft.json` beside the design.
  - SolidCraft's design format and undo are untouched.
  - CAM commands are `read_only` + `noundo` as far as the design is concerned.
  - A sidecar that exists but can't be read is never overwritten. Commands refuse until it is fixed.
  - A sidecar from a newer format is refused, not half-read.
- **Project store**: kept in memory per session `uid`.
  - Once the design has a path, it is written after every change.
  - Before the design's first save it lives in memory; the first save takes it along.
- **Ribbon**: "CamCraft" is a tab at the end of the design tabs. Its label is the same in every language because it's a product name.
- **GRBL 1.1f facts to respect in the post**:
  - No tool changes (M6).
  - No canned drilling cycles (G81–G89).
  - G2/G3 arcs are fine.
  - Units G21, plus G90/G17/G94.

## Bites
1. CamCraft tab, card, sidecar project, New Setup. *(done)*
2. Setup: stock and work origin.
3. Tool library.
4. 2D Contour with toolpath preview.
5. GRBL post (first air cut).
6. Pocket. 7. Drilling/boring. 8. Adaptive clearing. 9. Simulation.
