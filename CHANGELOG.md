# Changelog

## 0.2.0 — 2026-12-16

- Track moonrun `0.1.20261207` (moon `454d7df`) and the MoonBit 1.0 RC2 toolchain.
  Keep the external async comparison at 0.22.7.
- For `--test-args`, use the RC2 file and half-open range syntax, for example
  `main_test.mbt:0-2,4-5` for tests 0, 1 and 4. A leading `@file` reads
  UTF-8, shell-quoted runner arguments. Guest arguments stay literal.
- Preserve unread stdin between child processes and implement the environment
  and directory-relative file operations used by RC2 guests.
- Compare the same Wasm across Node 24 and 26, Deno 2.9.9 and Bun 1.4.5.
  The [runtime differences](docs/divergences.md) include cross-process file
  locks, Bun stack frames and Deno UDP port reuse. File watcher timeouts
  still fail the comparison.

## 0.1.5 — 2026-10-24

- Track moonrun `0.1.20261023` (`3778465`) and the matching async source revision.
- Reuse upstream parsing for `.mbtx` permission front matter and preserve legacy YAML support.
- Render named Wasm frames with source and runtime locations; recover Deno's named-frame function indices from module offsets.
- Add the upstream console stdio/stat classification and console job imports, retaining Linux `ENOSYS` and the legacy descriptor kind.
- Regenerate async/SQLite imports and reject incomplete SQLite registration extraction.
- In conformance tooling, invalidate stale toolchain/source caches and isolate CommonJS upstream test helpers from this package's ESM scope.

Known limitations: file locks remain local to one Run (D16). Bun's full async
comparison is **UNSTABLE**: a `Process::wait` test measures less than 500 ms after
spawn returns, although the observed total duration exceeds 500 ms and the exit
code is correct. This assertion is not suppressed. Deno/Bun socket and engine
limitations remain documented in [docs/divergences.md](docs/divergences.md).
