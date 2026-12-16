# moonrun の Rust ソースの流用（2026-10-19 決定）

方針は `docs/plan.md` の「流用の原則」。調査はスクラッチで本家ファイルを wasm32-unknown-unknown にビルドして本家と照合した。

## 決定

2026-12-16 の基準は MoonBit 1.0 RC2 の moon
`454d7df791339b2ef343aaca29903cce401f665c`（moonrun `0.1.20261207`）。
CLI は clap 定義に加え、上流の `TestArgs` と範囲の解析をビルド時に取り出す。
先頭の `@file` はホストで読み、引数の分割は Rust 側で shlex を使う。
テスト結果では message に加えて outcome も比較する。

ファイルの権限判定は上流の `filesystem/authorization` と
`filesystem/host` を使う。TS のジョブを `filesystem/job/runner.rs` に
対応する操作へ変換し、open が取得した読み書きの権限をハンドルと保持する。
改名後に元のパスから権限を計算し直さないためである。環境変数と作業ディレクトリの
async import も Run 内の同じ環境を使う。詳細は
[WIRING.md](../src/domains/policy/WIRING.md) を参照。
Cargo の共通依存はこの pin の lockfile に揃え、
`scripts/sync-upstream.ts --check` と `scripts/build-wasm.ts --check`
で取得元と生成物の両方を検査する。

2026-11-07: 流用元を moon `940aa18df6db921386e87e16fa94b84fa267864b`
（moonrun `0.1.20261104`）へ更新した。上流は policy を構築・継承・転送
（`source.rs`・`transfer.rs`）に分け、Host Filesystem を `filesystem/{grant,host}.rs`
と OS 機構の `filesystem/os.rs` に、legacy fs の表現を `unstable_api/filesystem.rs`
に分けた。ポリシー wasm はこれらをそのまま流用する。OS 機構（handle 相対の
openat / unlinkat）は moonrun-js のホストが行うので `filesystem/os.rs` は stub に
して、届けば unsupported で失敗させる。`filesystem/job/mod.rs` の stub は
`Job::check_policy` と、WASI の各パス操作が HostFs で行う検査（`check_wasi`）を
橋渡しする。継承ポリシーの転送形式は serde の Unix 表現の `OsString` を含むので、
wasm32 にない serde 実装を `os_serde` として補い、`serde-os-string-*` 規則で
`transfer.rs` のそのフィールドだけに付ける。CLI の clap 定義は
`cli_support.rs` の `struct MoonrunCli` に移った。source map の読み込みは moonutil
`wasm_source_map.rs` に移ったので、診断 wasm はそれを流用する。
`std::{fs, io}` をまとめて import するファイルには `std-fs-io-module` 規則を足し、
OS に届かない既知の行は `osCallExceptions` に理由付きで登録する。

2026-10-24: 流用元を moon `3778465a252d2838357dddf25dc0ebf3ff3ba40f`
（moonrun `0.1.20261023`）へ更新した。`.mbtx` の `permission` ブロックは
front matter と同じ文法で読む必要があるため、moonutil の `moon_pkg/`
lexer・parser・syntax もそのまま流用する。shim の `Import` と backend 型は、
そのパーサーが必要とする境界だけを提供する。

新しい `stdio_kind` の再 export は `stdio-reexport` 規則で除く。
OS に依存する関数をポリシー wasm に取り込まないためで、分類の実装は TS が持つ。
この書き換えも件数を固定して検査する。診断 wasm は本家の `v8` 分岐を使い、
名前付きフレームに位置がない場合と runtime location を出す場合を両方扱う。
これらは診断文言を独自に再実装せず、本家と一致させるための変更である。

| 対象（moon 1af328f） | 判定 | 根拠 | 置き換える TS |
|---|---|---|---|
| `policy/**`、`runtime/environment*.rs`、moonutil `front_matter.rs` | 流用する | 本家と 164/164 一致（TS は `.mbtx` の 7 件で不一致）。上流の変更が多い | `src/domains/policy/*`、`src/hosts/node/policy-loader.ts` の大半 |
| `filesystem/mod.rs`、`runtime/working_directory.rs`（Host Filesystem） | 流用する（下の 3 点を直してから） | 上流の変更が多い（2026-06 以降 26 回）。ポリシー判定と一体 | `src/abi/legacy/fs-unstable.ts`・`fs-runtime.ts` の OS 以外の部分、ポリシーのパス解決 |
| moonutil `demangle.rs`、`source_map.rs`、`wasm_diagnostic.rs`、`memory_sanitizer.rs` | 流用する | 完全にそのままビルドできる。TS 版と差ゼロ | `src/diagnostics/*`、`src/abi/legacy/sanitizer.ts` の大半 |
| `cli_support.rs` の clap 定義（`struct MoonrunCli`、0.1.20261104 まで `main.rs` の `struct Commandline`） | 流用する | エラーとヘルプが本家と一致。プログラム名と版は実行時に注入（D5） | `src/hosts/node/args.ts` |
| `filesystem/job/stat.rs`（stat 結果の配置） | TS のまま | stat ごとに呼ばれる 65 行で、上流の変更も少ない。流用版 wasm との一致を CI のテストで確かめる | — |
| `sqlite/policy.rs` | 流用済み（P5、ポリシー crate に追加） | 純粋なロジック | — |
| `wasi/mod.rs`、`async_api/*` | 流用しない | ゲストのメモリ全体を `&mut [u8]` で受け取る作りで、別インスタンスからは呼び出しごとの全コピーが要る | — |
| `async_host/**`、`async_sys/**`、`process/**`、`network/**`、`sqlite/*`（libsqlite3）、`runtime/{mod,stdio,executable}.rs`、`engine.rs`、`v8/**`、`wasmtime/**` | 流用しない | OS（libc・スレッド・OpenSSL・fd）かエンジンに依存 | — |

## Host Filesystem を置き換える前に直す点
1. async の fs ジョブが使う非公開の検査（`authorize_access`、`remove`、`rename`、`write_entry`、`metadata_at`、`entry_metadata_at`）は `filesystem` の中からしか呼べない。スタブの `filesystem/job/mod.rs` をその橋渡しにする（`src/domains/policy/WIRING.md` §3.2）。
2. 書き込みでは上流はゲストのバイト列を検査の後に復号する。境界に「復号失敗: メッセージ」を渡せる入力を用意し、拒否が先に勝つ順序を保つ。
3. ポリシー wasm（約 470KB）が `__moonbit_fs_unstable` を使う全プログラムで要るようになる。コンパイルは約 1ms なので受け入れるか、legacy fs を別 crate に分ける。

## 構成
- `crates/` を 1 つの Cargo workspace にし、ロックファイルは moon の `Cargo.lock` に揃える（toml などの版がずれるとエラー文言が変わる）。共有の支援 crate: `os`（std の OS 呼び出しを host import に置き換えたもの）、`libc`（Linux/x86_64 の構造体配置と定数の偽物）、`tempfile`、`moonutil`（一部）。
- 読み込むタイミングごとに 1 つの wasm: `moonrun-policy`（`--policy`・継承ポリシー・legacy fs）、`moonrun-diag`（trap とサニタイザ）、`moonrun-cli`。`tls-engine` も workspace に入れる。
- `scripts/sync-upstream.ts`: submodule `upstream/moon` の pin（`scripts/upstream.ts`）と `crates/upstream.json` のファイル一覧から `git show <pin>:<path>` で `crates/<crate>/upstream/<path>` に取り出し（コミットする）、書き換え規則を適用して件数を検査し、件数が変わったら失敗する。`--check` を CI で回す。
- 許す書き換えは機械的なものだけ: `std::os::(unix|fd)::` → `crate::os::…`、`std::fs::…` → `crate::os::fs::…`、`std::env::…` → `crate::os::env::…`、`Path::new(x).{is_file,is_dir,exists}()` → `crate::os::path::…`。`eprintln!` は shim 側のマクロで host の stderr に送る。
- `build-wasm.ts`（`build-tls.ts` と同じ形）: ビルド済み `.wasm` をコミットし、import を許可リストと照合する。
- 境界は tls-engine と同じ C ABI（`*_alloc`/`*_free`、結果は `*_result_ptr`/`_len` で読む、状態はモジュール内、Linux errno、エラー連鎖は JSON 配列）。

## 罠
- wasm32-unknown-unknown では std の OS 呼び出しがコンパイルは通り、実行時に黙って失敗する（`Err(Unsupported)` や `false`）。LTO で消えるので wasm の名前からは見つからない。ソースの走査で書き換え漏れを検出する。
- `io::Error::from_raw_os_error(n)` の表示は "operation successful (os error n)" になる。shim は host の strerror の文言でエラーを作る（代わりに `raw_os_error()` は None）。
- `#[path]` を inline の `mod` の中で使うと、ディレクトリが実在する必要がある。
- shim から呼べるのは `pub(crate)`/`pub(super)` の項目だけ。

## 実装状況（2026-10-19）
- `crates/` は 1 つの workspace（`os`・`libc`・`tempfile`・`moonutil` と `moonrun-policy`・`moonrun-diag`・`moonrun-cli`、テスト専用の `stat-layout`）。`tls-engine` は別 workspace のまま（依存の版を moon に揃えず、パッチ済み ring を `.cache/` に要るため）。`Cargo.lock` は `sync-upstream.ts` が moon の `Cargo.lock` に揃え、`--check` で検査する。
- 取り出したファイルの先頭に `// upstream: moonbitlang/moon@<pin> <path> (rewrites: …)` を付け、pin が変わると `--check` が失敗する。
- 上の 3 点: (1) `filesystem/job/mod.rs` のスタブが `Job` の名前で非公開の検査を橋渡しする（`Job::check_policy` の対応表は手で上流に合わせる）。(2) `write_bytes_to_file*` は「バイト列でない」を境界で渡し、拒否が先に勝つ。(3) 受け入れた。legacy fs を使う実行は初回呼び出しで約 1ms の compile を払う。
- `cli_support.rs` は丸ごと取り出し、`crates/moonrun-cli/build.rs` が `struct MoonrunCli` だけを切り出す。
- `process/mod.rs` の `ChildAuthority` は OS 依存のファイルにあるので TS（`src/domains/policy/child-authority.ts`）のまま。

- P5: `sqlite/policy.rs` の admission / open flags / SQL authorizer を `moonrun-policy` に流用。SQLite 本体は libsqlite3-sys 0.38.2 の SHA-256 検証済み amalgamation（3.53.2）から `scripts/build-sqlite.ts` でビルドし、`src/domains/sqlite/sqlite-engine.wasm` を配布する。ホスト側 VFS と同一 Run 内ロックを TS、上流と同じハンドル寿命・mutex・ジョブ結果を SQLite domain が持つ。
