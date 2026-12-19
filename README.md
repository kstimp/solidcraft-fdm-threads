# solidcraft-fdm-threads

FDM-printable threads (bolt, nut, tapped hole) for SolidCraft, with clearance set by named fits (`press`, `snug`, `free`) instead of hand-tuned numbers. It is a Claude Code plugin: a skill that tells an agent how to add printable threads, plus a Python batch generator (`make_thread_batch.py`) that people can also run by hand. The standard library is the only dependency (Python 3.10+).

## Install

As a Claude Code plugin:

```
/plugin install solidcraft-fdm-threads --marketplace kstimp/solidcraft-fdm-threads
```

Or use the generator on its own:

```bash
git clone https://github.com/kstimp/solidcraft-fdm-threads
cd solidcraft-fdm-threads/skills/printed-threads/scripts
python make_thread_batch.py schema
```

## SolidCraft plugin (Phase 2a, unverified in SolidCraft)

`plugin/` builds a native SolidCraft command plugin with the same entries as the generator: `printed_thread`, `thread_pair`, `thread_coupon` and `thread_settings`. They appear in SolidCraft's Plugins menu with a form, and as `solidcraft-fdm-threads.<entry>` tools for agents. Each run is one undo step.

What it adds over the generator:

- **Faces are viewport picks.** `diameter` is read from the picked face.
- **`thread_pair` runs its clearance check unasked:** the body names come from the picks.
- **Your fit table follows you between designs.** `thread_settings` keeps it in your user settings instead of document parameters.

Build it:

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-tools
plugin/build.sh --zip
```

Each CI run also builds the zip and uploads it as an artifact. Check, test and install it with SolidCraft:

```bash
solidcraft-cli plugin check plugin/solidcraft-fdm-threads
solidcraft-cli plugin test plugin/solidcraft-fdm-threads
```

Then use **Preferences › Plugins › Install plugin…** with `plugin/solidcraft-fdm-threads-<version>.zip`.

See [docs/phase2-facts.md](docs/phase2-facts.md) for what SolidCraft expects and what is still to verify.

## Layout

```
.claude-plugin/              plugin and marketplace manifests
skills/printed-threads/      SKILL.md (agent instructions)
  scripts/make_thread_batch.py   the generator
tests/                       unit tests (python -m unittest discover -s tests)
tests/fixtures/              golden generator outputs; the plugin must match them
examples/coupon.json         default 7-pair calibration coupon, ready for solidcraft-cli eval
plugin/crate/                the SolidCraft plugin's Rust source (cargo test checks parity)
plugin/solidcraft-fdm-threads/   the plugin package: plugin.json (generated) and tests/ cases
plugin/build.sh              builds the component, and the zip with --zip
docs/                        Phase 2 spec and facts
```

Verified against SolidCraft: see "Verified" below.

## Use

```bash
python make_thread_batch.py thread_pair --params '{"bolt_face":[10,0,5],"nut_face":[40,0,5],"diameter":20}'
python make_thread_batch.py printed_thread --params-file t.json -o batch.json        # result -> stdout
python make_thread_batch.py thread_coupon -o coupon.json --run --save coupon.sc     # calls solidcraft-cli eval
python make_thread_batch.py batch --params '[{"entry":"thread_pair","params":{...}}, ...]'   # one batch, one undo step
python make_thread_batch.py thread_settings --params '{"action":"update","snug":0.18}'      # writes thread_settings.json
python make_thread_batch.py schema                                                    # strict JSON schemas for agent tools
```

Flags: `--mode baked|expression`, `--no-params` (skip `parameters.add` when the parameters already exist), and `--settings FILE` (default `./thread_settings.json`).

From Python: `run_entry(entry, params, Settings(...))` returns `{"batch", "result"}`. `run_many([...])` returns a single combined batch.

Bad input raises `InputError` with `.field` set to the offending input. The CLI prints `{"error": {"field", "message"}}` and exits with code 2.

## Clearance model

Clearance `c` is applied to the diameter inside the custom designation: a bolt gets `Custom (d-c)xPxA` and a nut gets `Custom (d+c)xPxA`. This moves the major, minor and pitch diameters together, as the Fusion repos do. A snug pair (c = 0.2) therefore has a 0.4 mm diametral gap, or 0.2 mm radial.

- `baked` (default): the designation holds numbers, and the fit name goes into the feature name.
- `expression`: rejected by SolidCraft (see below); kept only so the error is explicit.

The diameters in `result` come from an ISO 68-1-style basic profile generalised to any angle: `H = P/(2·tan(a/2))`, `d2 = d − 0.75H`, `d1 = d − 1.25H`. Compare them with what SolidCraft reports for a modeled thread.

## Verified against SolidCraft (headless session, 2026-12-19)

- `Custom 19.8x3x80` on a 20 mm shaft: major 19.8 mm, root radius 8.7827 mm. That gives minor 17.5655 mm, matching `d - 1.25H`. The crest flat is 0.375 mm (P/8) and the root flat 0.75 mm (P/4), so the profile model in `profile()` is exact.
- `solid.thread` accepts `name`, `from` and `offset`. With `offset` set, `from` is also required. Joined shafts need `from` at the free end, or SolidCraft refuses (the head end is not free).
- `solid.hole`: `position`, `diameter`, `depth` (omit for through), `thread` (designation string) and `modeled` work. `diameter` must equal the thread minor diameter, floored to 3 decimals. Without `targets`, a through-all hole also cuts other bodies in line with it.
- `parameters.add` fails if the parameter already exists, so use `--no-params` on later runs. `parameters.change {name, expression}` replaces the guessed `parameters.set`.
- **Expressions in a designation are rejected** (`unknown custom thread`). Only `baked` mode works, and `--mode expression` now errors. Editing `thread_clearance_*` will not rebuild threads. Change the threads with `timeline.edit` instead.
- `solid.cylinder` takes `base`, `diameter`, `height`, `operation` and `body_name`. `solid.text` does not exist, so `labels="engrave"` is removed.
- `inspect.clearance` takes `bodies` (body names, not feature names). Use `bolt_body` and `nut_body` on `thread_pair` to emit it.
- **Phase matters.** A bolt (`Custom 19.8`, start z=0) in a nut (`Custom 20.2`, 8 mm tall) overlaps unless the helices are in phase. Overlap volume by nut-thread `offset`: 0 gives 134 mm3, 0.75 gives 95, 1.0 gives 68, 1.5 gives 31, 1.75 gives 41, 2.0 gives 72, 2.5 gives 123. At offset 1.25 the checker reports no overlap but aborts with "intersection loop is left open", so there is no positive confirmation yet. Before printing a seated pair, check it with a section screenshot or `measure`.
- The coupon (bolt head, shaft, nut blank, tapped hole) builds and the threads are created. `coupon.json` is the default 7-pair coupon. Each pair is separate and freely rotating, so phase does not matter.

## Still to do

- Confirm a seated pair is clear (see phase note). Try a larger clearance, or check the section visually in the app.
- Print `coupon.json`'s parts and write the clearances that work into `thread_settings`.

## Not done

The SolidCraft-native plugin (Phase 2: a Wasm component with a form for `plugin.edit`) is specified in [docs/phase2-spec.md](docs/phase2-spec.md); work starts with gathering facts about SolidCraft's plugin system. `tests/fixtures/` holds the golden outputs the plugin must match (regenerate with `python tests/make_fixtures.py`).

## Tests

```bash
python -m unittest discover -s tests -v
```

## Credits

The clearance-class approach follows [dans98/Fusion-360-FDM-threads](https://github.com/dans98/Fusion-360-FDM-threads) and [BalzGuenat/CustomThreads](https://github.com/BalzGuenat/CustomThreads). No code is taken from either.

## License

MIT. See [LICENSE](LICENSE).
