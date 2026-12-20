---
name: printed-threads
description: Add FDM-printable threads (bolt, nut, tapped hole, threaded boss) in SolidCraft with clearance set by named fits (press, snug, free). Use when a design needs threads that will be 3D printed.
---

# Printed threads

Threads for FDM printing need coarse pitch, steep flanks and clearance. Don't use standard ISO metric threads (M8x1.25 and so on): they print poorly.

## Which entry

| Need | Entry |
|---|---|
| One thread on an existing shaft or bore | `printed_thread` |
| Matching bolt and nut, or bolt and tapped hole | `thread_pair` (preferred: the two parts always match) |
| Tune clearances for a printer or material | `thread_coupon`, print it, then `thread_settings` |
| Read or change the fit values | `thread_settings` |

If the SolidCraft plugin `solidcraft-fdm-threads` is installed, call its tools (`solidcraft-fdm-threads.printed-thread`, `.thread-pair`, `.thread-coupon`, `.thread-settings`; dashes, not underscores):

1. Fetch the `approval` hash with `call_command {"id": "plugin.tools", "params": {"name": "solidcraft-fdm-threads.printed-thread"}}`.
2. Call the tool with `approval` and the entry's inputs nested inside an inner `"params"` object (fields placed flat alongside `approval` are ignored by SolidCraft):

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

Faces can be standard picks (`[{"type": "face", "body": ..., "index": ..., "point": [x, y, z]}]`), `selection.get` items, `"Body/FaceName"` refs (`"Shaft/F1:side"`), or read from the active viewport selection with `"use_selection": true`. `diameter` is optional when `body` + `index`, a face ref, or `use_selection` is given. Each call is one undo step. To preview without modifying the design, pass `"plan_only": true` — the tool validates inputs, reads face diameters and returns the planned `commands` array, which you can execute inside SolidCraft's `batch` with `"dry_run": true` to test clearance and roll back in one step.

Headless, a `solidcraft-cli` script can run the plugin package folder too: `plugin.inspect {"path": DIR}` returns an `approval` hash, then `plugin.run {"path": DIR, "approval": HASH, "entry": "thread-coupon", "params": {...}}`.

Otherwise build a command batch with the `fdm-threads` generator, the plugin's own planner as a command-line tool. It needs Rust (rustup); the first run compiles it:

```
cargo run -q --release --manifest-path <this skill's folder>/../../plugin/crate/Cargo.toml --bin fdm-threads -- <entry> --params '<json>'
```

It prints `{batch, result}`, or with `-o FILE` writes the batch and prints `result`; `--run` then passes it to `solidcraft-cli eval` (`--save design.sc` to keep it). `batch --params '[{"entry", "params"}, ...]'` makes one batch of several entries, and `schema` prints the input schemas. Bad input prints `{"error": {"field", "message"}}` and exits 2. Use `result` to check the output.

## Defaults

- Profile: custom symmetric V at 80° included angle. Allowed range is 60 to 90°.
- Pitch: 3 mm. Keep pitch at 2 mm or more on a 0.4 mm nozzle (the minimum is 5x the nozzle).
- Fit: `snug`. Clearance per part, applied to the diameter: press 0.10, snug 0.20, free 0.30 mm. A bolt and nut at `snug` leave a 0.4 mm diametral gap in total.
- Starts: 1. Use 2 to 4 only for fast-travel threads. Lead = starts × pitch.
- Tip: chamfered start on external threads, none on internal.

## Gotchas

- Always use `modeled: true`. A cosmetic thread prints as a plain cylinder. The plugin and the generator always set it.
- Print orientation decides flank overhang: 90 − |angle/2 − φ|, where φ is the angle between the thread axis and the build axis. With the axis vertical, 80° gives 50° (OK), 60° gives 60° (marginal), and Tr/Acme (30°) gives 75° (poor). Both `print_axis` and `thread_axis` accept `"X"`, `"Y"`, `"Z"` or an `[x, y, z]` vector; with a pick that has `body` and `index`, the plugin defaults `thread_axis` to the picked cylinder's axis so you only need to set `print_axis`.
- The generator can't read face sizes, so pass `diameter`. The plugin reads it from a pick that has `body` and `index`.
- On a blind tapped hole, set `to_bottom: true` (for `printed_thread`), or leave 1–2 pitches between `length` and `depth` in `thread_pair` so the bolt tip does not bottom out (`thread_pair` warns when bottom clearance is under 1 pitch). On partial bores (`length` or `offset`), pass `relief: true` to cut the untapped section to `diameter + 2 × clearance` (cylinder cut on a bore, counterbore on `hole_position`) so a plain bolt shank clears it.
- Name features uniquely. Read `created` / `created_bodies` from SolidCraft replies rather than counting ids.
- The generator's `thread_pair` only emits the `inspect.clearance` step when you pass `bolt_body` and `nut_body` (body names, not feature names). The plugin takes them from the picks.
- On coaxial `thread_pair` picks (`bolt_face` and `nut_face` with `body` and `index`), `align_phase: true` (the default) computes the axial start offset so bolt crests sit centred in nut grooves and `inspect.clearance` passes with zero overlap (reported in `phase_shift_mm` / `phase_aligned_part`). With the generator or `align_phase: false`, model parts apart for a clean check or set `from` + `offset` manually.
- Tapped holes take one start (`solid.hole` ignores `starts`); `starts > 1` with `hole_position` is refused. Thread a nut bore instead.
- `solid.hole` without `targets` cuts every body in line with a through hole. Keep other bodies out of its path.
- The fit table lives in user settings (the plugin) or `./thread_settings.json` (the generator, `--settings` to change), not in document parameters: SolidCraft rejects expressions in a designation, so changing a fit does **not** rebuild existing threads. Re-run the entry or use `timeline.edit`.
- Use `find_commands` with a narrow query. The unfiltered list is over 100 KB.
