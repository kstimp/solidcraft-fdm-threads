# solidcraft-fdm-threads

FDM-printable threads for [SolidCraft](https://github.com/tangency-labs/solidcraft): bolts, nuts and tapped holes with clearance set by named fits (`press`, `snug`, `free`) instead of hand-tuned numbers, plus a calibration coupon to tune those fits to your printer.

It comes in two forms that share the same inputs and produce the same geometry:

- **A SolidCraft plugin.** One **FDM Threads** command on the Model ribbon, with a form, and tools for agents. Faces are picked in the viewport, and the diameter is read from the pick.
- **A Claude Code skill with a command-line generator** (`fdm-threads`). It builds SolidCraft command batches for `solidcraft-cli` or an agent with the plugin's own planner, compiled for your machine. It needs Rust.

## Install the SolidCraft plugin

In SolidCraft, open **Preferences › Plugins › Install from URL…**, enter `kstimp/solidcraft-fdm-threads`, choose **Review package**, then **Install**. The plugin asks for no folders, command groups or extra limits.

Or download `solidcraft-fdm-threads-<version>.zip` from the [latest release](https://github.com/kstimp/solidcraft-fdm-threads/releases/latest) and use **Install plugin…** on the same page.

The plugin adds one command, **FDM Threads**, to the Model ribbon. Its form starts with an **Operation** choice, and shows only the fields for that operation:

| Operation | What it does |
|---|---|
| Thread a face | Threads one picked shaft or bore. |
| Bolt and nut | Threads a matching bolt and nut (or a bolt and a new tapped hole) in one step, then runs a clearance check between them. |
| Calibration coupon | Builds a calibration coupon: bolt and nut pairs at a range of clearances. |
| Fit settings | Reads or changes your fit table (press, snug and free clearances, default pitch and angle). It is kept in your user settings, so it follows you between designs. |

Each run is one undo step. If any step fails, the design is left unchanged.

Agents get one tool per operation, so each tool's inputs are exactly that operation's: `solidcraft-fdm-threads.printed-thread`, `.thread-pair`, `.thread-coupon` and `.thread-settings`. These don't appear in the menu.

To call a plugin tool through SolidCraft's `call_command`, first fetch its `approval` hash with `plugin.tools {"name": "solidcraft-fdm-threads.<entry>"}`, then pass the entry's inputs inside an inner `"params"` object alongside `"approval"` (fields placed flat beside `"approval"` are dropped by SolidCraft):

```json
{
  "id": "solidcraft-fdm-threads.printed-thread",
  "params": {
    "approval": "<hash from plugin.tools>",
    "params": {
      "face": [{"type": "face", "body": "Shaft", "index": 0, "point": [10, 0, 10]}],
      "kind": "external"
    }
  }
}
```

A face is given as a pick, `[{"type": "face", "body": "Shaft", "index": 0, "point": [x, y, z]}]`, a `selection.get` face item, or a `"Body/FaceName"` reference (e.g. `"Shaft/F1:side"`). `body` and `index` are optional; with them (or a `"Body/FaceName"` reference), `diameter` can be left out and is read from the face. You can also omit the face pick and pass `"use_selection": true` to read the current SolidCraft selection (`selection.get`). Pass `"plan_only": true` on `printed-thread`, `thread-pair` or `thread-coupon` to validate, read face geometry and return the planned SolidCraft `commands` without modifying the design — you can then pass `commands` directly to SolidCraft's `batch` with `dry_run: true` to preview and roll back in one step.

## Install the Claude Code skill

```
/plugin marketplace add kstimp/solidcraft-fdm-threads
/plugin install solidcraft-fdm-threads@solidcraft-fdm-threads
```

The skill tells an agent which entry to use and the gotchas below. It prefers the SolidCraft plugin's tools when the plugin is installed and falls back to the generator.

## Use the generator

Build it once with `cargo build --release --manifest-path plugin/crate/Cargo.toml --bin fdm-threads` (the binary lands in `plugin/crate/target/release/`), or prefix each call with `cargo run -q --release --manifest-path plugin/crate/Cargo.toml --bin fdm-threads --`.

```bash
fdm-threads thread_pair --params '{"bolt_face":[10,0,5],"nut_face":[40,0,5],"diameter":20}'
fdm-threads printed_thread --params-file t.json -o batch.json        # result -> stdout
fdm-threads thread_coupon -o coupon.json --run --save coupon.sc      # solidcraft-cli run ... --save
fdm-threads batch --params '[{"entry":"thread_pair","params":{...}}, ...]'   # one batch, one undo step
fdm-threads thread_settings --params '{"action":"update","snug":0.18}'      # writes thread_settings.json
fdm-threads schema                                                    # each entry's JSON input schema
```

- `--run` passes the batch to `solidcraft-cli eval`, or to `solidcraft-cli run --save FILE` with `--save`. `--cli EXE` picks another `solidcraft-cli`.
- `--settings FILE` sets the fit table file (default `./thread_settings.json`, used if present).
- Entry names take underscores or the plugin's dashes. Faces are `[x, y, z]` points, or picks with a `point`, and `diameter` is required since the generator can't read the model.
- The batch never touches document parameters; fits come from the settings file, as the plugin keeps them in user settings.

Bad input prints `{"error": {"field", "message"}}` and exits with code 2.

`examples/coupon.json` is the default 7-pair coupon, ready for `solidcraft-cli run examples/coupon.json --out coupon.3mf`.

## Calibrate your fits

1. Make the coupon: **FDM Threads › Calibration coupon**, or `examples/coupon.json`. The default has 7 pairs at clearances 0.05 to 0.35 mm, each pair labelled in its feature names.
2. Print it, and find the tightest pair that turns by hand.
3. Use that clearance as `snug`, one step tighter as `press`, and two steps looser as `free`, through **FDM Threads › Fit settings** (or `fdm-threads thread_settings`).

## How the threads are made

- **Profile:** a custom symmetric V, 80° included angle and 3 mm pitch by default. The diameters in each result follow the ISO 68-1 basic profile generalised to any angle: `H = P/(2·tan(a/2))`, pitch diameter `d − 0.75H`, minor diameter `d − 1.25H`, crest flat P/8 and root flat P/4. SolidCraft models exactly these (measured on `Custom 19.8x3x80`: minor 17.5655 mm, crest 0.375 mm, root 0.75 mm).
- **Clearance:** `c` is applied to each part's diameter in the thread designation: a bolt gets `Custom (d−c)xPxA` and a nut `Custom (d+c)xPxA`. This moves the major, minor and pitch diameters together. A snug pair (c = 0.2) therefore has a 0.4 mm diametral gap.
- **Threads are always modeled** (`modeled: true`). A cosmetic thread would print as a plain cylinder.
- **Tapped holes** are drilled at the thread's minor diameter, the only size SolidCraft accepts for a modeled tapped hole. Pass `relief: true` on a partial bore (`length` or `offset`) to relieve the untapped section to `diameter + 2 × clearance` so a plain bolt shank clears it; on blind holes (`hole_position` + `depth`), `thread-pair` warns when the bolt leaves less than 1 pitch of bottom clearance.

## Limitations

- **Threads don't follow parameters.** SolidCraft rejects expressions inside a thread designation, so changing a fit later doesn't rebuild existing threads. Run the entry again, or change the thread with `timeline.edit`.
- **A bolt modeled inside its nut:** with `align_phase: true` (the default on **Bolt and nut**), the plugin reads both coaxial cylinders and shifts one helix with `from` + `offset` so the bolt's crests sit centred in the nut's grooves (`phase_shift_mm` and `phase_aligned_part` are reported in the reply). When using the generator without model geometry or with `align_phase: false`, the two helices are placed independently and `inspect.clearance` reports an overlap unless they happen to be in phase.
- **Tapped holes have one start.** SolidCraft's `solid.hole` ignores `starts`, so a multi-start tapped hole is refused. Thread a nut bore (`nut_face`) instead.
- **Through holes cut everything in their path.** Keep other bodies out of a through tapped hole's line.

## Development

```
.claude-plugin/                  Claude Code plugin and marketplace manifests
skills/printed-threads/          SKILL.md: the skill that tells an agent how to use the plugin or the generator
tests/fixtures/                  golden inputs and outputs the planner must reproduce
plugin/crate/                    the Rust source: the planner, the plugin component and the fdm-threads generator
plugin/solidcraft-fdm-threads/   the plugin package: plugin.json (generated) and tests/ (SolidCraft test cases)
plugin/test-designs/             scripts that rebuild the designs the test cases open
plugin/build.sh                  builds the component, and the zip with --zip
docs/                            the plugin's design notes and SolidCraft plugin API facts
```

The plugin needs Rust and `wasm-tools`. `plugin/crate/rust-toolchain.toml` pins the toolchain and the `wasm32-unknown-unknown` target, so rustup installs them on first build. Get `wasm-tools` with `cargo install wasm-tools --locked`, or on Windows put `wasm-tools.exe` from its [release zip](https://github.com/bytecodealliance/wasm-tools/releases/latest) in `%USERPROFILE%\.cargo\bin`. The build needs no `zip` tool; it runs in Git Bash on Windows.

On Windows without Visual Studio's C++ build tools, use rustup's GNU host so `stable` resolves to it: `rustup set default-host x86_64-pc-windows-gnu`.

```bash
plugin/build.sh --zip                                        # runs cargo test, builds the component and the zip
solidcraft-cli plugin check plugin/solidcraft-fdm-threads
solidcraft-cli plugin test plugin/solidcraft-fdm-threads --require-cases
```

`cargo test` (in `plugin/crate`) runs the planner's tests, the `fdm-threads` command line, and the golden fixtures in `tests/fixtures/`, which the planner must reproduce exactly. They began as outputs of the original Python generator. To add a fixture, write a file with `entry`, `params` and `settings`; when the output changes on purpose, regenerate them with `UPDATE_FIXTURES=1 cargo test --test fixtures` and review the diff. CI builds and tests the plugin zip on every push. Pushing a `v*` tag publishes a GitHub release with the zip, which is what SolidCraft's **Install from URL** downloads.

To release, set the new version in `plugin/crate/Cargo.toml`, `.claude-plugin/plugin.json` and `solidcraft-workshop.json` (its `version` and the package asset's file name), rebuild, merge to `main`, then push the tag. The release workflow refuses a tag that disagrees with any of them. The [SolidCraft Workshop](https://workshop.solidcraft.io) reads `solidcraft-workshop.json` from `main` and lists each new release on its own within about 30 minutes.

## Credits

The clearance-class approach follows [dans98/Fusion-360-FDM-threads](https://github.com/dans98/Fusion-360-FDM-threads) and [BalzGuenat/CustomThreads](https://github.com/BalzGuenat/CustomThreads). No code is taken from either.

## License

MIT. See [LICENSE](LICENSE).
