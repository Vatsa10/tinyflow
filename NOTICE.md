# Third-party work in TinyFlow

- **tinyasr** by dkaraush (https://github.com/dkaraush/tinyasr), Apache-2.0: the speech recognizer, the language
  identifier tinylid, and the paragraph model tinypar. Source in `vendor/tinyasr` (commit
  c2e03f26442ab2e4b9e14c3919a85eede2f86d84); the model files the build downloads come from the same commit. The
  models were trained mainly on YODAS v3 (ESPnet, CC BY 3.0).
- **Silero VAD** (https://github.com/snakers4/silero-vad), MIT: voice activity detection, shipped with tinyasr's
  models.
- **tlottie** by dkaraush (https://github.com/dkaraush/tlottie), MIT: renders the overlay's animations. Source in
  `vendor/tlottie` (commit b6488610e87b568b58786af51c06d6c81acc57e1).
- **objc2** and its framework crates (MIT / Apache-2.0 / Zlib), **serde**, **serde_json**, **flate2** (MIT or
  Apache-2.0): Rust libraries the app is built with.
- Test recordings: see `crates/core/tests/data/README.md`.

Changes to the vendored sources: the `crate-type` line of each `Cargo.toml`, set to `["rlib"]` (TinyFlow links
both as ordinary Rust libraries; the C libraries they can also build are not needed), and in tinyasr the function
`Models::try_lang` (`src/lib.rs`), added to compare recognizers on the same audio, and `Model::third_digits`
(`src/model.rs`), added to restore a digit the decoder drops (1999 written as 199).

The interface follows Emil Kowalski's published design-engineering guidance (https://github.com/emilkowalski/skills)
for its motion and materials. Hex (https://github.com/anomalyco/hex) was studied for how a mature dictation app
handles the keyboard and the clipboard; no code was taken from it.
