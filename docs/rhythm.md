# リズムマシン / Drum machine / 鼓机

```sh
target/release/synth 20:0 hw:CARD=DAC,DEV=0 \
  --instrument sampler --sample-bank drums.json --rhythm pattern.json \
  --sample-rate 384000
```

`pattern.json`

```json
{
  "bpm": 120,
  "steps_per_beat": 4,
  "swing": 0.16,
  "patterns": [
    [
      [{"note": 36, "velocity": 112}, {"note": 42, "velocity": 75}],
      [],
      [{"note": 42, "velocity": 63}],
      [],
      [{"note": 38, "velocity": 104}, {"note": 42, "velocity": 81}],
      [],
      [{"note": 42, "velocity": 66}],
      []
    ],
    [
      [{"note": 36, "velocity": 112}],
      [{"note": 42, "velocity": 55}],
      [{"note": 36, "velocity": 86}],
      [{"note": 38, "velocity": 110}]
    ]
  ]
}
```

| MIDI CC | 操作 / Action / 操作 |
| --- | --- |
| 76 | 開始・停止 / Start or stop / 启动或停止 |
| 77 | パターン番号（0から） / Pattern index (zero-based) / 节奏型编号（从 0 开始） |
| 78 | テンポ、30〜300 BPM / Tempo, 30–300 BPM / 速度，30 至 300 BPM |
| 79 | スウィング、0〜0.75 / Swing, 0–0.75 / 摇摆，0 至 0.75 |

### 日本語

サンプルバンクに例の MIDI ノート 36、38、42 を割り当て、対象ルートへ CC76 のオンを送信して再生を開始します。停止時は連打だけが止まり、鳴っているサンプルは余韻まで再生されます。再開は先頭からです。演奏中に選んだパターンは現在のパターンの終端で切り替わります。テンポとスウィングは、次のステップから新しい間隔に反映します。

各パターンは1〜128ステップで、空のステップは休符です。1ステップに最大8打、1拍に1〜16ステップを設定できます。スウィングは、交互に標準のステップ間隔へ指定した割合を加減します。リズムの打音は一度だけ再生されます。対応するサンプルがない打音は無音です。手弾きの MIDI ノートと合わせてルートごとに最大8音を共有します。既定の内部クロックはオーディオのサンプル位置を基準に動きます。

### English

Map MIDI notes 36, 38 and 42 in the sample bank, then send CC76 on to the target route. Stopping lets ringing samples finish. Starting again begins at the first step. While running, pattern changes take effect when the current pattern ends. Tempo and swing affect the interval measured from the next step.

A pattern has 1–128 steps, with up to eight hits per step and 1–16 steps per beat. An empty step is a rest. Swing adds and subtracts the selected fraction of the straight step interval on alternate steps. Hits are one-shots. A hit with no matching sample is silent. Each route shares eight voices between sequenced and manually played notes. The default internal clock follows audio sample positions.

### 简体中文

在采样库中分配示例的 MIDI 音符 36、38 和 42，并向目标路由发送 CC76 开启值。停止后已发声的样本会播放至结束。再次启动时从第一步开始。播放期间选择的节奏型在当前节奏型结束时切换。速度和摇摆从下一步起用于计算后续间隔。

每个节奏型含 1 至 128 步，每步最多 8 击，每拍可设 1 至 16 步。空步为休止。摇摆在相邻步交替增加和减少指定比例的等分步长。每击播放一次，未匹配样本的击打无声。每个路由的编排与手动演奏共用八复音。默认内部时钟基于音频采样位置。

## 外部同期 / External sync / 外部同步

`pattern.json` のトップレベルに `"clock": "midi"` を追加します。外部機器から Timing Clock と Start／Continue／Stop を送り、曲中の位置を指定する場合は Song Position Pointer を使います。UMP では同じグループの全ルートに届きます。外部同期中のテンポと開始・停止は送信側で操作します。1拍のステップ数は 1、2、3、4、6、8、12 のいずれかで、スウィングは受信パルス単位です。入力や PCM の切断後は Start または Continue で再開します。

Add `"clock": "midi"` at the top level of `pattern.json`. Send Timing Clock and Start, Continue, or Stop from the source. Use Song Position Pointer to cue a position. On UMP, transport reaches all routes in its group. The source controls transport and tempo in this mode. Use 1, 2, 3, 4, 6, 8, or 12 steps per beat. Swing follows received pulse boundaries. After MIDI or PCM disconnects, send Start or Continue to resume.

在 `pattern.json` 顶层加入 `"clock": "midi"`。外部设备发送 Timing Clock 与 Start、Continue 或 Stop，定位时使用 Song Position Pointer。UMP 同组的所有路由接收传输控制。此模式下由外部设备控制播放和速度。每拍可设为 1、2、3、4、6、8 或 12 步，摇摆对齐到收到的时钟脉冲。MIDI 或 PCM 断开后，发送 Start 或 Continue 恢复播放。

[MIDI Association · System messages](https://midi.org/summary-of-midi-1-0-messages) · [MIDI Association · UMP addressing](https://midi.org/details-about-midi-2-0-midi-ci-profiles-and-property-exchange-updated-june-2023)

[Rust API · `rhythm::{Sequence, Sequencer}`](../src/rhythm.rs) · [サンプルバンク / Sample banks / 采样库](sampler.md)

## ソングモード / Song mode / 歌曲模式

パターン JSON のトップレベルに追加します。以下はパターン0を2回、パターン1を1回再生して停止する例です。

Add this to the pattern JSON to play pattern 0 twice and pattern 1 once before stopping.

将以下配置加入节奏型 JSON，节奏型 0 播放两遍，节奏型 1 播放一遍后停止。

```json
"song": {
  "loop": false,
  "sections": [
    {"pattern": 0, "repeats": 2},
    {"pattern": 1}
  ]
}
```

| MIDI CC | 操作 / Action / 操作 |
| --- | --- |
| 77 | 単一パターンへ切り替え / Select a single pattern / 切换至单一节奏型 |
| 82 (on) | ソングの先頭へ切り替え / Select song from its first section / 切换到歌曲开头 |

ソングがある場合は起動時に選択されます。再生中の切り替えは現在のパターンの終端で反映します。既定では最後から先頭へループします。外部 MIDI Clock では Song Position Pointer をソング内の位置へ変換し、Start で先頭へ戻ります。最大128セクション、各パターンは1〜128回繰り返せます。

A configured song is selected at startup. Live selection changes take effect at the next pattern boundary. Songs loop by default. With external MIDI Clock, Song Position Pointer locates a position in the selected song and Start returns to the first section. A song can contain up to 128 sections, with 1–128 repeats per section.

配置歌曲后启动时默认选中。播放时的切换在当前节奏型结束后生效。歌曲默认循环。使用外部 MIDI Clock 时，可用 Song Position Pointer 定位歌曲位置，Start 返回首段。最多支持 128 个段落，每段可重复 1 至 128 次。
