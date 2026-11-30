# 移植した音源とエフェクト / Ported instruments and effects / 移植的音源与效果

```sh
cargo run --release --locked --bin synth -- \
  --midi-names "Controller name" "Port name" hw:CARD=USB,DEV=0 \
  --instrument strings --chorus-mix 0.20 --reverb-mix 0.15 --sample-rate 48000
```

## 日本語

Pi 5 で実行し、MIDI ポート名と DAC 名を環境に合わせて変更してください。UMP 入力では同じ音源とエフェクトのオプションを `--ump` に追加できます。音源は起動時に選択され、各 UMP ルートが独立した状態を持ちます。

| `--instrument` | 音源 | 主な演奏操作 |
| --- | --- | --- |
| `basic`（既定） | 既存の8音ポリフォニック音源 | 従来の CC・ピッチベンド |
| `piano` | Piano F1 のハンマー・弦・響板・共鳴モデル | CC64 ダンパーペダル、CC67 ソフトペダル |
| `spectral` | Spectral Dynamics Synthesis の倍音拡散・側帯波合成 | CC1 動き、CC64 サステイン、CC74 明るさ、ピッチベンド |
| `strings` | Strings の弓弦ウェーブガイド・胴鳴り・ルーム処理 | CC1 表現、CC64 サステイン、CC68 レガート、CC74 明るさ、CC80 ピチカート、CC81 スピッカート、ピッチベンド |
| `analog` | Synth の信号経路を参考にした2基のオシレーター・非線形4段ラダー・VCA | 既存の ADSR・カットオフ・波形 CC、ピッチベンド |

`--chorus-mix` は Dimension 由来のステレオコーラス、`--reverb-mix` は Sky 由来の8ディレイ FDN リバーブを有効にします。値は 0〜1 です。対応オプションを指定した場合、CC93 でコーラス、CC91 でリバーブのミックスを演奏中に変更できます。バッファは起動時に確保します。

プリセットと Program Change は選択中の音源に設定を適用します。ピアノ・スペクトル・ストリングスで共通に反映されるのは音源ゲイン、パン、ミックスゲイン、ディレイです。音源の種類、コーラスとリバーブのミックス、音源固有の演奏 CC はプリセットに保存されません。ピアノは固定調律です。

音源は ALSA の 44.1〜384 kHz 経路で動く構成です。Pi 5 実機での音色比較、384 kHz 時の発音数・xrun・CPU 負荷の測定は保留中です。追加エフェクトとパッチグラフは `--effects-graph` で指定できます。 [使用方法](effects-graph.md)

## English

Run the example on the Pi 5 with your MIDI port and DAC names. The same options work with `--ump`. The instrument is selected at startup and each UMP route has independent state.

| `--instrument` | Engine | Performance controls |
| --- | --- | --- |
| `basic` (default) | Existing eight-voice synth | Existing CC and pitch bend |
| `piano` | Piano F1 hammer, strings, soundboard, and resonance | CC64 damper, CC67 soft pedal |
| `spectral` | Spectral Dynamics Synthesis partial diffusion and sidebands | CC1 motion, CC64 sustain, CC74 brightness, pitch bend |
| `strings` | Strings bowed waveguide, body, and room | CC1 expression, CC64 sustain, CC68 legato, CC74 brightness, CC80 pizzicato, CC81 spiccato, pitch bend |
| `analog` | Synth-inspired dual oscillators, nonlinear four-pole ladder, and VCA | Existing ADSR, cutoff, and waveform CC, plus pitch bend |

`--chorus-mix` enables the Dimension-derived stereo chorus and `--reverb-mix` enables the Sky-derived eight-delay FDN reverb. Values range from 0 to 1. Providing the corresponding option also enables live mix control via CC93 for chorus and CC91 for reverb. Buffers are allocated at startup.

Presets and Program Change apply to the selected instrument. Piano, spectral, and strings share instrument gain, pan, mix gain, and delay settings. Presets do not store instrument selection, chorus/reverb mix, or instrument-specific performance controls. Piano uses fixed tuning.

The engines use the 44.1–384 kHz ALSA path. Listening comparisons and Pi 5 measurements for polyphony, xruns, and CPU load at 384 kHz are pending. Use `--effects-graph` for additional Synth effects and patch routing. [Usage](effects-graph.md)

## 简体中文

在 Pi 5 上运行示例时，请替换 MIDI 端口和 DAC 名称。`--ump` 同样支持这些选项。音源在启动时选择，各 UMP 路由拥有独立状态。

| `--instrument` | 音源 | 演奏控制 |
| --- | --- | --- |
| `basic`（默认） | 原有八复音合成器 | 原有 CC 和弯音 |
| `piano` | Piano F1 琴槌、琴弦、音板和共鸣模型 | CC64 制音踏板、CC67 弱音踏板 |
| `spectral` | Spectral Dynamics Synthesis 的分音扩散和边带合成 | CC1 频谱运动、CC64 延音、CC74 亮度、弯音 |
| `strings` | Strings 的弓弦波导、琴体共鸣和房间效果 | CC1 表情、CC64 延音、CC68 连奏、CC74 亮度、CC80 拨弦、CC81 跳弓、弯音 |
| `analog` | 参考 Synth 的双振荡器、非线性四极梯形滤波器和 VCA | 原有 ADSR、截止频率和波形 CC，以及弯音 |

`--chorus-mix` 启用源自 Dimension 的立体声合唱，`--reverb-mix` 启用源自 Sky 的八延迟线 FDN 混响。取值为 0 至 1。指定对应选项后，可用 CC93 实时改变合唱混合比例，用 CC91 改变混响混合比例。缓冲区在启动时分配。

预设和 Program Change 应用于当前选定的音源。钢琴、频谱和弦乐共用音源增益、声像、混音增益和延迟设置。预设不会保存音源选择、合唱与混响比例或各音源特有的演奏控制。钢琴使用固定调律。

音源使用 44.1–384 kHz ALSA 路径。音色对比以及 Pi 5 上 384 kHz 的复音数、xrun 和 CPU 负荷仍待验证。使用 `--effects-graph` 加载更多 Synth 效果及连接图。 [使用说明](effects-graph.md)

[Piano F1 MIT license](../engines/piano/LICENSE) · [Roadmap](roadmap.md)
