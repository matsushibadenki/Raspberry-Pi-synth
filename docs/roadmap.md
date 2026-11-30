# Raspberry Pi シンセサイザー実装ロードマップ

[日本語](#日本語) · [English](#english) · [简体中文](#简体中文)

## 日本語

[システム設計](../README.md) · [Docker テスト手順](docker-testing.md)

| 進捗 | 実装順 | 完了条件 |
| --- | --- | --- |
| 🟢 [Done] | ARM64 開発環境 | Docker で Rust のコンパイルと実行、ALSA の検出、48 kHz ステレオ PCM の仮想出力を確認済み。 |
| 🟠 [Next] | 1. 単音の Rust 音源 | ルートに `Cargo.toml` を追加し、ALSA から独立した音源で正弦波を生成する。48 kHz で MIDI ノート 69 が 440 Hz になり、Note Off 後に無音へ戻ることを Docker の `cargo test --workspace` で確認する。 |
| 🟠 [Next] | 2. MIDI 入力から PCM 出力まで接続 | ALSA Sequencer、有界イベントキュー、音源、ALSA PCM をつなぐ。模擬イベントで Note On・Off、velocity 0、ブロック内の発音位置、キュー飽和後の消音を検証し、ALSA `null` へ出力する。 |
| 🟠 [Next] | 3. 8 音ポリフォニーと音色 | 帯域制限した鋸歯状波、ローパス、ADSR、出力ゲインとピーク制限を追加する。9 音目のボイス再利用、同音連打、再利用前の Note Off、パラメーター変更の平滑化をテストする。 |
| 🟠 [Next] | 4. プリセットと復旧処理 | バージョン付き JSON の保存・読込、MIDI 入力切断時のボイス解放、PCM の xrun と再接続処理を実装する。破損プリセットの拒否、設定の保持、復旧後に無音から再開することをテストする。 |
| 🟠 [Next] | 5. 外部参照 API | 手順 4 の後に読み取り専用 API を追加し、Docker で応答と異常系を検証する。 |
| ⭕️ [Pending] | 実機での動作と性能 | 手順 2 の後に Pi 4 で単音を演奏し、手順 4 の後に USB の抜き差しを確認する。8 音と連続 CC で 30 分間 xrun 0 件、100 回の発音測定で p95 ≤ 20 ms を目標にする。 参照 API の SSH 接続と演奏への影響も確認する。 |
| 🔴 [Later] | 操作・出力の拡張 | 物理ノブ、小型表示器、I²S DAC、エフェクト。画面を追加する場合は英語・日本語・简体中文に対応する。 |

### 外部モニタリング

- **接続** — 同一 LAN 上の PC から SSH ローカル転送で接続する。Pi の API は `127.0.0.1:8765` で待ち受ける。閲覧専用の非管理者 SSH アカウントを公開鍵認証に限定し、ホスト鍵を検証する。シェル、SFTP、その他の転送を無効にし、Pi の API へのローカル TCP 転送のみ許可する。別ネットワークからは、必要になった時点で VPN 経由の SSH を追加する。
- **API** — `GET /api/v1/snapshot` は状態と現在の音色を同じ JSON スナップショットで返す。状態は音源の稼働状態、MIDI 入力・PCM 出力の接続状態、発音中のボイス数、起動後の xrun 累計、実効サンプルレート（Hz）と周期（フレーム）。パラメーターはブロック境界で適用済みの波形、カットオフ（Hz）、ADSR（時間は ms、サステインは 0–1）、出力ゲイン（dB）、プリセット名（未選択なら `null`）。書き込みメソッドは `405` を返す。
- **更新と障害時の表示** — 制御スレッドが最大 1 Hz で最新のスナップショットを公開し、HTTP 処理は別スレッドでそのコピーを返す。ネットワーク処理や JSON 生成は音声スレッドの外で行う。応答に起動ごとの `instance_id`、単調増加する `sequence`、取得からの経過時間 `age_ms` を含める。初回データの準備前、またはデータが 3 秒以上古い場合は `503` を返す。クライアントは 1 秒間隔の取得を基本とし、タイムアウトや `503` 時は最終値を古い値として表示し、再試行間隔を延ばす。
- **完了条件** — Docker で模擬データの JSON、適用済みパラメーターの反映、`405` と `503` を検証する。Pi では許可鍵でのみ接続でき、SSH アカウントからシェル・SFTP・他ポートへの転送ができないことを確認する。演奏中に 1 Hz で取得し、ネットワークを切断・再接続しても発音が継続し、xrun が増えないことを確認する。

[OpenSSH sshd_config](https://man.openbsd.org/sshd_config.5)

## English

[System design](design.en.md) · [Docker testing guide](docker-testing.md)

| Status | Implementation order | Acceptance criteria |
| --- | --- | --- |
| 🟢 [Done] | ARM64 development environment | Docker verified Rust compilation and execution, ALSA detection, and virtual output of 48 kHz stereo PCM. |
| 🟠 [Next] | 1. Single-voice Rust engine | Add the root `Cargo.toml` and generate a sine wave in an engine independent of ALSA. Verify with `cargo test --workspace` in Docker that MIDI note 69 produces 440 Hz at 48 kHz and Note Off returns to silence. |
| 🟠 [Next] | 2. MIDI-to-PCM path | Connect ALSA Sequencer, a bounded event queue, the engine, and ALSA PCM. Test Note On and Off, velocity zero, event placement within the block, and silence after queue overflow with simulated events. Output to ALSA `null`. |
| 🟠 [Next] | 3. Eight voices and sound shaping | Add band-limited sawtooth, low-pass filtering, ADSR, output gain, and peak limiting. Test ninth-note voice stealing, repeated notes, stale Note Off events, and parameter smoothing. |
| 🟠 [Next] | 4. Presets and recovery | Implement versioned JSON presets, voice release on MIDI disconnection, PCM recovery from xruns, and audio reconnection. Test malformed preset rejection, retention of active settings, and restart from silence. |
| 🟠 [Next] | 5. Remote read API | Add the read-only API after step 4 and test responses and failure cases in Docker. |
| ⭕️ [Pending] | Hardware and performance | Play a single voice on the Pi 4 after step 2 and verify USB reconnection after step 4. Target zero xruns during 30 minutes with eight voices and continuous CC, and p95 latency ≤ 20 ms across 100 measurements. Verify SSH access to the API and its effect on playback. |
| 🔴 [Later] | Controls and output options | Physical controls, compact display, I²S DAC, and effects. Support English, Japanese, and Simplified Chinese if a UI is added. |

### Remote monitoring

- **Connection**. Connect from a PC on the same LAN via SSH local forwarding. The API listens on `127.0.0.1:8765` on the Pi. Use a dedicated non-admin SSH account with public-key authentication and verify the host key. Disable shell, SFTP, and other forwarding. Allow local TCP forwarding only to the API. Add SSH over a VPN if access from another network is needed.
- **API**. `GET /api/v1/snapshot` returns status and current patch parameters in one JSON snapshot. Status includes engine state, MIDI and PCM connection state, active voice count, xruns since launch, effective sample rate in Hz, and period in frames. Parameters reflect the values applied at a block boundary, including waveform, cutoff in Hz, ADSR with times in ms and sustain from 0 to 1, output gain in dB, and preset name or `null`. Write methods return `405`.
- **Updates and failures**. The control thread publishes the latest snapshot at up to 1 Hz. A separate HTTP thread copies and serializes it. Include a per-launch `instance_id`, monotonically increasing `sequence`, and snapshot `age_ms`. Return `503` before the first snapshot or when it is at least three seconds old. Clients normally poll once a second. On timeout or `503`, mark the last values as stale and back off.
- **Acceptance**. In Docker, verify the JSON with simulated data, applied parameter updates, and `405` and `503` responses. On the Pi, verify authorized-key access and that the account cannot open a shell, SFTP, or forward to other ports. Poll at 1 Hz during playback and disconnect and reconnect the client network. Playback should continue without additional xruns.

[OpenSSH sshd_config](https://man.openbsd.org/sshd_config.5)

## 简体中文

[系统设计](design.zh-CN.md) · [Docker 测试指南](docker-testing.md)

| 进度 | 实现顺序 | 验收条件 |
| --- | --- | --- |
| 🟢 [Done] | ARM64 开发环境 | 已在 Docker 中验证 Rust 编译与运行、ALSA 库检测和 48 kHz 立体声 PCM 虚拟输出。 |
| 🟠 [Next] | 1. Rust 单音引擎 | 在根目录添加 `Cargo.toml`，用独立于 ALSA 的引擎生成正弦波。在 Docker 中运行 `cargo test --workspace`，确认 48 kHz 采样率下 MIDI 音符 69 对应 440 Hz，Note Off 后恢复静音。 |
| 🟠 [Next] | 2. MIDI 到 PCM 的信号路径 | 连接 ALSA Sequencer、有界事件队列、音频引擎和 ALSA PCM。用模拟事件验证 Note On、Note Off、力度为 0、事件在音频块内的位置和队列溢出后的静音，并输出到 ALSA `null`。 |
| 🟠 [Next] | 3. 8 音复音与音色 | 添加带限锯齿波、低通滤波、ADSR、输出增益和峰值限制。验证第 9 个音符的发音单元复用、同音连击、过期 Note Off 和参数平滑。 |
| 🟠 [Next] | 4. 预设与故障恢复 | 实现带版本号的 JSON 预设、MIDI 输入断开时释放发音单元，以及 PCM xrun 恢复和音频设备重连。验证损坏预设会被拒绝，当前设置得以保留，恢复播放时从静音开始。 |
| 🟠 [Next] | 5. 远程只读 API | 第 4 步之后添加只读 API，并在 Docker 中验证响应及异常情况。 |
| ⭕️ [Pending] | 实机与性能 | 第 2 步后在 Pi 4 上验证单音演奏，第 4 步后验证 USB 重连。目标是在 8 音和连续 CC 下运行 30 分钟且无 xrun，100 次起音测量的 p95 延迟 ≤ 20 ms。 验证通过 SSH 访问 API，以及监控对演奏的影响。 |
| 🔴 [Later] | 操作与输出扩展 | 实体旋钮、小型显示屏、I²S DAC 和效果器。若添加界面，支持英语、日语与简体中文。 |

### 远程监控

- **连接**。同一局域网内的电脑通过 SSH 本地端口转发访问 Pi。API 监听 Pi 的 `127.0.0.1:8765`。使用专用非管理员账户和公钥认证，并验证主机密钥。禁用 Shell、SFTP 和其他转发，仅允许转发到 API 的本地 TCP 连接。如需跨网络访问，再通过 VPN 建立 SSH 连接。
- **API**。`GET /api/v1/snapshot` 在同一份 JSON 快照中返回运行状态与当前音色。状态包括引擎运行状态、MIDI 输入与 PCM 输出连接状态、当前发音数、启动后累计 xrun、实际采样率（Hz）和周期（帧）。参数返回已在音频块边界生效的波形、截止频率（Hz）、ADSR（时间为 ms，延音电平为 0–1）、输出增益（dB）与预设名称（未选中时为 `null`）。写入方法返回 `405`。
- **更新与异常处理**。控制线程以最高 1 Hz 发布最新快照，独立的 HTTP 线程复制并序列化数据。响应包含每次启动时生成的 `instance_id`、单调递增的 `sequence` 和快照年龄 `age_ms`。首份快照尚未生成或数据已超过或达到 3 秒时返回 `503`。客户端通常每秒查询一次。超时或收到 `503` 时，将上次数据标为过期并延长重试间隔。
- **验收**。在 Docker 中用模拟数据验证 JSON、已生效的参数更新，以及 `405` 和 `503` 响应。在 Pi 上验证只有授权密钥可以访问，且该账户无法打开 Shell、SFTP 或转发到其他端口。演奏时以 1 Hz 查询并断开、恢复客户端网络，确认播放持续且 xrun 计数没有增加。

[OpenSSH sshd_config](https://man.openbsd.org/sshd_config.5)
