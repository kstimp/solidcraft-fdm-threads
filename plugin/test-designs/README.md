# Test designs

Command scripts for the designs that `plugin/solidcraft-fdm-threads/tests/*.json` cases open. Rebuild them with:

```bash
solidcraft-cli run plugin/test-designs/shaft.json --save plugin/solidcraft-fdm-threads/tests/shaft.sc
solidcraft-cli run plugin/test-designs/pair.json --save plugin/solidcraft-fdm-threads/tests/pair.sc
solidcraft-cli run plugin/test-designs/tilted-shaft.json --save plugin/solidcraft-fdm-threads/tests/tilted-shaft.sc
solidcraft-cli run plugin/test-designs/seated-pair.json --save plugin/solidcraft-fdm-threads/tests/seated-pair.sc
solidcraft-cli run plugin/test-designs/blind-pair.json --save plugin/solidcraft-fdm-threads/tests/blind-pair.sc
```

- `shaft.sc`: body `Shaft`, a 20 mm × 20 mm cylinder at the origin. Its side face is index 0.
- `pair.sc`: body `Bolt`, a 20 mm × 20 mm cylinder at the origin, and body `Nut`, a 30 mm × 10 mm ring with a 20 mm bore at x = 40.
- `tilted-shaft.sc`: body `Spindle`, a 20 mm × 20 mm cylinder tilted 20° from Z toward +Y. Its side face is index 0.
- `seated-pair.sc`: coaxial seated pair: body `Bolt` (20 mm × 20 mm, z = 0..20) and body `Nut` (30 mm × 10 mm ring with 20 mm bore, z = 5..15).
- `blind-pair.sc`: body `Bolt` (20 mm × 20 mm at the origin) and body `Block` (30 mm × 25 mm solid blank at x = 40) for blind tapped-hole tests.
