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

- **Rust**, world `command-plugin`. The planner (`plugin/crate/src/core.rs`) is pure Rust and is checked against the Python fixtures (`tests/fixtures/`) by `cargo test`.
- **Face inputs are selection fields.** A pick's body name fills `bolt_body`/`nut_body`, so `thread_pair` runs `inspect.clearance` without extra inputs. Programs can pass `[{"type": "face", "point": [x, y, z]}]`.
- **`diameter` is optional** when the face is a pick. The plugin reads it with `model.faces`.
- **The fit table lives in user settings** (`user-storage@0.1`), not in document parameters. Parameters could never drive a thread, and `parameters.add` failing on an existing name would abort runs.
- **The coupon dialog** takes `clearance_start`, `clearance_step` and `count`, since a number list can't be drawn. Programs can still pass `clearances`.
- **wit-bindgen 0.64** is the first release I found that parses this WIT (`series-1` style names). 0.36 to 0.46 reject it.

## Still to verify on a machine with SolidCraft

1. `solidcraft-cli plugin check plugin/solidcraft-fdm-threads` is clean, in particular for the `updates` field, `unit`, `x-solidcraft-submit-label` and the selection fields.
2. `solidcraft-cli plugin test plugin/solidcraft-fdm-threads` passes, and the coupon builds 14 bodies.
3. The `model.faces` reply shape, which `face_diameter` in `plugin/crate/src/guest.rs` parses on a guess.
4. Whether a pick given by a program without `body`/`index` (`[{"type": "face", "point": [...]}]`) passes the host's checks.
5. Whether a caught `inspect.clearance` error still poisons the run. If it does, `thread_pair` needs `check: false` and a separate clearance call.
6. Test cases that need a design: a shaft for `printed_thread`, and a bolt and nut for `thread_pair`. Make them with `solidcraft-cli run <script> --save tests/<name>.json` and reference them with `"design"`.
