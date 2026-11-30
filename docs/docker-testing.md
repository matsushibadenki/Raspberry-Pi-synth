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
