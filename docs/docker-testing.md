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

`--list-devices` は MIDI 送信ポートとネイティブ PCM 出力を JSON で表示します。 `--probe-pcm` は指定した出力で成立するステレオ PCM のサンプルレートと形式の組を、再生を開始せずに調べます。MIDI 機器は表示されたクライアント名・ポート名で選択でき、再接続時にポート番号が変わっても同じ名前の組を探します。送信チャンネルの既定値は 1 です。

`--list-devices` lists MIDI source ports and native PCM outputs as JSON. `--probe-pcm` checks supported stereo rate and format pairs without starting playback. Select a MIDI device by its displayed client and port names to reconnect across address changes. The default MIDI channel is 1.

`--list-devices` 以 JSON 列出 MIDI 输出端口和原生 PCM 播放设备。 `--probe-pcm` 在开始播放前查询设备支持的立体声采样率与格式组合。可按显示的客户端名和端口名选择 MIDI 设备，以便地址变化后重连。默认 MIDI 通道为 1。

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

既存の16 bitステレオ WAV も解析できます。しきい値は両試験で共通に保ちます。100件の中央値・p95 を集計し、負荷試験は xrun 0 件、遅延測定は p95 ≤ 20 ms が目標です。試験器を指定しない場合、集計の `latency` は `null` です。

The same analyzer accepts an existing 16-bit stereo WAV. Keep thresholds consistent across both rates. It reports median and nearest-rank p95 over the matched events. The load target is zero xruns, and the latency target is p95 ≤ 20 ms over 100 events. Without a fixture, the report records `latency: null`.

也可分析已有的 16 bit 立体声 WAV。两种采样率使用相同阈值。脚本汇总匹配事件的中位数与最近秩 p95。负载目标为零次 xrun，延迟目标为 100 次事件的 p95 ≤ 20 ms。未配置测试装置时，报告记为 `latency: null`。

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

[OpenSSH sshd_config](https://man.openbsd.org/sshd_config.5)

## MIDI CC

| CC | 日本語 | English | 简体中文 | Values |
| --- | --- | --- | --- | --- |
| 7 | 音源ゲイン | Synth gain | 音源增益 | −60–0 dB |
| 10 | パン | Pan | 声像 | 0 left · 64 center · 127 right |
| 11 | ミックスゲイン | Mix gain | 混音增益 | −60–0 dB |
| 16 | ディレイ時間 | Delay time | 延迟时间 | 1–2000 ms |
| 17 | フィードバック | Delay feedback | 延迟反馈 | 0–0.95 |
| 18 | ウェット量 | Delay mix | 延迟湿声比例 | 0–1 |
| 19 | ディレイ有効 | Delay enable | 延迟开关 | 0–63 off · 64–127 on |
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
