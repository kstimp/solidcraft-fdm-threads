# Phase 2 facts (Step 0)

Sources: SolidCraft's plugin docs and WIT, as copied from the local SolidCraft install on 2026-12-19: `book/src/dev/plugins.md` (Writing a plugin), `docs/plugins.md`, `docs/plugin-runtime.md`, `docs/plugin-test-guide.md`, `crates/craft-plugin/README.md` and `crates/craft-plugin/wit/plugin.wit`. The WIT is vendored at `plugin/crate/wit/plugin.wit`.

## What SolidCraft expects

- **Package:** a folder named after the plugin `id` (zipped for install) holding `plugin.json` and one WebAssembly **component**. `tests/` is left out of the zip.
- **WIT:** package `craft:plugin@0.2.0`. A command plugin targets world `command-plugin` and exports `entry.execute(entry, params-json) -> result<json, plugin-error>`. Commands are called through `commands.run(id, args-json)`.
- **Toolchain:** Rust built for `wasm32-unknown-unknown`, then wrapped with `wasm-tools component new`. **No WASI** is linked; a component importing any `wasi:` interface is refused. Python (componentize-py) is therefore out: it needs WASI. JavaScript works through `jco componentize` with WASI features off.
- **Manifest:** `id`, `name`, `version`, `description`, `capabilities` (`commands@0.2`, plus `user-storage@0.1`, `storage@0.1`, `forms@0.1`, `ui@0.1`, `dialog@0.1`, `design@0.1` as needed) and `runtime` with `module`, `commands` (every command id called, exactly), `entries` (`name`, `effect: edit|read`, `input_schema`, optional `slots`, `host_ui`, `dialog_hook`), `limits` and `permissions`. Unknown fields are refused. Cap: 16 KiB per the plugin guide (the crate README says 128 KiB; we stay under 16).
- **Dialog:** SolidCraft draws the entry's form from `input_schema`. It supports `title`, `description`, `default`, `minimum`/`maximum`, `unit: "mm"`, `enum`/`oneOf` dropdowns, conditional fields (`x-solidcraft-visible-when`, ...), `x-solidcraft-field-order: "declared"` and `x-solidcraft-submit-label`. A plain array that isn't a selection field leaves Run off.
- **Selection fields:** an array with `"x-solidcraft-selection": {"version": 1, "accept": ["face"]}` takes viewport picks. The plugin receives `{"type": "face", "body": "Body1", "index": 3, "point": [x, y, z]}`.
- **Runs:** each run works on a scratch copy and is one undo step. A command error, trap or limit discards everything. A refused call poisons the run even if the guest catches it. A feature that fails to compute comes back in the command's reply with `error`, and the run is rejected unless it is fixed or removed.
- **Limits:** defaults are 10M fuel, 64 MiB, 256 host calls and 5 s guest time. Native command time doesn't count against the guest deadline.
- **Agents:** every entry is the tool `<plugin>.<entry>`. MCP arguments are checked against `input_schema`; direct `plugin.run` calls pass inputs through.
- **Re-editing:** there are no plugin-defined parametric features, and no replay on parameter changes. `forms@0.1` + `storage@0.1` let a plugin keep its own operation records in the design and reopen one through its normal form (`forms.open`), replacing its features on Apply.
- **Settings:** `user-storage@0.1` keeps per-user JSON outside designs (128 keys, 64 KiB).
- **Testing:** `solidcraft-cli plugin check <folder>` (no code runs) and `solidcraft-cli plugin test <folder> [--require-cases]`, which runs `tests/*.json` cases (`entry`, `params`, optional `design`, and `expect` with `error`, `message`, `reply`, `model`).

## Open questions answered

| Spec question | Answer |
|---|---|
| 3. Are plugin-made features re-editable through `plugin.edit`? | The features are ordinary native features. Re-editing as a plugin operation needs `storage@0.1` records and `forms@0.1` (Phase 2b). |
| 4. WIT world, manifest format, languages | Above. Rust; no WASI. |
| 5. Can an entry call other commands? | Yes, `commands.run`, limited to the ids listed in `runtime.commands`. |
| 6. Do threads follow document parameters? | No: expressions in designations are rejected, and plugins are not replayed on parameter changes. Hence `thread_refresh` (Phase 2b). |

## Decisions taken in Phase 2a

- **Rust**, world `command-plugin`. The planner (`plugin/crate/src/core.rs`) is pure Rust and is checked against the golden fixtures (`tests/fixtures/`) by `cargo test`. It is now the only implementation: the Python generator was retired, and the `fdm-threads` binary replaces its command line.
- **Face inputs are selection fields.** A pick's body name fills `bolt_body`/`nut_body`, so `thread_pair` runs `inspect.clearance` without extra inputs. Programs can pass `[{"type": "face", "point": [x, y, z]}]`.
- **`diameter` is optional** when the face is a pick. The plugin reads it with `model.faces`.
- **The fit table lives in user settings** (`user-storage@0.1`), not in document parameters. Parameters could never drive a thread, and `parameters.add` failing on an existing name would abort runs.
- **The coupon dialog** takes `clearance_start`, `clearance_step` and `count`, since a number list can't be drawn. Programs can still pass `clearances`.
- **wit-bindgen 0.64** is the first release I found that parses this WIT (`series-1` style names). 0.36 to 0.46 reject it.

## Checked in SolidCraft (solidcraft-cli 0.68.0, Windows)

`solidcraft-cli plugin check` is clean and `plugin test --require-cases` passes every case in `plugin/solidcraft-fdm-threads/tests/`.

1. **Entry names** must be lowercase letters, digits and dashes. The first build used `printed_thread` and failed the check, so the manifest names are `printed-thread`, `thread-pair`, `thread-coupon` and `thread-settings`. The planner keeps the generator's underscore names; `manifest::entry_name` and `core_name` translate. The menu shows one entry, `threads` ("FDM Threads"), with an `operation` choice and fields shown per operation through `x-solidcraft-visible-when`; the four task entries are `host_ui: false`, so they stay agent tools only. Where two operations' fields share a name but differ, the combined form prefixes them (`coupon_diameter`, `settings_pitch`); `manifest::split_combined` maps them back. A hidden field is not required and its key is not sent.
2. **Manifest fields** `updates`, `unit`, `x-solidcraft-submit-label`, `x-solidcraft-field-order` and the selection fields all pass the check.
3. **`model.faces`** replies `{"body", "faces": [{"index", "name", "surface_type", "cylinder": {"origin", "axis", "radius"}, ...}]}`. `face_diameter` reads `cylinder.radius` of the face with the pick's `index` (case `thread-auto-diameter`).
4. **A pick with only a point** (`[{"type": "face", "point": [...]}]`) is accepted (case `thread-point-pick`).
5. **A failed command discards the whole run, even when the guest catches it** (plugin-runtime.md: "a refused call, trap, invalid result or exceeded budget discards the transaction, including errors caught by the guest"). `inspect.clearance` is therefore not caught. Its `overlaps` and `unchecked` become warnings. With the bolt and nut modeled apart it runs inside the same transaction and the run commits (case `thread-pair-parts`).
6. **A bad nut face fails the pair run and leaves the design unchanged** (case `pair-bad-nut-face`: the run errors and no design is written).
7. **The coupon** builds 14 bodies (case `coupon-default`).
8. **`solid.hole`** takes `hand` but silently ignores `starts` (a `starts: 2` hole reports `starts: 1` in `model.threads`). Multi-start tapped holes are refused with an error on `starts`.
9. **`invalid-input`'s `reason` is the only text the user sees**, so the plugin writes it as `<field>: <reason>`.

Test designs for the cases are in `plugin/solidcraft-fdm-threads/tests/*.sc`, built from `plugin/test-designs/`.
