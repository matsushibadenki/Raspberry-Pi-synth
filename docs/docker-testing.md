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

## プリセット / Presets / 预设

```sh
cargo run --release --locked --bin synth -- --save-preset patch.json
cargo run --release --locked --bin synth -- --save-preset patch.json edited.json
cargo run --release --locked --bin synth -- 24:0 plughw:CARD=USB,DEV=0 --preset patch.json
```

1行目は初期音色を保存し、2行目は編集した JSON を検証して同じディレクトリ内でアトミックに置き換えます。3行目は起動時に読み込み、起動後は 250 ms ごとに変更を確認します。有効な変更は音声ブロックの境界で反映し、破損や削除があっても現在の音色を保持します。MIDI CC による変更は演奏中の設定に反映されます。

The first command saves the default patch. The second validates the edited JSON and atomically replaces the destination. The third loads the preset at startup and checks for changes every 250 ms. Valid changes apply at a block boundary. The active patch stays in use if the file is corrupted or removed. MIDI CC changes affect the playing patch.

第一条命令保存默认音色。第二条验证编辑后的 JSON 并原子替换目标文件。第三条启动时加载预设，之后每 250 ms 检查文件变更。有效变更在音频块边界生效，文件损坏或删除时保留当前音色。MIDI CC 变更会应用到演奏中的音色。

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

`status` には MIDI・PCM 接続状態、ボイス数、xrun 累計、実効サンプルレートと周期が入ります。`parameters` は平滑化の目標値です。`preset_name` は起動時に指定したファイル名の拡張子を除いた値で、未指定なら `null` です。

`status` includes MIDI and PCM connectivity, voice count, cumulative xruns, sample rate, and period. `parameters` contains smoothing targets. `preset_name` is the startup preset's file stem, or `null`.

`status` 包括 MIDI 和 PCM 连接状态、发音数、累计 xrun、实际采样率和周期。`parameters` 包含平滑过渡的目标值。`preset_name` 为启动时指定的预设文件名（不含扩展名），未指定时为 `null`。

[OpenSSH sshd_config](https://man.openbsd.org/sshd_config.5)

## MIDI CC

| CC | 日本語 | English | 简体中文 | Values |
| --- | --- | --- | --- | --- |
| 7 | 出力ゲイン | Output gain | 输出增益 | −60–0 dB |
| 70 | 波形 | Waveform | 波形 | 0–63 sine · 64–127 saw |
| 72 | リリース | Release | 释音 | 5–2000 ms |
| 73 | アタック | Attack | 起音 | 5–2000 ms |
| 74 | カットオフ | Cutoff | 截止频率 | 20–20,000 Hz |
| 75 | ディケイ | Decay | 衰减 | 5–2000 ms |
| 79 | サステイン | Sustain | 延音电平 | 0–1 |

波形・カットオフ・ゲイン・サステインは 10 ms で遷移します。ADSR の時間設定は各段階の開始時に適用します。

Waveform, cutoff, gain, and sustain ramp over 10 ms. Each ADSR duration is read when its stage starts.

波形、截止频率、增益和延音电平在 10 ms 内平滑过渡。各 ADSR 阶段在开始时读取对应的时长设置。

[Raspberry Pi OS](https://www.raspberrypi.com/software/operating-systems/) · [Docker multi-platform builds](https://docs.docker.com/build/building/multi-platform/)
