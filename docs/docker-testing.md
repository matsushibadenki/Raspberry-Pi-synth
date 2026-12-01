# Raspberry Pi Docker テスト / Docker testing / Docker 测试

[日本語](#日本語) · [English](#english) · [简体中文](#简体中文)

## 日本語

Docker Engine と Compose v2 を起動し、プロジェクトのルートから以下を実行します。

```sh
docker compose run --build --rm pi-test
docker compose run --rm pi-test sh
docker compose run --rm pi-test cargo test --workspace --locked
docker compose run --rm pi-test cargo run --locked --bin synth -- --simulate
```

1行目は Linux ARM64 上で Rust のコンパイルと実行、ALSA 開発ライブラリの検出、48 kHz ステレオ PCM の `null` 出力を確認します。2行目は調査用のシェルを開きます。3行目は音源のテストを実行します。4行目は模擬 ALSA MIDI イベントを入力し、発音位置、Note Off・ベロシティ 0、キュー飽和からの復旧、MIDI CC によるゲインの平滑化を検証して PCM を `null` に出力します。

コンテナは Raspberry Pi 5 で使用する Raspberry Pi OS Lite 64-bit と同系統の Debian Trixie をベースにしています。ARM64 以外のホストでは ARM64 のエミュレーションが必要です。USB MIDI・オーディオの認識と再接続、発音遅延、xrun、GPIO・I²S は実機で確認します。

Pi 5 では `aconnect -i` で MIDI 送信元を、`aplay -L` で PCM デバイス名を確認し、以下の例の引数を置き換えます。鍵盤の送信チャンネルは 1 に設定します。

```sh
cargo run --release --locked --bin synth -- 24:0 plughw:CARD=USB,DEV=0
```

## English

Start Docker Engine with Compose v2. From the project root, run the first command above to compile and run a Rust probe on Linux ARM64, find the ALSA development library, and stream 48 kHz stereo PCM to the ALSA `null` device. The second command opens a shell. The third runs the synth engine tests. The fourth injects simulated ALSA MIDI events, verifies onset, Note Off, velocity-zero release queue overflow recovery, and MIDI CC gain smoothing, and writes PCM to `null`.

The container uses Debian Trixie, the base of the 64-bit Raspberry Pi OS Lite used on the Pi 5. Hosts with a different CPU architecture require ARM64 emulation. Validate USB MIDI and audio detection and reconnection, latency, xruns, GPIO, and I²S on the Pi.

On the Pi, use `aconnect -i` and `aplay -L` to find the MIDI source and PCM device. Replace the arguments in the command above and set the keyboard to MIDI channel 1.

## 简体中文

启动 Docker Engine 和 Compose v2，从项目根目录执行上面的命令。第一条在 Linux ARM64 上编译并运行 Rust 探针，检测 ALSA 开发库，并将 48 kHz 立体声 PCM 写入 ALSA `null` 设备。第二条打开调试终端。第三条运行音频引擎测试。第四条注入模拟 ALSA MIDI 事件，验证起音位置、Note Off、力度为 0 时的释音、队列溢出恢复及 MIDI CC 增益平滑，并将 PCM 写入 `null`。

容器使用 Raspberry Pi 5 上的 64 位 Raspberry Pi OS Lite 所基于的 Debian Trixie。其他架构的宿主机需要 ARM64 模拟。USB MIDI 和音频设备的识别与重连、延迟、xrun、GPIO 和 I²S 需在实机上验证。

在 Pi 上用 `aconnect -i` 和 `aplay -L` 查找 MIDI 输入源与 PCM 设备。替换上方命令的参数，并将键盘设为 MIDI 通道 1。

## Device discovery

```sh
cargo run --release --locked --bin synth -- --list-devices
cargo run --release --locked --bin synth -- --probe-pcm hw:CARD=USB,DEV=0
cargo run --release --locked --bin synth -- \
  --midi-names "Controller name" "Port name" hw:CARD=USB,DEV=0 --midi-channel 2
```

[MIDI-CI Discovery の出力 / MIDI-CI Discovery output / MIDI-CI Discovery 输出](midi-ci.md)

`--list-devices` は MIDI 送信ポートとネイティブ PCM 出力を JSON で表示します。 `--probe-pcm` は指定した出力で成立するステレオ PCM のサンプルレートと形式の組を、再生を開始せずに調べます。MIDI 機器は表示されたクライアント名・ポート名で選択でき、再接続時にポート番号が変わっても同じ名前の組を探します。送信チャンネルの既定値は 1 です。

`--list-devices` lists MIDI source ports and native PCM outputs as JSON. `--probe-pcm` checks supported stereo rate and format pairs without starting playback. Select a MIDI device by its displayed client and port names to reconnect across address changes. The default MIDI channel is 1.

`--list-devices` 以 JSON 列出 MIDI 输出端口和原生 PCM 播放设备。 `--probe-pcm` 在开始播放前查询设备支持的立体声采样率与格式组合。可按显示的客户端名和端口名选择 MIDI 设备，以便地址变化后重连。默认 MIDI 通道为 1。

`ump_endpoints` には `--ump` で指定できる `path`、対応プロトコルと現在のプロトコル（`supported_protocols`、`current_protocol`）、各 Function Block の方向・有効状態・グループが表示されます。`available_groups` は有効なブロックが使用する 0〜15 のグループをまとめた配列で、メタデータから確定できない場合は `null` です。方向は ALSA の報告値です。取得エラーは `ump_error`、各エンドポイントの `error`、または `function_block_errors` に表示されます。一覧取得は ALSA のコントロールデバイスを読み取り、演奏中の再接続は MIDI ワーカーで指定パスを開き直します。再接続でデバイス番号が変わる構成では、永続的なデバイスシンボリックリンクを `--ump` に指定できます。

`ump_endpoints` reports the `path` accepted by `--ump`, the supported and current protocols, and the direction, active state, and groups of each Function Block. `available_groups` combines the zero-based groups (0–15) of active blocks and is `null` when metadata is insufficient. Directions are reported by ALSA. Discovery errors appear in `ump_error`, each endpoint’s `error`, or `function_block_errors`. Discovery reads the ALSA control device. During playback, the MIDI worker reopens the configured path. Pass a persistent device symlink to `--ump` if device numbers can change on reconnect.

`ump_endpoints` 显示可传给 `--ump` 的 `path`、支持的协议和当前协议，以及各功能块的方向、启用状态及组。`available_groups` 汇总已启用功能块使用的组，编号为 0 到 15。元数据不足时，该值为 `null`。方向由 ALSA 报告。发现错误显示在 `ump_error`、各端点的 `error` 或 `function_block_errors` 中。设备发现通过 ALSA 控制设备读取信息。播放期间，MIDI 工作线程重新打开配置的路径。如重连可能改变设备编号，可为 `--ump` 指定持久的设备符号链接。

## 384 kHz PCM

```sh
# ARM64 Docker
docker compose run --rm pi-test cargo run --locked --bin synth -- \
  --simulate --sample-rate 384000 --pcm-format s32

# Raspberry Pi 5
cargo run --release --locked --bin synth -- 24:0 hw:CARD=USB,DEV=0 \
  --sample-rate 384000 --pcm-format s32 --monitor
```

| 設定 / Option / 选项 | Values |
| --- | --- |
| `--sample-rate` | 44100, **48000 (default)**, 88200, 96000, 176400, 192000, 352800, 384000 Hz |
| `--pcm-format` | `s16` → S16_LE (default), `s24` → S24_3LE, `s32` → S32_LE |
| `--period-frames` | 32–8192. Automatic request · 128 at 48 kHz, 1024 at 384 kHz |

実機では `hw:` を使い、接続した USB DAC が対応するレートと形式を指定します。既定の周期は約 2.67 ms で、起動ログと監視 API の `sample_rate_hz`、`period_frames`、`pcm_format` で ALSA の設定を確認できます。384 kHz で xrun が発生する場合は `--period-frames 2048` で再測定します。Docker の `null` は USB DAC の出力クロックや実機のリアルタイム性能に関する測定を含みません。

On the Pi, use `hw:` with a rate and format supported by the USB DAC. The automatic period target is about 2.67 ms. Check the startup log and `sample_rate_hz`, `period_frames`, and `pcm_format` in the API. If 384 kHz produces xruns, retest with `--period-frames 2048`. Measure the physical output clock and real-time performance on the Pi.

在 Pi 上使用 `hw:`，并选择 USB DAC 支持的采样率和格式。自动周期目标约为 2.67 ms。通过启动日志和 API 的 `sample_rate_hz`、`period_frames`、`pcm_format` 检查配置。如果 384 kHz 下发生 xrun，请使用 `--period-frames 2048` 复测。实际输出时钟和实时性能须在 Pi 上测量。

[ALSA PCM plugins](https://alsa-project.org/alsa-doc/alsa-lib/pcm_plugins.html)

## Pi 5 benchmark

```sh
cargo build --release --locked --bins
python3 scripts/pi-compare.py run \
  --playback-device hw:CARD=USB,DEV=0 --pcm-format s32 \
  --output results/pi5-48-vs-384
```

Pi 5 上で実行します。ALSA Sequencer の `/dev/snd/seq`、両レートに対応する USB DAC、空いている TCP 8765 が必要です。48 kHz、384 kHz の順に、同じ鋸歯状波プリセットで8音を保持し、カットオフ CC74 を毎秒50件送ります。各レートの負荷時間は既定で30分です。短い疎通確認には `--seconds 10 --cooldown 0` を使います。DAC が両レートで受け付ける同じ PCM 形式を指定してください。

Run on the Pi 5 with ALSA Sequencer `/dev/snd/seq`, a USB DAC that supports both rates, and TCP port 8765 free. The script holds eight notes and sweeps cutoff via CC74 at 50 messages per second at 48 kHz, then 384 kHz. Both runs use the same saw preset and PCM format. The default load duration is 30 minutes per rate. Use `--seconds 10 --cooldown 0` for a short setup check.

在 Pi 5 上运行。需要 ALSA Sequencer `/dev/snd/seq`、支持两种采样率的 USB DAC，以及空闲的 TCP 8765 端口。脚本先测 48 kHz，再测 384 kHz。两次均使用同一锯齿波预设和 PCM 格式，保持 8 音，同时每秒发送 50 条 CC74 扫描截止频率。默认每个采样率运行 30 分钟。用 `--seconds 10 --cooldown 0` 快速检查连接。

サンプラーで比較するには `--sample-bank /path/to/bank.json` を追加します。両レートで同じバンクを使い、ノート48・52・55・59・62・65・69・72をベロシティ100で保持できるループを割り当てます。エフェクトありの比較には `--effects-graph /path/to/graph.json` を追加し、別の出力ディレクトリを指定します。

Add `--sample-bank /path/to/bank.json` for the sampler workload. Map sustained loops at velocity 100 on notes 48, 52, 55, 59, 62, 65, 69 and 72. Both rates use the same bank. For a processed run, add `--effects-graph /path/to/graph.json` and select a new output directory.

追加 `--sample-bank /path/to/bank.json` 可比较采样器负载。为音符 48、52、55、59、62、65、69、72 分配可在力度 100 下持续播放的循环，两种采样率使用同一采样库。测量启用效果器时追加 `--effects-graph /path/to/graph.json`，并指定新的输出目录。

| Snapshot / CSV | 日本語 · English · 简体中文 |
| --- | --- |
| `midi_rejected` | 飽和時に投入できなかったイベント数 / Events refused while the queue was full or recovering / 队列饱和或恢复期间未能入队的事件数 |
| `midi_recovery_discards` | 飽和・入力オーバーランからの復旧で破棄した受理済みイベント数 / Accepted events discarded during overflow recovery / 溢出恢复时丢弃的已接收事件数 |
| `midi_pcm_restart_discards` | PCM再開時に期限切れとなったイベント数 / Stale events discarded after PCM restart / PCM 重启后丢弃的过期事件数 |
| `midi_input_overruns` | ALSAが通知した入力オーバーランの回数 / Input overrun reports from ALSA, counted per report / ALSA 报告的输入溢出次数 |
| `render_max_us` | スナップショット間のブロック処理最大時間（µs、PCM変換を含む、書き込み待ちは除く） / Peak block time between snapshots in µs, including PCM encoding and excluding write waits / 两次快照间的最大音频块耗时（µs，含 PCM 转换，不含写入等待） |
| `period_us` (CSV) | 実効周期（µs）。APIのフレーム数とレートから算出 / Negotiated period in µs from API frames and rate / 根据 API 中的帧数和采样率计算的实际周期（µs） |

MIDIの値はAPI・CSVでは起動後の累計、負荷測定の `summary.json` では開始時からの差分です。CSVの `snapshot_sequence` で取得した区間を識別できます。 `observed_render_max_us` は取得した区間の最大値です。

MIDI counters are cumulative in the API and CSV. The load summary reports deltas from the starting snapshot. CSV rows identify the sampled interval by `snapshot_sequence`. The summary’s `observed_render_max_us` covers the snapshots collected.

API 与 CSV 中的 MIDI 指标为启动后的累计值，负载汇总记录相对起始快照的增量。CSV 的 `snapshot_sequence` 标识采样区间，汇总的 `observed_render_max_us` 为已采集快照中的最大值。

| ファイル / File / 文件 | 内容 / Contents |
| --- | --- |
| `environment.json` | Pi の機種・OS・デバイス / Pi, OS, devices / Pi 型号、系统及设备 |
| `48000/metrics.csv`, `384000/metrics.csv` | xrun 差分と累計、プロセス・システム CPU、SoC 温度、ボイス数 / XRUNs, CPU, SoC temperature, voices / xrun、CPU、SoC 温度、发音数 |
| `summary.json` | 両レートの集計と実効設定 / Aggregates and applied settings / 汇总与实际配置 |
| `*/latency.wav`, `*/latency.csv` | 発音遅延を測った場合の元音声とイベント別の結果 / Latency capture and per-event results / 延迟录音及逐事件结果 |

CPU はプロセス値の 100% が1コア相当で、システム値の 100% は全コア相当です。温度は既定で1秒間隔で記録します。`vcgencmd` が使える場合は負荷前後のスロットリングフラグも残します。

Process CPU uses 100% per core and system CPU uses 100% across all cores. The default sampling interval is one second. Throttling flags before and after each run are recorded when `vcgencmd` is available.

进程 CPU 的 100% 表示单个核心，系统 CPU 的 100% 表示全部核心。默认每秒采样一次。若可运行 `vcgencmd`，也会记录负载前后的降频标志。

### 発音遅延 / Note latency / 起音延迟

発音遅延も測るときは、同じコマンドに `--latency-midi 28:0 --capture-device hw:CARD=CAPTURE,DEV=0` を追加し、実機のアドレスに置き換えます。各負荷走行の後に、外部試験器を入力とする別走行が始まります。試験器はチャンネル1の Note On（例 A4）に同期して基準パルスを出し、十分に離した100回の Note On/Off を送ります。2ch ライン入力の CH1 に基準パルス、CH2 に DAC の片側ライン出力を接続します。試験器の出力は収録機器の入力仕様に合うレベルにしてください。収録開始の表示後にパルス列を開始します。既定の45秒に収まるよう、例えば毎秒3回で短いノートを送ります。

For latency, append `--latency-midi 28:0 --capture-device hw:CARD=CAPTURE,DEV=0` with the actual addresses. After each load run, a separate capture uses the external fixture as MIDI input. Send 100 well-spaced Note On/Off pairs on channel 1, emitting a reference pulse with each Note On. Connect the reference to capture CH1 and one DAC line output to CH2. Match the reference signal level to the capture input rating. Start the pulses once recording is announced. For the default 45-second capture, send short notes at about three per second.

测量延迟时追加 `--latency-midi 28:0 --capture-device hw:CARD=CAPTURE,DEV=0`，并替换为实际地址。每次负载测试之后单独录制，以外部测试装置作为 MIDI 输入。在通道 1 发送 100 对间隔足够的 Note On/Off，每次起音同步发出参考脉冲。将参考脉冲接入录音 CH1，DAC 单侧线路输出接入 CH2。参考信号电平应符合录音设备的输入规格。脚本提示开始录制后再发脉冲。默认录制 45 秒，可每秒发送约 3 个短音符。

```sh
python3 scripts/pi-compare.py latency capture.wav --csv latency.csv
```

既存の16 bitステレオ WAV も解析できます。しきい値は両試験で共通に保ちます。100件の中央値・p95 を集計し、負荷試験は8音を維持し、xrun・MIDI破棄・入力オーバーランがすべて0件、遅延測定は p95 ≤ 20 ms が目標です。試験器を指定しない場合、集計の `latency` は `null` です。

The same analyzer accepts an existing 16-bit stereo WAV. Keep thresholds consistent across both rates. It reports median and nearest-rank p95 over the matched events. The load target is eight sustained voices with zero xruns, MIDI discards and reported input overruns, and the latency target is p95 ≤ 20 ms over 100 events. Without a fixture, the report records `latency: null`.

也可分析已有的 16 bit 立体声 WAV。两种采样率使用相同阈值。脚本汇总匹配事件的中位数与最近秩 p95。负载目标是持续八音，xrun、MIDI 丢弃及输入溢出报告均为零，延迟目标为 100 次事件的 p95 ≤ 20 ms。未配置测试装置时，报告记为 `latency: null`。

[Raspberry Pi temperature monitoring](https://www.raspberrypi.com/documentation/computers/config_txt.html#monitoring-core-temperature)

## Stereo output effects

```sh
cargo run --release --locked --bin synth -- 24:0 hw:CARD=USB,DEV=0 \
  --sample-rate 384000 --pcm-format s32 \
  --pan -0.35 --mix-gain-db -3 --delay-ms 250 --delay-feedback 0.35 --delay-mix 0.25
```

| 設定 / Option / 选项 | Values |
| --- | --- |
| `--pan` | −1 left · 0 center (default) · +1 right |
| `--mix-gain-db` | −60 to +12 dB · default 0 dB |
| `--delay-ms` | 1–2000 ms · enables delay |
| `--delay-feedback` | 0–0.95 · default 0.35 |
| `--delay-mix` | 0–1 · default 0.25 |

既定はセンター、0 dB、ディレイ無効です。ディレイは左右を交差してフィードバックするため、パンを振ると反復音が左右に移ります。PCM を再接続するとエコー履歴を消去します。CC120 は音源の発音を即時に止めます。ディレイを有効にしている場合、処理済みの反復音は減衰します。

The default is centered at 0 dB with delay disabled. Cross-channel feedback alternates the echoes when the source is panned. PCM reconnection clears the delay history. CC120 stops the synth voices immediately. Existing repeats decay when delay is enabled.

默认居中、0 dB、关闭延迟。声源偏向一侧时，交叉反馈使回声在左右声道之间交替。PCM 重连时清除延迟历史。CC120 立即停止音源发音；已进入延迟线的回声会衰减。

## プリセット / Presets / 预设

```sh
cargo run --release --locked --bin synth -- --save-preset patch.json
cargo run --release --locked --bin synth -- --save-preset patch.json edited.json
cargo run --release --locked --bin synth -- 24:0 plughw:CARD=USB,DEV=0 --preset patch.json
```

1行目は v2 プリセットを作成し、2行目は編集した JSON を検証してアトミックに置き換えます。3行目は起動時に読み込み、以降は 250 ms ごとに変更を確認します。v1 はセンター・0 dB・ディレイ無効で読み込みます。起動時は指定した出力フラグを優先し、起動後は有効なファイル変更を音声ブロックの境界で反映します。破損や削除があっても現在の設定を保持します。

The first command creates a version 2 preset. The second validates edited JSON and atomically replaces the destination. The third loads the file and checks it for changes every 250 ms. Version 1 loads with centered pan, 0 dB mix gain, and delay off. Explicit output flags take precedence at startup. Subsequent valid file changes apply at a block boundary. The current settings stay active if the file is corrupted or removed.

第一条命令创建 v2 预设。第二条验证编辑后的 JSON 并原子替换目标文件。第三条加载文件，之后每 250 ms 检查变更。v1 载入时使用居中声像、0 dB 混音增益和关闭的延迟。启动时优先使用显式输出参数。运行期间，有效文件变更在音频块边界生效，文件损坏或删除时保留当前设置。

```json
{
  "output": {
    "mix": { "pan": 0.0, "gain_db": 0.0 },
    "delay_enabled": false,
    "delay": { "time_ms": 250.0, "feedback": 0.35, "mix": 0.25 }
  }
}
```

`--preset` 付きで再生中は、起動ログに表示される `kill -USR1 <PID>` を別の端末で実行すると、直前までに適用した音源と出力の設定を指定ファイルに保存します。保存完了はログで確認できます。

During playback with `--preset`, run the printed `kill -USR1 <PID>` command from another terminal to save the latest applied synth and output settings to the same file. Check the log for save completion.

使用 `--preset` 播放时，在另一终端执行启动日志中的 `kill -USR1 <PID>`，即可将最新生效的音源与输出设置保存到同一文件。日志会记录保存完成。

## MIDI Program Change

```sh
mkdir -p programs
cargo run --release --locked --bin synth -- --save-preset programs/0.json
cargo run --release --locked --bin synth -- --save-preset programs/1.json patch.json
cargo run --release --locked --bin synth -- 24:0 hw:CARD=USB,DEV=0 \
  --program-bank programs --monitor
```

`--program-bank` は `0.json`～`127.json` を起動前に読み込みます。たとえば MIDI メッセージ上の Program Change 1 は `1.json` を選びます。機器の画面が1始まりの場合は表示番号と MIDI の値が1ずれます。空きスロットへの変更は無視し、読み込めない番号付きプリセットがあれば起動時に知らせます。初回の Program Change までは既定音色か `--preset` の音色を使います。

`--program-bank` preloads `0.json` through `127.json` before playback. MIDI Program Change 1 selects `1.json`. A controller that numbers programs from 1 will display a number one greater than the wire value. Empty slots are ignored. An unreadable numbered preset is reported at startup. The default or `--preset` patch remains active until the first selection.

`--program-bank` 在播放前加载 `0.json` 至 `127.json`。例如 MIDI 消息中的 Program Change 1 会选择 `1.json`。从 1 开始显示的控制器，其显示编号比消息中的值大 1。空槽位会被忽略，无法读取的编号预设会在启动时报告。首次选择前使用默认音色或 `--preset` 指定的音色。

音源と出力設定は同じサンプル位置から適用します。発音中のボイスを保持し、波形・ゲイン・パンなどは既存の平滑化を使います。バンクのファイルの変更は下記の再読み込み手順で反映します。監視 API の `program_number` で選択中の番号を確認できます。`--preset` 併用時の `kill -USR1` は、そのパスに現在値を保存します。

Synth and output settings apply at the same sample position. Active voices continue, with the existing smoothing for waveform, gain, pan, and related parameters. Use the reload procedure below to load edits to the bank. The monitor exposes the selected slot as `program_number`. When `--preset` is also supplied, `kill -USR1` saves the current values to that path.

音源和输出设置从同一采样位置生效，持续发音保留，波形、增益及声像等沿用已有的平滑处理。修改音色库后可按下方步骤重新加载。监控 API 的 `program_number` 显示当前槽位。若同时指定了 `--preset`，`kill -USR1` 会将当前参数保存到该路径。

### MIDI Bank Select

```sh
mkdir -p programs/130
cargo run --release --locked --bin synth -- --save-preset programs/130/5.json patch.json
```

バンク番号は **CC0 × 128 + CC32**（0～16383）です。CC0=1、CC32=2 の後に Program Change 5 を送ると `programs/130/5.json` を選びます。CC0・CC32 は次に使用する番号の各部分だけを更新し、Program Change まで発音中の音色はそのままです。未登録のバンクやスロットを指定した場合は現在の音色を保持します。

Bank numbers are **CC0 × 128 + CC32** (0–16383). Send CC0=1, CC32=2, then Program Change 5 to select `programs/130/5.json`. Each CC updates its part of the pending number. The current sound stays active until a Program Change selects a populated slot.

音色库编号为 **CC0 × 128 + CC32**（0–16383）。发送 CC0=1、CC32=2，再发送 Program Change 5，即可选中 `programs/130/5.json`。每条 CC 只更新待选编号的对应部分。收到有效的 Program Change 前，保持当前音色。

`--program-bank programs` は番号付きサブディレクトリも起動時に読み込みます。直下の `0.json`～`127.json` は従来どおりバンク0です。バンク0を `programs/0/` に置く場合は、直下の番号付きファイルを移してください。監視 API は適用済みの `bank_number` と `program_number` を返します。

`--program-bank programs` also preloads numbered subdirectories. Root-level files `0.json` through `127.json` still form bank 0. Move those files into `programs/0/` if you prefer to keep bank 0 in a subdirectory. The monitor reports the applied `bank_number` and `program_number`.

`--program-bank programs` 启动时也会预载编号子目录。根目录下的 `0.json` 至 `127.json` 仍为音色库 0。若使用 `programs/0/`，请将根目录的编号文件移入此目录。监控 API 返回已应用的 `bank_number` 和 `program_number`。

[MIDI Association Bank Select](https://midi.org/about-midi-part-3midi-messages)

### Program bank reload

```sh
kill -HUP <PID>
```

`--program-bank` を指定したプロセスの起動ログに、このコマンドと実際の PID が表示されます。ファイルの編集が終わってから別の端末で実行し、ログに `Reloaded program banks` が出たら次の Program Change を送ります。再読み込みだけでは現在の音色を変更しません。ファイルの読み込みや検証に失敗した場合は、エラーをログに出し、それまでのバンクを使い続けます。

When started with `--program-bank`, the process prints this command with its PID. Run it after editing the files. Once the log reports `Reloaded program banks`, subsequent Program Changes use the new bank data. Reloading leaves the sounding patch intact. Any read or validation error is logged and the previous banks stay available.

使用 `--program-bank` 启动后，日志会显示含实际 PID 的命令。编辑完成后执行此命令。日志出现 `Reloaded program banks` 后，后续 Program Change 将使用新音色库。重新加载会保留当前发声的音色。读取或验证失败时记录错误并继续使用旧音色库。

## MIDI 2.0 UMP

```sh
cargo run --release --locked --bin synth -- --list-devices
cargo run --release --locked --bin synth -- \
  --ump /dev/snd/umpC1D0 hw:CARD=USB,DEV=0 \
  --ump-group 0 --midi-channel 1 --program-bank programs --monitor
```

Pi 上で Linux の ALSA raw UMP エンドポイントを選び、上のデバイスパスを置き換えます。既定は UMP グループ 0、MIDI チャンネル 1 です。バンク付きの MIDI 2.0 Program Change は1イベントとして扱い、既存の `programs/<bank>/<program>.json` を選びます。Bank Valid がオフなら適用済みのバンクを使います。MIDI 1.0 の ALSA Sequencer 起動方法も引き続き使えます。

On the Pi, select a Linux ALSA raw UMP endpoint and replace the example path. Defaults are UMP group 0 and MIDI channel 1. A bank-aware MIDI 2.0 Program Change selects the existing `programs/<bank>/<program>.json` slot as one event. With Bank Valid clear, it uses the applied bank. The existing MIDI 1.0 ALSA Sequencer invocation remains available.

在 Pi 上选择 Linux ALSA 原始 UMP 端点，并替换示例路径。默认 UMP 组为 0，MIDI 通道为 1。带音色库的 MIDI 2.0 Program Change 作为一个事件选择现有的 `programs/<bank>/<program>.json` 槽位。Bank Valid 未置位时，使用已应用的音色库。原有 MIDI 1.0 ALSA Sequencer 启动方式仍可使用。

UMP の MIDI 2.0 メッセージは16 bit のノートベロシティと32 bit の CC・ピッチベンドを保持して音源へ渡します。連続制御の計算と平滑化には倍精度を使い、ディレイ時間はサンプル間を補間します。Note Off のベロシティも受信します。リリース時間はプリセットの設定で決まります。MIDI 1.0 は既存の7 bit／14 bit 範囲で処理します。

MIDI 2.0 over UMP carries 16-bit note velocity and 32-bit CC and pitch bend to the engine. Continuous controls use double precision for mapping and smoothing, with fractional-sample delay interpolation. Note Off velocity also reaches the engine. Release time follows the preset. MIDI 1.0 keeps its existing 7-bit and 14-bit ranges.

UMP 中的 MIDI 2.0 消息保留 16 位音符力度与 32 位 CC 和弯音直至音源。连续控制使用双精度计算和平滑处理，延迟时间支持采样间插值。音源也接收 Note Off 力度，释音时间由预设决定。MIDI 1.0 沿用 7 位和 14 位范围。

[Linux ALSA UMP](https://docs.kernel.org/sound/designs/midi-2.0.html) · [MIDI Association MIDI 2.0](https://midi.org/details-about-midi-2-0-midi-ci-profiles-and-property-exchange-updated-june-2023)

### Multiple UMP routes

```sh
cargo run --release --locked --bin synth -- \
  --ump /dev/snd/umpC1D0 hw:CARD=USB,DEV=0 --program-bank programs \
  --ump-route 0:1 --ump-route 0:2 --ump-route 1:1 --monitor
```

`--ump-route GROUP:CHANNEL` は繰り返し指定できます。グループは 0～15、チャンネルは 1～16 です。各ルートは8音の音源、CC、ピッチベンド、バンク／プログラム選択、ステレオ出力処理を独立して持ち、最後に合成します。指定したルートだけを受信キューに入れます。単一ルートでは従来どおり `--ump-group` と `--midi-channel` を使えます。

Repeat `--ump-route GROUP:CHANNEL` with groups 0–15 and channels 1–16. Each route has its own eight voices, CC, pitch bend, bank/program selection, and stereo processing before the final mix. Only configured routes enter the input queue. The existing `--ump-group` and `--midi-channel` options still select a single route.

可多次指定 `--ump-route GROUP:CHANNEL`，组编号为 0–15，通道编号为 1–16。每条路由拥有独立的 8 音音源、CC、弯音、音色库／程序选择及立体声处理，最后统一混音。只有配置的路由会进入输入队列。原有 `--ump-group` 与 `--midi-channel` 仍可选择单条路由。

起動時の `--preset` は全ルートの初期値になります。起動後のファイル再読み込みと `kill -USR1` の保存対象は先頭ルートです。プログラムバンクは共有し、音色選択はルートごとに保持します。監視 API の `routes` で各ルートのボイス数・バンク・プログラムを確認できます。CPU とディレイ用メモリの使用量は、実際に発音するルート数と有効化したルート数に応じて増えます。

The startup `--preset` initializes all routes. Live file reload and `kill -USR1` save apply to the first route. Routes share the bank data and retain independent selections. The monitor's `routes` lists voices, bank, and program per route. CPU load scales with sounding routes, and delay memory scales with configured routes.

启动时的 `--preset` 用于初始化所有路由。运行期间的文件重新加载和 `kill -USR1` 保存应用于首条路由。各路由共享音色库数据并独立保存所选音色。监控 API 的 `routes` 显示各路由的发音数、音色库和程序。CPU 负载随正在发音的路由数增长，延迟内存随配置的路由数增长。

## 再接続 / Reconnection / 重连

MIDI 切断時はボイスをフェードアウトし、接続時に記録した ALSA クライアント名とポート名の組を使って再接続します。同名の組が複数ある場合は一意になるまで待ちます。PCM は起動時に指定したデバイス名で再接続するため、USB 機器にはカード番号よりも `CARD=...` を使います。再接続時は現在の音色を保持し、無音から再開します。物理機器の抜き差しは Pi 5 で検証します。

On MIDI disconnect, voices fade out and the program reconnects to the recorded ALSA client and port names when the match is unique. PCM reopens the configured name. Use a stable `CARD=...` name for USB audio. Playback restarts from silence with the current patch. Check physical hotplug on the Pi 5.

MIDI 断开时淡出所有发音，并使用记录的 ALSA 客户端名与端口名重连，匹配唯一时才连接。PCM 按配置的设备名重开，USB 音频建议使用稳定的 `CARD=...` 名称。重连后保留当前音色并从静音开始。请在 Pi 5 上验证物理设备热插拔。

## 外部モニタリング / Remote monitoring / 远程监控

```sh
# Raspberry Pi
cargo run --release --locked --bin synth -- 24:0 plughw:CARD=USB,DEV=0 --monitor

# Client terminal 1
ssh -NT -o ExitOnForwardFailure=yes -o StrictHostKeyChecking=yes \
  -L 127.0.0.1:8765:127.0.0.1:8765 synth-monitor@raspberrypi

# Client terminal 2
curl -fsS http://127.0.0.1:8765/api/v1/snapshot
```

Pi の起動コマンドには `--preset patch.json` も指定できます。SSH 接続前に、別の信頼できる経路で確認した Pi のホスト鍵をクライアントに登録します。Pi では公開鍵認証専用の非管理者アカウントを作り、シェル・SFTP・転送先を下の設定で制限します。HTTP の待受は `127.0.0.1:8765` です。

You can add `--preset patch.json` to the Pi command. Verify and register the Pi host key through a trusted channel before connecting. Use a dedicated non-admin account with its own authorized key and apply the restrictions below. The HTTP listener binds to `127.0.0.1:8765`.

Pi 启动命令可同时指定 `--preset patch.json`。连接前通过可信渠道验证并登记 Pi 主机密钥。使用专用非管理员账户及其独立授权密钥，并应用下方限制。HTTP 监听地址为 `127.0.0.1:8765`。

```sshconfig
Match User synth-monitor
    AuthenticationMethods publickey
    MaxSessions 0
    AllowTcpForwarding local
    PermitOpen 127.0.0.1:8765
    AllowStreamLocalForwarding no
    AllowAgentForwarding no
    X11Forwarding no
    PermitTunnel no
```

| HTTP | 日本語 | English | 简体中文 |
| --- | --- | --- | --- |
| `200` | 音源状態と適用済みパラメーター | Engine status and applied parameter targets | 引擎状态和已生效的参数目标值 |
| `405` | GET 以外のメソッド | Method other than GET | 非 GET 请求方法 |
| `503` | 初回データ待ち、または取得から 3 秒以上経過 | No snapshot yet, or snapshot at least 3 seconds old | 尚无快照，或快照已过期至少 3 秒 |

`status` には MIDI・PCM 接続状態、ボイス数、xrun 累計、実効サンプルレートと周期が入ります。`parameters` と `output` は平滑化の目標値です。`preset_name` は起動時に指定したファイル名の拡張子を除いた値で、未指定なら `null` です。

`status` includes MIDI and PCM connectivity, voice count, cumulative xruns, sample rate, and period. `parameters` and `output` contain smoothing targets. `preset_name` is the startup preset's file stem, or `null`.

`status` 包括 MIDI 和 PCM 连接状态、发音数、累计 xrun、实际采样率和周期。`parameters` 和 `output` 包含平滑过渡的目标值。`preset_name` 为启动时指定的预设文件名（不含扩展名），未指定时为 `null`。

[Effect monitoring and control](effects-graph.md) · [OpenSSH sshd_config](https://man.openbsd.org/sshd_config.5)

## MIDI CC

| CC | 日本語 | English | 简体中文 | Values |
| --- | --- | --- | --- | --- |
| 0 | バンク上位 | Bank select MSB | 音色库高位 | 0–127 |
| 7 | 音源ゲイン | Synth gain | 音源增益 | −60–0 dB |
| 10 | パン | Pan | 声像 | 0 left · 64 center · 127 right |
| 11 | ミックスゲイン | Mix gain | 混音增益 | −60–0 dB |
| 16 | ディレイ時間 | Delay time | 延迟时间 | 1–2000 ms |
| 17 | フィードバック | Delay feedback | 延迟反馈 | 0–0.95 |
| 18 | ウェット量 | Delay mix | 延迟湿声比例 | 0–1 |
| 19 | ディレイ有効 | Delay enable | 延迟开关 | 0–63 off · 64–127 on |
| 32 | バンク下位 | Bank select LSB | 音色库低位 | 0–127 |
| 64 | サステインペダル | Sustain pedal | 延音踏板 | 0–63 off · 64–127 on |
| 70 | 波形 | Waveform | 波形 | 0–63 sine · 64–127 saw |
| 72 | リリース | Release | 释音 | 5–2000 ms |
| 73 | アタック | Attack | 起音 | 5–2000 ms |
| 74 | カットオフ | Cutoff | 截止频率 | 20–20,000 Hz |
| 75 | ディケイ | Decay | 衰减 | 5–2000 ms |
| 79 | サステイン | Sustain level | 延音电平 | 0–1 |
| 120 | 即時消音 | All Sound Off | 立即静音 | Any |
| 121 | ペダル解除・ベンド中央 | Reset pedal and bend | 重置踏板和弯音 | Any |
| 123 | 全ノートを離す | All Notes Off | 释放全部音符 | Any |

ピッチベンドは ±2 半音で、5 ms で平滑化します。CC123 はペダルの保持を尊重し、CC120 はすぐに消音します。

Pitch bend spans ±2 semitones with 5 ms smoothing. CC123 respects the pedal. CC120 silences the engine immediately.

弯音范围为 ±2 个半音，平滑时间 5 ms。CC123 遵循延音踏板状态。CC120 立即静音。

波形・カットオフ・ゲイン・サステインは 10 ms で遷移します。パン・ミックスゲイン・ディレイのウェット量とフィードバックも 10 ms で平滑化します。ディレイ時間はタップを 10 ms でクロスフェードし、遷移中の次の要求は最新値を保持します。ADSR の時間設定は各段階の開始時に適用します。

Waveform, cutoff, gain, sustain, pan, mix gain, delay mix, and feedback ramp over 10 ms. Delay taps crossfade over 10 ms and retain the latest pending time during a transition. Each ADSR duration is read when its stage starts.

波形、截止频率、增益、延音电平、声像、混音增益、延迟湿声比例与反馈均在 10 ms 内平滑过渡。延迟时间通过 10 ms 交叉淡化切换，并保留过渡期间最新的待处理目标。各 ADSR 阶段在开始时读取对应的时长设置。

[Raspberry Pi OS](https://www.raspberrypi.com/software/operating-systems/) · [Docker multi-platform builds](https://docs.docker.com/build/building/multi-platform/)
