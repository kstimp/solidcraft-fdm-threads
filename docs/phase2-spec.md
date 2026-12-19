# Phase 2 spec: SolidCraft Wasm plugin

Status: v0.3. Step 0 is done ([phase2-facts.md](phase2-facts.md)). Phase 2a, the four entries as a Rust plugin, is built in `plugin/`, matches the Python fixtures, and passes SolidCraft's `plugin check` and `plugin test` (see phase2-facts.md, "Checked in SolidCraft"). Entry names use dashes (`printed-thread`), as SolidCraft requires. The menu shows them as one **FDM Threads** command with an operation choice; the four entries remain as agent tools. Phase 2b is the section 5 items still open: `thread_refresh`, re-editing through `forms@0.1` + `storage@0.1`, auto phase and `targets` on through holes.

Update: the Python generator (`make_thread_batch.py`) has since been retired. `plugin/crate/src/core.rs` is the only implementation; the `fdm-threads` binary (`plugin/crate/src/bin/fdm-threads.rs`) is its command line, and the fixtures are regenerated from Rust (`UPDATE_FIXTURES=1 cargo test --test fixtures`). References to the Python generator below are historical.

Read first: `README.md` (what was verified in Phase 0), `skills/printed-threads/scripts/make_thread_batch.py` (the reference behaviour), and `tests/fixtures/` (golden input/output pairs).

## 1. Goal

A SolidCraft plugin, installed with `plugin.install`, that offers the four entries from Phase 0 (`printed_thread`, `thread_pair`, `thread_coupon`, `thread_settings`) plus a new `thread_refresh`:

- **Agents** call them as tools with the same strict input schemas (`python make_thread_batch.py schema`).
- **People** use them through a form (`plugin.edit` / `ui.start`).
- **Output:** each run creates real timeline features (`solid.thread`, `solid.hole`, `solid.cylinder`), is one undo step, and returns the structured result the Python generator returns today.

## 2. Step 0: gather facts (do this first, change nothing)

Write everything to `docs/phase2-facts.md`, quoting WIT and manifest text in full rather than summarising it. Use `skill_reference` and `find_commands` with narrow queries ("plugin", "wit", "manifest", "component"). Look in the SolidCraft install folder for an SDK, `.wit` files or examples.

1. The full help and param schema for `plugin.check`, `plugin.inspect`, `plugin.install`, `plugin.run`, `plugin.edit`, `plugin.tools`, `plugin.grants`.
2. The WIT world(s) a plugin must target: package, world, imports, exports. Also the WASI version.
3. The manifest: file name, every field (entries of kind command/exporter/importer, permission grants, command groups, approval hash). Include an example if there is one.
4. A shipped example plugin, if any: language, layout, build command.
5. Supported languages and toolchains (Rust `cargo-component` / `wasm32-wasip2`, `componentize-py`, `jco`).
6. How a component calls SolidCraft commands, what a call returns (is `created` / `created_bodies` included?), and how an entry returns a result or an error.
7. How the form for `plugin.edit` is declared, and whether features the plugin created can be reopened through `plugin.edit` (open question 3).
8. Whether the plugin can read geometry: face radius and axis at a point, body names, whether a parameter exists. These decide which improvements in section 5 are possible.
9. The exact output of `plugin.check` on an empty folder.

**Gate:** stop and report to the user after Step 0. The language choice (section 3) and any spec changes need their OK.

## 3. Language choice

- **Use Python with `componentize-py`** if the WIT world supports it and a test build passes `plugin.check`. The generator's core (`validate`, `profile`, `overhang_deg`, `designation`, the entry builders) then stays one shared codebase. Only the host adapter (section 4) is new.
- **Otherwise use Rust with `cargo-component`.** Port the core one-for-one, and keep the Python generator as the reference implementation.

Either way, the plugin must match the fixtures exactly (section 7).

## 4. Architecture

```
plugin/
  manifest (format per Step 0)
  wit/                 SolidCraft's WIT, vendored at the version used
  src/
    core               validation table, geometry, command builders (= make_thread_batch.py logic)
    host               adapter: run a command list through the host import, collect created ids
    entries            the 5 entries: validate -> build -> (optionally read geometry) -> run -> result
    form               plugin.edit form definition
```

- **Core stays pure.** It builds the same `{"command", "params"}` list as Phase 0 and never calls the host. This is what keeps parity testable without SolidCraft.
- **Host adapter:** runs the list in order and stops at the first error, relying on `plugin.run` to discard the edits (spec principle: a failed run leaves the design unchanged). It sends `expected_design {document_id, revision}` where the API supports it.
- **Validate everything before the first host call.** Bad input must never leave a half-built design.
- **Results** use the Phase 0 shape, plus the ids SolidCraft returns (`created`, `created_bodies`) under `ids`.

## 5. Improvements over Phase 0 (each only if Step 0 shows it is possible)

Order these by value, and skip any that depend on a missing host capability:

1. **Idempotent parameters:** check whether `thread_clearance_*` etc. exist before `parameters.add`. This removes the `--no-params` gotcha.
2. **Auto diameter:** read the cylinder radius at `face`, which makes `diameter` optional as the original spec intended. Error if the face is not cylindrical.
3. **Auto body names for `thread_pair`:** take them from the faces, so the `inspect.clearance` step is always emitted.
4. **Auto phase for a seated pair:** set the nut's `from` and `offset` so the nut helix lines up with the bolt helix: `offset = (axial distance from the bolt thread start to the nut thread start) mod lead`. Verify with `inspect.clearance`. If it aborts with "intersection loop is left open", report that in `warnings`; don't treat it as a pass.
5. **`thread_refresh` entry:** this is the replacement for acceptance criterion 2, since expression designations are rejected. It finds every feature this plugin created, reads its fit (from stored plugin data if the API allows, otherwise from the feature name: `press|snug|free` or `c<value>`), and re-applies the current `thread_clearance_*` values through `timeline.edit` or the plugin's own re-edit path. Its inputs are `fit` (optional filter) and `dry_run` (default true). It returns the list of features with their old and new designations.
6. **Through holes without collateral damage:** pass `targets` to `solid.hole` with the nut body, so a through hole doesn't cut other bodies in line with it.

## 6. Manifest and permissions

- **Request only these command groups:** thread, hole, parameters, inspect, plus whatever group `solid.cylinder` belongs to (coupon only) and `timeline` if `thread_refresh` needs it. No folders, memory or input_folder.
- **Name and version:** `solidcraft-fdm-threads`, version in step with `.claude-plugin/plugin.json` (currently 0.1.0).
- **Entry descriptions:** reuse the one-line descriptions from `SKILL.md` so agents get the same guidance.

## 7. Testing

1. **Parity (no SolidCraft needed):** for every file in `tests/fixtures/`, feed `params` and `settings` to the plugin's core and compare the command list with `batch` and the result with `result`, field for field. Error fixtures must produce an error with the same `field`. Regenerate fixtures only with `UPDATE_FIXTURES=1 cargo test --test fixtures`, and only when the planner changes on purpose.
2. **Packaging:** `plugin.check` clean, then `plugin.inspect` (review the requested grants), then `plugin.install` as a dry run first.
3. **Live acceptance**, in a scratch design (never the user's own designs), from the original spec section 8:
   - One `thread_pair` call with only required inputs makes an M20-class bolt and nut, and `inspect.clearance` reports no overlap. If phase handling can't get a clean pass, record exactly what happened.
   - Changing `thread_clearance_snug` and then running `thread_refresh` updates all snug threads.
   - A person can reopen a created thread through the form and change pitch, angle or fit. If SolidCraft only allows reopening the plugin's operation record, document that.
   - Every entry returns the result shape and a clear error naming the bad input.
   - A run that fails partway (for example, a bad `face` on the second thread of a pair) leaves the design unchanged and counts as one undo step.

## 8. Deliverables

- `plugin/` source, build script or instructions, and the built component, if the user wants the binary committed. Ask them.
- `docs/phase2-facts.md` (Step 0).
- Parity tests runnable in CI. Add a job to `.github/workflows/test.yml` only if the toolchain installs on `ubuntu-latest`.
- A README section on installing and using the SolidCraft plugin.
- `SKILL.md` updated to prefer the plugin entries when the plugin is installed, with the generator as the fallback.

## 9. Working rules

- Work on a branch `phase2` and push it. The user decides when to merge to `main`.
- Never touch the user's real designs; use a scratch document.
- Prefer facts from SolidCraft over this spec. Where they conflict, follow SolidCraft and note the change in `docs/phase2-facts.md`.
- Report back to the user at the Step 0 gate and at the end with: what works, what's confirmed or corrected, what's blocked, and the acceptance results.
