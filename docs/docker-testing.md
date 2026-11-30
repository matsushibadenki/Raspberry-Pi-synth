# Raspberry Pi Docker テスト / Docker testing / Docker 测试

[日本語](#日本語) · [English](#english) · [简体中文](#简体中文)

## 日本語

Docker Engine と Compose v2 を起動し、プロジェクトのルートから以下を実行します。

```sh
docker compose run --build --rm pi-test
docker compose run --rm pi-test sh
docker compose run --rm pi-test cargo test --workspace
```

1行目は Linux ARM64 上で Rust のコンパイルと実行、ALSA 開発ライブラリの検出、48 kHz ステレオ PCM の `null` 出力を確認します。2行目は調査用のシェルを開きます。3行目はルートに `Cargo.toml` を追加した後に使います。

コンテナは Raspberry Pi OS Lite 64-bit と同系統の Debian Trixie をベースにしています。ARM64 以外のホストでは ARM64 のエミュレーションが必要です。USB MIDI・オーディオの認識と再接続、発音遅延、xrun、GPIO・I²S は実機で確認します。

## English

Start Docker Engine with Compose v2. From the project root, run the first command above to compile and run a Rust probe on Linux ARM64, find the ALSA development library, and stream 48 kHz stereo PCM to the ALSA `null` device. The second command opens a shell. The third runs application tests once a root `Cargo.toml` exists.

The container uses Debian Trixie, the base of 64-bit Raspberry Pi OS Lite. Hosts with a different CPU architecture require ARM64 emulation. Validate USB MIDI and audio detection and reconnection, latency, xruns, GPIO, and I²S on the Pi.

## 简体中文

启动 Docker Engine 和 Compose v2，从项目根目录执行上面的命令。第一条在 Linux ARM64 上编译并运行 Rust 探针，检测 ALSA 开发库，并将 48 kHz 立体声 PCM 写入 ALSA `null` 设备。第二条打开调试终端。根目录添加 `Cargo.toml` 后，可以用第三条执行应用测试。

容器使用 64 位 Raspberry Pi OS Lite 所基于的 Debian Trixie。其他架构的宿主机需要 ARM64 模拟。USB MIDI 和音频设备的识别与重连、延迟、xrun、GPIO 和 I²S 需在实机上验证。

[Raspberry Pi OS](https://www.raspberrypi.com/software/operating-systems/) · [Docker multi-platform builds](https://docs.docker.com/build/building/multi-platform/)
