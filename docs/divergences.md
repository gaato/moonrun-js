# 本家 moonrun との既知の差

差分テストの正規化はここに載っている ID だけを根拠にする。

| ID | 内容 | 理由 |
|---|---|---|
| D1 | 匿名 wasm 関数のフレーム `wasm://wasm/<hash>` のハッシュ値が異なる | V8 のバージョン差（moonrun は rusty_v8 0.106）。MoonBit の関数は名前付きなので通常は出ない |
| D2 | Suspending な import を使うモジュールは JSPI の副スタックで走るため、再帰の上限が本家より深い | JSPI の仕様。`--stack-size` は副スタックにも適用する |
| D3 | Bun 1.4.5（JSC）は Wasm フレームの名前・関数番号・オフセットを公開せず、`at unknown` だけを返す。ソース位置・memory-sanitizer の allocation stack を復元できない。LinkError / CompileError / RuntimeError の文言も V8 と異なる | stderr は名前・位置だけを置換し、行数・字下げを保持する。invalid wasm magic と callable import は同義の形に揃え、import の module:name を保持する。stdout は生の差を残す。core はテスト単位の fingerprint で照合する。CLI は `stack/test-block-closure`（9 フレーム）、`stack/test-block-method`（8）、`outcomes/test-execute-trap`（1）だけ、指定された panic の全フレームが `at unknown` に変わった場合に既知とする。別のエラーや追加出力は失敗する |
| D4 | WASI のパス引数（`path_open` 等）が UTF-8 として不正なバイト列のとき、U+FFFD に置き換えたパスで OS を呼ぶ（本家は Unix で生バイトのまま渡す）。`fd_readdir`・`path_readlink` が返す名前は生バイトで一致 | ホストのパスを文字列で扱うため。MoonBit の String 由来のパスは常に UTF-8 |
| D5 | `--version` と `--help` は moonrun-js として名乗る（`moonrun-js <版> (compat moonrun …)`） | 別実装であることを隠さない。`moon version --all` は出力をそのまま表示するだけなので影響なし |
| D6 | `wasm:js-string` builtin の中で trap したとき、本家のスタックには builtin のフレーム（例 `at fromCodePoint`）が 1 行多い | V8 のバージョン差。新しい V8 は builtin をインライン化してフレームを出さない |
| D7 | async の Worker は JS のイベントループ上で動く。同期で済む Job（stdio write、失敗 Job 等）は開始した import の中で完了する。stdin read はホストの非同期 I/O で待つため Run を止めない | 仮想カーネルを JS で持つ設計。`run_job` は JSPI で完了まで待つ（従来の D10 は解消） |
| D8 | stdio ハンドルは poll できない（`try_register` は 0、旧 `register` は `EPERM`）。登録で stdio の blocking モードを変えない（本家は pipe/tty の stdin を epoll に登録し `O_NONBLOCK` にする） | 埋め込み元プロセスの fd の状態を変えないため。moonbitlang/async は stdio を `is_async: false`（thread pool 経由）で使うので到達しない |
| D9 | `io/read/unix`・`io/write/unix` を blocking なパイプ端に使い、ブロックするはずのときは `EAGAIN` を返す（本家は Run ごと永久にブロックする） | 単一スレッドではブロックできない。正しいゲストは async な端か Job を使う |
| D11 | パイプは 64KiB のバイト列 + `PIPE_BUF`（4096）原子性でモデル化しており、満杯付近の nonblocking write が受け付けるバイト数が Linux のページ単位の実装と異なりうる | 実装の単純化。`EAGAIN`/`EPIPE`/EOF と readiness の意味は同じ |
| D12 | 同時に完了する Job・タイマーの観測順、およびシグナルと Job 完了が同時に保留中のときの `wait` のイベント数（本家は 2 つの fd、moonrun-js は 1 つの Completion Source）が異なりうる | タイミング依存。並行に走る async テストの結果行の順序は本家自身も実行ごとに変わる |
| D13 | 値やキーが UTF-8 として不正な環境変数は U+FFFD に置き換えた文字列として見える（本家の `get_env_var` は空文字列を返し、`get_env_vars` はその項目を飛ばす） | Node の `process.env` が置換済みの文字列しか渡さないため |
| D14 | パスで開いたファイル（FIFO・端末・文字デバイスを含む）は poll できない（`try_register` は 0）。読み書きは常に Job になり、ブロックする FIFO の open/read は取り消せずホストの I/O スレッドを 1 本占有する（本家は FIFO・端末を epoll に登録し、Job も `SIGUSR2` で中断できる） | Node は任意 fd の readiness を待てない。通常ファイル・ディレクトリ・`/dev/null` は本家でも epoll 不可（`EPERM`）で Job を使うので同じ |
| D15 | ホストの fd を持たない資源（`fd_util/pipe` のパイプ、Completion Source、inotify インスタンス、ソケット）への `fstatx` は種別（pipe / unknown / socket）とサイズ 0 だけが実値で、device・inode・時刻は 0。`fsync` は `EINVAL`、`flock` はその資源自身とだけ競合する | パイプとカーネル資源を JS で持っているため（計画「仮想カーネルは JS が持つ」） |
| D16 | `flock`（`fs/try_lock_file`・`make_flock_job`）は Run 内でエミュレートした advisory lock で、他プロセスや他の Run からは見えない。inode ごと・open file description ごとの共有/排他、変換時に先に解放する挙動、`EWOULDBLOCK`、待ちの `EINTR` 中断は Linux と同じ | Node に `flock` が無い |
| D17 | inotify は Node の `fs.watch`（Linux では inotify）でエミュレートする。イベントは名前なし（`len` 0）で、マスクは代表値（ディレクトリのエントリ変化は `IN_CREATE`、ファイルの書き込みは `IN_MODIFY`）。`IN_MODIFY` と `IN_ATTRIB` は mtime の変化で見分け、ディレクトリ自身の移動・削除もエントリ変化として報告する。`IN_IGNORED` は `remove_file` のときだけ出し、削除による自動解除は報告しない。`IN_Q_OVERFLOW` は出さない。watch はパスの `O_PATH` fd を持つ。watch 登録時（または直前に報告した書き込み）と同じ mtime の刻みに入った書き込みは `IN_ATTRIB` と区別できず落ちる | `fs.watch` は `change`/`rename` の 2 種しか区別しない。ゲスト（`@fs.Watcher`）は wd・relevant・ignore・overflow しか読まず、変化した wd を再走査して差分を出すので、余分な再走査は結果を変えない |
| D18 | `make_rename_job` の `replace=false`（`RENAME_NOREPLACE`）は移動先の `lstat` を見てから `rename` するので、その間に作られた移動先は置き換えられる | Node の `rename` にフラグが無い |
| D19 | `make_readdir_job` は `/proc/self/fd/<fd>` を `opendir` して `linux_dirent64` に詰め直す。`.`・`..` を先頭に置き、`d_off` は通し番号、`d_ino` はエントリの `lstat`。`/proc` の無いホストでは `ENOENT`。開いたまま削除されたディレクトリは本家が 0（終端）を返すのに対し `ENOENT` になる | Node に fd からの `getdents64` が無い。エントリ順は同じ `getdents64` 由来 |
| D20 | TLS は OpenSSL ではなく rustls で、`take_error` などのエラー文言が異なる。TLS 1.1 以下と再ネゴシエーションは非対応 | 同期で駆動でき、全ランタイムで動く TLS エンジンとして rustls を wasm で使うため |
| D21 | IP リテラルや DNS 名として不正なホストは SNI として送らない | rustls の `ServerName` の制約 |
| D22 | 自分自身が信頼済みルートではない `CA:TRUE` の leaf 証明書は、別のルートにつながっていても拒否する（OpenSSL は受け入れる） | rustls の検証規則。信頼済みルートと一致する leaf は受け入れる |
| D23 | 署名が SHA-224 の証明書では `server_endpoint_channel_binding` が unavailable になる | ring が SHA-224 を持たない |
| D24 | ホストに OpenSSL 形式の証明書の置き場所が無いとき、システムルートとして Node の同梱ストアを使う（本家は空） | 証明書が見つからない環境でも trust=1 を使えるようにするため |
| D25 | TCP の bind（`thread_pool/make_bind_job`・`socket/bind`）はホストで listen まで行う。bind 済みでゲストが `listen` する前の接続もホストが受け付けて保留し、bind 済みソケットの `connect` は `EISCONN`、listen 前の bind 済みソケットへの接続は拒否されない。TCP の listener には常に `SO_REUSEADDR` が付く（`allow_reuse_addr` は効果なし、TIME_WAIT の残るポートにも bind できる） | Node（libuv）の TCP には listen と切り離した bind が無く、`SO_REUSEADDR` も常に設定される |
| D26 | ソケットのバッファは JS 側で持つ。受信は 128KiB 溜まるとホストの読み込みを止め、送信はホストの high-water mark を超えるまで要求長を丸ごと受け付けて以後 `drain` まで `EAGAIN`（本家は `SO_SNDBUF` 内の部分書き込み）。UDP の受信は 212992 バイトを超えた分を捨てる。未 bind の UDP ソケットへの setsockopt は bind 時に順に適用し、bind 済みの UDP ソケットで接続先を変える `sendto` は `EISCONN`。`enable_keepalive` は idle だけを使い、回数と間隔はホスト既定。接続中の TCP ソケットの `getsockname` はワイルドカード。close 後にホスト側に残った未送信データは、その前にプロセスが終了すると失われる | 非同期のバイトストリーム（`node:net`/`node:dgram`）の上で Linux のソケットを模すため |
| D27 | `socket/bind`、未 bind の `socket/listen`、`socket/udp_client_connect`、未 bind の `socket/sendto/unix` はホストの完了までゲストを中断する（JSPI）。本家では即座に返る | ホストの bind/connect が非同期。中断中はゲストのコードが動かないので、違いは所要時間だけ |
| D28 | `getaddrinfo` はホストの解決器（Node は `dns.lookup`、`AI_ADDRCONFIG`）を使い、glibc と同じくアドレスごとに stream/dgram/raw の 3 項目を返す。Node は `EAI_NONAME` と `EAI_NODATA` を errno で区別するが、Bun など code だけのランタイムでは両方 `EAI_NONAME` になる。インターフェースの番号とフラグは `/sys/class/net` から読み、無いホストでは `os.networkInterfaces()` のリンクローカルの scope id と「up」とみなしたフラグを使う | `getaddrinfo`・`getifaddrs` を直接呼べない |
| D29 | `open_pid_handle` は Run が spawn した子に対して pidfd 相当のハンドルを返す。それ以外の存在する pid は invalid handle（errno 0）で waitpid ジョブにフォールバックするが、ホストの別コードが作った子は待てない | Node は任意 pid の pidfd / waitpid を公開しない |
| D30 | spawn の stdio に kernel socket / inotify / process / Completion Source を渡すと `EINVAL`。kernel pipe、stdio、開いたファイルは対応する | Node に手渡すホスト fd が無い資源は、パイプ以外中継していない |
| D31 | SQLite のロックは同じ Run の接続間でのみ有効。別プロセス・別 Run と同時に同じデータベースへ書く用途は非対応 | Node に POSIX record lock が無い。SQLite 3.53.2 自体と、同期 VFS・Run 内ロック表を使用する |
| D32 | Deno 2.9.7 の `opendir` は `encoding: 'buffer'` でも名前を文字列で返し、不正 UTF-8 の名前は U+FFFD に変わる。legacy の `read_dir` でも本家の「不正 UTF-8 を飛ばす」と異なりうる | opendir が生バイトを渡さず、readdir(buffer) も置換後の UTF-8 を返す（名前 0xff → ef bf bd を実測）。Bun の「Dirent でなく Buffer が返る」差はホスト層で吸収済み。通常の UTF-8 名は一致 |
| D33 | Deno 2.9.8 / Bun 1.4.5 の公開 `setMulticastTTL(0)` は IPv4/IPv6 とも `EINVAL`（Linux は 0 を許す）。async の IPv6 multicast discovery が失敗する | ランタイムの公開 API の制約。TTL=1 への置換や成功扱いはしない。libc の dlopen・FFI と runtime-private fd の取り出しは計画の設計判断 7 に反するため使用しない |
| D34 | Deno 2.9.8 の UDP connect は peer を保持するだけで、`address()` は経路選択後もワイルドカードを返す。`getsockname_test.mbt` index 1 が失敗する | 公開 API は経路選択後のローカル IP を返さない。peer からの推測や private fd による getsockname は行わない |
| D35 | Deno 2.9.8 の非同期 UDP send を直後の setsockopt が追い越す。multicast loopback を無効にする前の送信も届かず、`multicast_test.mbt` index 2 / 4 が失敗する | 公開 API だけでは Linux の同期 send/setsockopt の順序を保持できない。guest に成功を返した後で option を遅延することや private fd による同期 send は行わない。close の送信 callback 待ちは維持する |
| D36 | Deno 2.9.8 の node:net listener は `ipv6Only: true` でも IPv4-mapped 接続を受け入れる。`dual_stack_test.mbt` index 1 が失敗する | 公開 listen API の制約。受け入れ後の切断は connect 時の拒否と異なる。FFI で socket を作り直す経路は設けない |
| D37 | Bun 1.4.2 の native `wasm:js-string.equals("hello", null)` が 0 でなく trap する | **CLI / bytes 経由では解消**。動作を probe し、equals の import namespace だけを同じ長さの衝突しない内部名に差し替えて JS の equals を使う。GC-array の builtin・関数番号・ソースオフセットは維持する。入力 bytes は変更しない。外部の `WebAssembly.Module` だけを渡す `fromCompiled` では解決済み builtin を上書きできず、この制約が残る |
| D38 | Deno に `fromCompiled` で外部の `WebAssembly.Module` だけを渡した場合、フレームの runtime location の関数番号が常に 0 のままになる。bytes 経由の `compileBytes` と CLI では、名前付き・匿名ともコード位置から正しい番号に復元する | Module API は code section を取り出せない。関数名は保持するが、新しい上流 renderer が出す runtime location には制約が残る。D1 のハッシュ差は別途残る |
| D39 | Deno 2.9.8 の ctime は秒単位、mtime / atime は ms 精度。`timestamp_test.mbt` index 0 の「600ms 後の ctime 差が 500ms 超」は秒境界によって失敗する。index 2 は chmod 後の ctime と、上流テストが ctime として読む `file.mtime()`（ms 精度）の差を比べるので、同じく秒の中の位置によって失敗する。1 回の run で片方だけ失敗することもある | node:fs と Deno.stat の両方で確認。公開 API にない ns 精度を時刻の推測や libc の statx で補わない。mtime の刻みは watcher の変化検出（D17）にも影響する |
| D40 | Deno 2.9.7 の node:dgram は受信した IPv6 link-local peer の scope ID を失う | UDP receive bridge は hostname / port しか返さず、元の sockaddr の sin6_scope_id は復元できない。正しい scope を必要とする reconnect に影響する。送信先やローカルの interface から推測しない。上流の公開 API による scope 保持が必要。現在の multicast discovery テストは先に D33 で失敗するため、D40 を独立した失敗数として重複計上しない |


| D41 | Browser の fs/files は既定で Run ごとのメモリ VFS。cwd は `/work`、preload 可能、UTF-8 パスのみ、memory file は 64 MiB 上限、metadata は合成値・ms 時刻・単一の更新時刻、dir 順は挿入順。watch は ENOSYS。permission bits は保存・access で検査するが、open では OS の所有者/ACL 判定をしない。外部 filesystem は opt-in mount（D47） | Web API のみで FilePort を提供。メモリ VFS 自体は永続化しない |
| D42 | Browser の resolver も有効な execPaths も無い場合の process spawn / kill は ENOSYS。policy transfer は常に ENOSYS。有効な execPaths は resolver 無しでもパス指定 / PATH 検索による wasm 実行が可能（D45）。resolver / execPaths / streaming input が無い Host の SignalPort capture は既存 NO_SIGNALS と同じ inert な解除関数、raise は ENOSYS の host error。仮想 signal は D46。sigwait は OS signal を受信しない。pid は Worker 内の合成通し番号、currentExe は無し | Process/Signal の Web API が無い。SignalPort は Result を返す契約ではないので既存 core を変えない |
| D43 | Browser の net は relay 経由の TCP client のみ。listen/accept・UDP は ENOSYS、interfaces は空。DNS 名は 198.18.0.0/15 の Run 内 alias を返し、接続時に relay が実 DNS 解決。literal IP は割当済み alias と一致しない限り直結。local address は合成 127.0.0.1:0、peer は guest が指定した alias/IP。送信 64 KiB high-water + ack、受信 credit、relay の許可先・buffer limit・timeout の制約あり | ブラウザは任意 TCP/UDP を開けない。DNS の失敗時期と address-family の選択は本家と異なる。詳細は docs/browser.md |
| D44 | Browser の TrustSystemRoot は relay の `/roots` から事前取得した host roots（D24 の fallback を含む）、または embedder の明示 DER roots。relay / 明示 roots が無ければ空。ブラウザ内蔵 trust store ではない | Web API はブラウザの root 一覧を公開しない。TLS は既存 rustls wasm 内で検証し、relay は暗号化バイトだけを運ぶ |


| D45 | Browser の resolver または VFS パスから得た wasm を同一 Worker 内の child Run として実行する拡張。execPaths は resolver / 非空 mounts 設定時に既定有効、明示 true/false も可。有効なら `/` を含む名前は spawn cwd 基準の async VFS（mount 含む）から読み、regular file の wasm magic を検査する。execute bit は不要。bare name は child env の PATH を順に検索し、未設定時は `/usr/local/bin:/usr/bin:/bin`、空成分 / 相対 dir は spawn cwd 基準。候補無しなら resolver に委譲。missing / ENOTDIR / 非 wasm / 非 regular はスキップし、resolver も未解決なら EACCES 優先、次に ENOEXEC、残りは ENOENT（実 moonrun 同様 cli/sh 0.2.1 は全 spawn error で127）。非 wasm を越えて検索する点は ENOEXEC で止まる本家と異なる browser policy。false 時は全名前を resolver に委譲。ネイティブ executable は無し。VFS / open-file offset は共有、cwd/env/kernel は子ごと。正常=0、exit は下位8bit、trap/host failure=1、panic=101、signal は kernel の既存の負数表現。top Run の終了で残る子は停止。extra fd / policy transfer / detached process は非対応 | 本家 moonrun の OS process ではなく embedder 提供プログラムを実行する opt-in 拡張。filesystem PATH 優先の後の resolver fallback は moonrun-js 独自。async stdio は既存 kernel pipe と process bridge で背圧を維持。legacy/WASI 出力も pipe の背圧で JSPI suspension しうる（start section からの suspend は不可）。詳細 docs/browser.md |
| D46 | Browser streaming stdin は async read job で入力到着まで待ち、64 KiB を基準に背圧を返す。同期 legacy/WASI read は待てず、現時点で空なら EOF。signal は仮想 capture に配送し、default/kill は import・suspend 境界で Run を終了する。pid は Worker 内の合成通し番号。OS tty / 任意の process group 選択 / CPU-bound wasm の個別 preemption は無し | postMessage と同一 Worker の単一 JS event loop の制約。`signal(n, {target: 'group'})` は top Run と全子孫を一つの前景 group として通常の signal 経路に配送する。shell が生き残るには guest 自身の SIGINT 捕捉が必要。cli/sh 0.2.1 は捕捉せず signal 2 で終了する |
| D47 | Browser の async provider mount は最長 prefix で既定のメモリ VFS に重ねる拡張。runInWorker では provider は main thread 上、Result と range read を postMessage で中継。fs jobs の取消は既存どおり完了待ち。同期 legacy/WASI は取得済み cache のみ利用でき、未取得は port EAGAIN（WASI AGAIN、legacy は既存 panic）、同期の mount write/truncate は EROFS。既定の run-local byte cache は合計64 MiB、cache:false で無効化 | FileSystemDirectoryHandle provider は picked folder / OPFS を扱い、既定 cache:false。rename は native move が無ければ ENOSYS、symlink・POSIX permission/ownership は無し。inode は path ごとに合成。cross-mount rename は EXDEV。任意の OS filesystem を直接提供するものではない。詳細 docs/browser.md |
| D48 | RC2 の async のディレクトリ相対 `open` / `remove` に対応。Linux では保持した親の `/proc/self/fd`、Browser では VFS のディレクトリを使う。WASI は D50 参照 | 旧版の ENOSYS は解消した。Linux では procfs が必要で、親を解決できない場合は cwd にフォールバックせず失敗する。親を改名した後の動作を core/async で検査する |
| D49 | moonrun の V8 実行セッション（`--daemon` / policy の `process.ipc`、`--virtual-process` / `process.virtualize`）は使えない。clap の解析・`--help`・相互排他の usage error は本家と同じで、要求されると `Error: … are not supported by moonrun-js` で exit 1（両方は本家と同じ `IPC virtual process sessions are not supported yet`）。上流の IPC endpoint 変数を持つ子として起動されても、常にローカル実行する | moonrun 0.1.20261104 の機能。Engine を native の子孫と共有する IPC session と、仮想 process tree・内部 moonx は moonrun 自身の V8 Engine と supervisor に依存し、moonrun-js の process 実装に対応物がない。黙って通常実行すると process の意味が変わるため拒否する |
| D50 | WASI のディレクトリ descriptor は開いた時のパスを持ち、使うたびに正規化する。本家は OS の directory handle を持つので、開いた後にディレクトリが移動・改名されても追従するが、moonrun-js では元のパスで解決する（消えていれば NOENT、preopen 外なら NOTCAPABLE） | moonrun 0.1.20261104 は WASI を handle 基準（openat / unlinkat）にした。Node / Deno / Bun の公開 API に handle 相対の open / unlink はなく、`/proc/self/fd` を使う方法は Linux 以外と browser で使えない。policy 検査（HostFs）は本家と同じ intent・対象で行う |
| D51 | Deno 2.9.8 では `reuse_port_lb=true` を指定した UDP の2回目の bind が `EADDRINUSE` になる。core の `reuse_port_test.mbt` index 1 が対象 | [node:dgram の実装](https://github.com/denoland/deno/blob/v2.9.8/ext/node/polyfills/dgram.ts) は `reusePort` を渡さない。Linux で `reuseAddr` が設定する [SO_REUSEADDR](https://github.com/denoland/deno/blob/v2.9.8/ext/node/ops/udp.rs) は接続元ごとに分配する SO_REUSEPORT と異なる。Node と Bun は両方の受信を検査する |

P6 の測定上の注意:

- 2026-10-24: 互換対象は moonrun 0.1.20261023、async pin `65876dc`。
  Node は 587 件中 578 件が成功し、9 件は新設された cross-process flock
  テストが D16 を検出する。Deno は 573 件成功で D16 / D33–D36 のみ。
  Bun は D16 / D33 に加えて `Process::wait` の時間検査が 2 回不一致となったため
  `UNSTABLE`。spawn の後に計測を開始すると wait=494–499 ms、spawn 込みで
  total=505–520 ms、exit=42 の例を観測した。待機完了を人為的に遅らせたり、
  任意の timing failure を flaky として許したりしていない。
  以下の 546 件・27 invocation の測定は旧互換対象の履歴である。

- 2026-11-07（2 回目）: 互換対象を moonrun 0.1.20261104（moon `940aa18`）、async pin
  `5c8d124`、toolchain 0.10.20 に更新。core に core/async が入り、core suite は
  `--unordered` で比較する（9291 / 8759 tests）。Node は core wasm で core/async の D16
  9 件と helper の stderr、async 588 件中 9 件（D16）のみ。Deno はそれに D33–D36 と
  D39（flaky）、Bun は D16 / D33 と core の D3。reuse_addr の上流テストは async main
  `0f6ef07` で 100 ms の sleep に頼らない形に直っている。

- 2026-11-07: CI の Deno async は 10-29・11-01・11-02・11-04・11-06 に 16 件失敗した
  （D16 / D33–D36 の 14 件、D39 index 0、未登録の 1 件）。当時の CI ログは test 名を
  出さなかったが、16 件の回は必ず D39 index 0 と同時で、index 0 だけの回（15 件）は
  未登録 0 件だった。index 2 は同じ D39 で失敗し、両者が失敗する秒の中の位置は一部
  重なる。ローカルの単独実行では Deno だけが index 0 / 2 を各約半数で落とし、Node と
  native は 0 件。index 2 を別の flaky 項目として登録した。

- D12: `--unordered` は protocol block 同士だけでなく、その中の result / start JSON 行も多重集合として比較する。重複・message は保持する。signal の index 0 / 1 の入れ替わりを許すが、合否や出力を消さない。並行した helper build の `Artifacts:` と `moonbitlang/async_test_programs/*` の完全な出力も、名前・パス・個数を保持して並べる。helper は runner と stdout を共有するので、この出力が protocol block の行の間に入った場合も先に取り出してから block を読む。それ以外の protocol 外の出力は順序も保持する。helper の完了順は runner の相違ではないため。
- shell の warning の書き手は `src/shell/progs_for_test.mbt` の遅延初期化から並行起動する `moon build test_programs/{cat,sleep,dump_env,filter}`。同じ stderr に parser が warning を複数 write していた。suite は helper を事前 build し、nested moon の出力を子ごとに完全に捕捉してから転送する。warning のフィルタは無い。stdout・stderr・非ゼロ exit の転送を回帰テストで確認し、Node 全 async は **27/27、546/546 を 3 回連続**で観測した。
- Deno の watcher は inode ごとに共有し、`/proc/self/fd` 経由で監視する。移動時には現在のパスで再登録する（D17）。公開 API の mtime 精度（D39）、通知の合流・遅延、再登録の隙間があるため、単独の fs 50/50 だけでは安定した一致と数えない。FFI 撤去後の全 async 3 回では watcher テストは全成功、ctime だけが 1 回失敗した（D39）。成功テスト数は 540 → 541 → 541 / 546、socket の 5 失敗は各回で同じ。
- suite の旧 43 invocation は、外側の 27 wasm 呼び出しに子 runner の記録が混ざった値。同じ argv・異なる stdin の子の記録を上書きし、キャンセルのタイミングでも件数が変わっていた。P6 では外側の 27 呼び出しだけを比較する。子の観測可能な出力は親の stdout/stderr とゲストの検査に含まれ、比較対象から消えていない。

Bun の分類（part 1 → part 2）:

| 対象 | part 1 の差 | part 2 の扱い |
|---|---|---|
| moonrun-tests: 28 cases | stderr のみ | D3 の正規化で一致。エラー文・フレーム数・exit は保持 |
| moonrun-tests: `backends/js-string-builtins` | stderr + exit | D37 の実装修正で完全一致（null の両向き比較と GC-array builtin を回帰テスト） |
| moonrun-tests: `stack/test-block-closure`, `stack/test-block-method`, `outcomes/test-execute-trap` | stdout のみ | D3 の stack が stdout の失敗 message に入る。3 mismatch として残し、exit は一致 |
| core wasm / wasm-gc: 各 41 invocations | **すべて stdout**（例外の文字列検査）、stderr-only / exit 差は 0 | JSC の位置・関数番号が無く名前を復元できない。各 90/131 一致、7874/7874・7894/7894 tests の合否は一致 |

比較に使う divergence ID は **D1**（匿名 wasm hash）、**D3**（Bun stderr の上記限定正規化）、**D5**（明示した CLI case の usage 名）、**D12**（`--unordered`）。D6 は既知の差として報告するだけで正規化しない。D17・D33–D36・D39・D40 や stdout の stack を無条件に同じ扱いにはしない。レポートは Bun の正規化前の fields も `rawFields` に記録する。

## 2026-12-16 の RC2 比較

moonrun 0.1.20261207（moon `454d7df`）と同じ Wasm を Linux 上の Node 24・26、Deno 2.9.8、Bun 1.4.5 で比較した。
上記の Bun の stdout 3 件は D3 に記載した case ごとの条件で照合できるようになった。
各 runtime で moonrun-tests 114 件と CLI 引数 22 件に未分類の差はなかった。
core・core/async・外部 async の 20 回の比較では、1,560 呼び出し中 1,450 件が一致し、
110 件が登録済みの差に一致した。未知の差と、登録した差が出なかったケースはいずれも 0 件。

Deno 2.9.9 でも同じ 5 suite と CLI・テスト引数の比較を再実行した。
390 呼び出しのうち 386 件が一致し、4 件は Deno 2.9.8 と同じ登録済みの差だった。
外部 async の失敗数は時刻境界をまたぐかどうかで変わるため、各呼び出しの差を照合した。

core の async を除く部分では Wasm 159 呼び出し、Wasm GC 158 呼び出しを比較した。
どちらでも本家が 10 件の test に失敗する。外部の async pin でも本家で 5 件失敗する。
差分テストに成功しても、上流の全 test の成功を意味しない。

並行してビルドを走らせたとき、Deno で外部 async の `watch_test.mbt` が 300 ms の期限を外れた。
この suite でも core/async と同じく `--jobs 2` で同時実行を抑える。低負荷の再検査では
1・2 並列で各 2 回一致した。タイムアウトは期待差分に含めず、再発時も失敗として扱う。

## CI の期待差分

- `scripts/suite.ts` は既定で `test/conformance/expected-differences.json` を読む。`--expected-differences <json>` で別の一覧を指定できる。runtime・suite・target・wasm invocation と test file/index を限定し、ID がこの表にあることを検証する。`-p`・`--only <dir>`・`--exclude <dir>` の指定時は選んだ package の期待差分だけを検査する。
- 一覧には Bun core の D3（RC2 では Wasm 51 呼び出し、Wasm GC 48 呼び出し、計 888 test records）、全 runtime の async D16（9 tests）と core suite の core/async D16（9 tests と stderr）、Deno の D33–D36（async と core/async の socket、各 5 tests）、Bun の D33（各 1 test）と Deno の D51（core/async の UDP 1 test）を登録した。D39 の ctime test 2 件（index 0 / 2、別々の項目）だけは `flaky: true` で出ても出なくてもよい。任意の差を flaky にすることは許さない。D17 / D40 と Bun の待機時間検査は期待差分に入れていない。
- fingerprint は reference / actual の **両方**の result record を固定する。D3 はフレームの名前・位置だけを除き、フレーム数・エラー文・全ての他のフィールドを保持する（JSC の divide/remainder by zero 等の文言も固定）。D34 は message 内で同一であることを確認した loopback / wildcard の port だけを可変とする。異なる port の組み合わせや別のエラーは一致しない。
- stderr を期待差分にできるのは D16 だけ（`stderrVocabulary`、target ごと）。core/async の lock test が失敗すると、子の native helper（`async/test_programs/lock_file`）が stdin の終わりで panic し、継承した stderr に報告を書く。この stderr は完全には記録できない。panic する helper の数（観測では 6〜10 個）、各 helper のスタック（待っていた位置で少なくとも 3 種類）、書き込みの混ざり方（行の途中でも別の helper の行が割り込み、project の絶対パスが分断されて `<root>` に正規化されないこともある）が実行ごとに変わるためである。そこで項目には、この 1 invocation の helper が書くフレーム行（`PanicError`・`    at …`・`    ...`、各行は `\n` で終わり path は `<root>`）の語彙だけを記録する。一致の条件は、reference の stderr が空で、actual の stderr を先頭から読んで、各断片が語彙の行を新しく始めるか、まだ終わっていない行の続きになり、1 行の断片を順につなぐと語彙の 1 行にちょうどなり、最後に途中の行が残らないこと。比較の前に両方の `<root>` を project の絶対パスに戻す。語彙に無い行・別々の行の断片の継ぎ合わせ・途中で終わる stderr・stderr 無しは項目全体の不一致になる。D16 の result record がすべて一致することも同時に要る。RC2 の helper ではフレームと行番号が変わったため、同じ 9 件の結果と併せて stderr の語彙を更新した。
- core/async の package は CI でも手元でも、残りの core と別の step（`--only async --jobs 2`、残りは `--exclude async`）で比較する。socket と timer の test は時間に依存し、core の残りの test process と同時に走ると期限を外すことがあるため（2026-11-07 の CI で Deno の `multicast_test` 0 と `dual_stack_test` 3）。package の選択は `moon test --dry-run` が既定で test する package から取るので、2 つの step を合わせると分ける前と同じ集合になる。比較は分ける前と同じく厳密である。
- 一覧と異なる出力・新しい test の差・exit / signal / stderr の差は失敗。必須の期待差分が無くなっても失敗し、解消済みの項目の更新を要求する。既存の D3 stderr / D12 順序の正規化は継続する。列挙した result record 以外の stdout は変更しない。
- exit 0 は「差が全て登録通り」であり、互換レベル L2 / L3 の達成ではない。raw の一致 invocation 数と `mismatches` を残し、`expected` / `unexpected` / `missingExpected` と実際に一致した divergence ID を別に報告する。
