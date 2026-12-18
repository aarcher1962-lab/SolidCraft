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
  - Before the design's first save it lives in memory; the first save (or a Save As) writes it, from the card's frame hook `save_with_design`, but only if this session used CamCraft.
  - So there is no Save button. `machining.save` stays a command for scripts.
- **Ribbon**: "CamCraft" is a specialty tab after Weldments, hideable like Sheet Metal. Its label is the same in every language because it's a product name.
  - Two buttons: **Setup** (`machining.project`, opens the card; New Setup is inside it) and **Tool Library**.
  - Card refusals drop the engine's "invalid parameters for `cmd`:" prefix.
  - Text fields use SolidCraft's shared kit, which types in a monospace font; left as is (changing it is an upstream kit change).
- **English only**: CamCraft strings have no translations. `camcraft::english_only` exempts them from the two complete-catalog checks.
- **Stock** (bite 2): either the model's box plus margins (side, top, bottom), or a fixed block centred on the model in XY with its bottom on the model's bottom.
  - The model box is the union of the `bbox` of every body from `inspect.measure` (exact geometry).
  - A fixed block smaller than the model is refused.
- **Work origin** (bite 2): a stock corner or the centre, at the stock top or bottom. Default is front-left (-X, -Y) at the stock top.
  - Axes are the design's axes, with Z up. There's no rotated setup yet, and no picked-point origin yet.
- **Sidecar format 2** adds `stock` and `origin` per setup. Format 1 files load with the defaults.
- **Card edits**: dragging a length only updates a draft, which is sent on release. Each send writes the sidecar.
- **Viewport overlay**: while the card is open, the chosen setup's stock box (accent colour) and its work-zero axes (theme axis colours) are drawn. The hook is one line in `viewport.rs`.
- **Tool library** (bite 3): per user, not per design, at `<data dir>/CamCraft/tools.json`. On Windows that's `%LOCALAPPDATA%\SolidCraft\CamCraft\tools.json`.
  - Until the first change it is a starter kit for a 6040 in wood, and nothing is written.
  - An unreadable library file is never overwritten.
  - Tools are validated: sizes, flutes 1–12, stepdown ≤ flute length, stepover 1–100 % of the diameter, rpm ≤ 60,000, feeds ≤ 20,000 mm/min, V and point angles.
  - Operations will copy the tool they use into the project (bite 4), so library edits never change a saved toolpath.
- **GRBL 1.1f facts to respect in the post**:
  - No tool changes (M6).
  - No canned drilling cycles (G81–G89).
  - G2/G3 arcs are fine.
  - Units G21, plus G90/G17/G94.

## Bites
1. CamCraft tab, card, sidecar project, New Setup. *(done)*
2. Setup: stock and work origin. *(done)*
3. Tool library. *(done)*
4. 2D Contour with toolpath preview.
5. GRBL post (first air cut).
6. Pocket. 7. Drilling/boring. 8. Adaptive clearing. 9. Simulation.

## Build notes
- **Check the real app, not only tests.** The bite 1–3 tests read the ribbon table and passed while the real ribbon was fine, but the user's PC ran an old local `arlen` commit (6ce710c480, never pushed) because `git pull` stopped on the diverged branch. Ask for `git log -1 --oneline` when the app looks wrong.
- To see the app here: build `target/debug/solidcraft`, install `libxkbcommon-x11-0`, run it under `Xvfb :99` with `--sample --control PORT`, and drive it with `ui.handles` / `ui.click` / `ui.screenshot`.
- Keep one set of build flags. Each change of flags rebuilt ~1,300 crates (the debug app build took 57 min).
- On the user's PC, iterate with `cargo run --profile profiling -p solidcraft` (no thin LTO at the final link); use `--release` only for the final build.
- Windows "failed to remove file" at the end of a build: a SolidCraft window is still running the old exe.
- In the cloud container, a `cargo check -p solidcraft-ui-egui --tests` takes about 3 min, and `cargo test -p solidcraft-feature-machining` about 30 s.
- `target/debug/incremental` grew to 41 GB and filled the disk. Deleting it is safe; never run `cargo clean`.
