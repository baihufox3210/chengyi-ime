# Changelog

## 1.12.0 — 2026-12-30

### Performance

- Reuse syllable boundaries and dynamic programming results for unchanged input when typing or deleting keys.
- Cache decoding results and reduce temporary allocations during candidate selection and typo correction.

### Fixes

- Turning off the language model now clears its pending suggestion immediately. Tab can no longer accept stale text, and late predictions are discarded even after the model is turned back on.
- Default Cargo builds now use the same x86-64 instruction baseline as release packages, preventing crashes on older CPUs when loading the model. If you previously built with the llama feature, run `cargo clean -p llama-cpp-sys-2` once before rebuilding.

### Maintenance

- Split candidate generation, composition, prediction, daemon data loading, history handling and CLI commands into smaller modules.
- Add regression tests for incremental segmentation, decoding and prediction cancellation.

[Compare with 1.11.0](https://github.com/baihufox3210/chengyi-ime/compare/v1.11.0...v1.12.0)
