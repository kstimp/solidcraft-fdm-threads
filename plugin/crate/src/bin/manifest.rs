//! Prints plugin.json: `cargo run --bin manifest > ../solidcraft-fdm-threads/plugin.json`.
fn main() {
    print!("{}", solidcraft_fdm_threads::manifest::manifest_text());
}
