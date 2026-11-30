# エフェクトのパッチグラフ / Effects patch graph / 效果连接图

```sh
cargo run --release --locked --bin synth -- \
  --midi-names "Controller name" "Port name" hw:CARD=USB,DEV=0 \
  --instrument analog --effects-graph docs/examples/synth-effects.json \
  --sample-rate 384000 --pcm-format s32
```

## 日本語

`--effects-graph PATH` で Synth のバージョン1のパッチ JSON を起動時に読み込みます。付属の例はドライ信号とリング変調を並列ミックスし、ピンポンディレイ、ルーパーの順に通します。DAC が対応するサンプルレートと PCM 形式を指定してください。`--ump` でも同じグラフを使えます。

グラフは従来のパン、ゲイン、エフェクトの後段に入り、UMP ルートごとに独立した状態を持ちます。起動時に循環、無効なポート、入力の重複を検証し、出力までつながるノードのみ準備します。並列経路はミキサーでリング変調の24サンプルの処理遅延を補正します（384 kHz で約 0.063 ms）。従来のプリセットと Program Change は既存パラメーターに作用します。

ループは最長12秒で、上限に達すると再生に移ります。録音はメモリー内に保持され、PCM の再初期化で消去されます。グラフ全体の履歴バッファは、全ルート合計で起動時に 256 MiB の上限を確認します。

## English

`--effects-graph PATH` loads a Synth version 1 JSON patch at startup. The example mixes dry and ring-modulated paths in parallel, then runs ping-pong delay and the looper. Choose a sample rate and PCM format supported by your DAC. The same graph works with `--ump`.

The graph follows the existing pan, gain, and effects. Each UMP route owns independent processor state. Startup validates cycles, invalid ports, and duplicate inputs and prepares only the nodes feeding the output. The mixer compensates for the ring modulator’s 24-sample processing latency (about 0.063 ms at 384 kHz). Existing presets and Program Change continue to control the existing parameters.

A loop holds up to 12 seconds and begins playback when it reaches capacity. Recordings live in memory and are cleared when PCM is reinitialized. Startup checks an aggregate 256 MiB budget for graph history buffers across routes.

## 简体中文

`--effects-graph PATH` 在启动时加载 Synth 第 1 版 JSON 补丁。示例并行混合干声与环形调制信号，再依次通过乒乓延迟和循环录音器。请选择 DAC 支持的采样率和 PCM 格式。`--ump` 同样支持该连接图。

连接图位于原有的声像、增益和效果之后。各 UMP 路由拥有独立状态。启动时检查循环依赖、无效端口和重复输入，仅准备连接到输出的节点。混音器补偿环形调制器的 24 采样处理延迟（384 kHz 时约 0.063 毫秒）。现有预设和 Program Change 继续控制原有参数。

循环最长 12 秒，到达上限时自动播放。录音存于内存，PCM 重新初始化时清除。启动时检查各路由连接图的历史缓冲区，总预算为 256 MiB。

## 演奏中の切り替え / Live reload / 实时重载

```sh
mv new-graph.json docs/examples/synth-effects.json
kill -USR2 <synth-pid>
```

`--effects-graph` に指定したファイルを更新して、起動時に表示される PID に SIGUSR2 を送ります。部分書き込みを避けるには、同じファイルシステム上の完成済みファイルで置き換えてください。別スレッドが全ルート分を読み込み・検証・確保し、準備に失敗した場合は旧グラフを維持します。成功時は PCM ブロック境界で切り替えます。同じノード番号・エフェクトモード・上流配線を持つノードは、ディレイや残響の履歴、録音ループと再生位置を引き継ぎます。配線やモードの変更による出力の段差は約5 msで補正します。

外したコーラス、ディレイ、リバーブの余韻は、旧グラフの出力へのゲインで新しい出力に加えます。余韻の処理は最大4秒で、最後の1秒でフェードします。複数のエフェクトを直列で外した場合は、各エフェクトの余韻を個別に加えます。次の再読み込みはこの余韻処理の終了後に行います。

Update the file passed to `--effects-graph` and send SIGUSR2 to the PID printed at startup. Rename a completed file on the same filesystem to avoid partial writes. A worker reads, validates, and prepares all routes. On failure, playback continues with the previous graph. A successful swap happens at a PCM block boundary. Nodes with the same ID, effect mode, and upstream wiring retain their delay and reverb history, recorded loops, and playback position. A short correction smooths discontinuities from wiring or mode changes over about 5 ms.

Removed chorus, delay, and reverb nodes feed their wet tails into the new output using the old graph’s return gains. Tails run for up to four seconds, fading during the last second. When several effects are removed from a chain, their tails are mixed independently. Further reloads wait for this tail processing to finish.

更新 `--effects-graph` 指定的文件，然后向启动时显示的进程 PID 发送 SIGUSR2。可在同一文件系统中用已写完的文件重命名替换，避免读取到不完整内容。工作线程读取文件、验证并为所有路由准备缓冲区，失败时继续使用旧连接图。成功后在 PCM 块边界切换。编号、效果模式及上游连线相同的节点保留延迟和残响历史、录音循环及播放位置。连线或模式变更产生的输出突变在约 5 毫秒内平滑。

移除的合唱、延迟和混响节点按旧图的返回增益将余音混入新输出。余音最多持续 4 秒，在最后一秒淡出。串联移除多个效果时，各节点的余音独立混合。下一次重载会等到余音处理结束。

配線とモードが同じグラフは、パラメーターを変えても履歴を保持します。ディレイ時間、リバーブのプリディレイ、コーラスの読み出し位置は約10 msでクロスフェードします。ミキサーのゲイン、ウェット／ドライ、フィードバックなどの連続値は約10 msで平滑化します。連続した時間変更では進行中のクロスフェード後に最新の値を適用します。有効なリング変調ノードはミックスがゼロでも24サンプルの経路遅延を維持します。

Parameter edits keep history when wiring and modes match. Delay time, reverb pre-delay, and chorus read positions crossfade over about 10 ms. Mixer gain, wet/dry mix, feedback, and other continuous controls slew over about 10 ms. If more time changes arrive during a crossfade, the latest target is applied after the active fade. An enabled ring modulator retains its 24-sample path latency at zero mix.

连线与模式一致时，修改参数会保留历史。延迟时间、混响预延迟以及合唱读取位置在约 10 毫秒内交叉淡化。混音增益、干湿比、反馈等连续参数在约 10 毫秒内平滑变化。交叉淡化期间收到新的时间值时，在当前淡化完成后采用最新值。启用的环形调制节点在混合量为零时仍保持 24 个采样的处理延迟。

## ノード / Nodes / 节点

| `kind` | ノード / Node / 节点 | `mode` 順 / Ordered modes / 模式顺序 |
| ---: | --- | --- |
| 0 | ステレオ入力 / Stereo input / 立体声输入 | 0 |
| 1 | Dimension | Dimension, Flange +, Flange − |
| 2 | Sky | Hall, Plate, Cloud, Shimmer |
| 3 | Time | Digital, Tape, Bucket, Ping-pong |
| 4 | Echo / Pedal | Digital, Tape, Reverse, Loop |
| 5 | Ring | Sine LFO Low, Triangle LFO Low, Sine LFO High, Triangle LFO High |
| 6 | Studio | Chorus, Flange, Dynamic delay |
| 7 | 2入力ミキサー / Two-input mixer / 双输入混音器 | 0 |
| 8 | ステレオ出力 / Stereo output / 立体声输出 | 0 |

音声は `in` に接続し、ミキサーでは `a` と `b` を使います。各ポートには1本の入力を接続できます。設定値は Synth と同じ順序で、範囲は 0〜1 です。

Connect to `in`, or to `a` and `b` on the mixer. Each port accepts one connection. Control values use Synth’s parameter order and the 0–1 range.

音频连接到 `in`，混音器使用 `a` 和 `b`。每个端口允许一条输入连接。参数沿用 Synth 的顺序，取值为 0 至 1。

## 演奏中の MIDI CC / Live MIDI CC / 实时 MIDI CC

| CC | 操作 / Action / 操作 |
| ---: | --- |
| 91 | リバーブのミックス / Reverb mix / 混响比例 |
| 93 | Dimension のミックス / Dimension mix / Dimension 混合比例 |
| 102 | 録音・再生・重ね録り / Record, play, overdub / 录音、播放、叠录 |
| 103 | 録音終了または停止 / Finish recording or stop / 结束录音或停止 |
| 104 | ループ消去 / Clear loop / 清除循环 |
| 105 | 逆再生 / Reverse / 反向播放 |
| 106 | 半速再生 / Half speed / 半速播放 |

CC102〜104 はオフからオンへの切り替えで実行します。CC105・106 はオンの間だけ有効です。MIDI 1.0 のオンは64以上、MIDI 2.0 は `0x80000000` 以上です。CC91・93 は有効な対応ノードと従来のエフェクトに作用します。

CC102–104 trigger on the off-to-on transition. CC105–106 stay active while on. The threshold is 64 for MIDI 1.0 and `0x80000000` for MIDI 2.0. CC91 and CC93 affect the corresponding enabled graph nodes and legacy effects.

CC102 至 CC104 在从关切换为开时触发。CC105 和 CC106 在开启时生效。MIDI 1.0 的开启阈值为 64，MIDI 2.0 为 `0x80000000`。CC91 和 CC93 作用于对应的已启用节点和原有效果。


### エフェクト別の連続操作 / Continuous controls by effect / 各效果的连续控制

| ノード / Node / 节点 | 時間 / Time / 时间 | 出力ゲイン / Output gain / 输出增益 | ミックス / Mix / 干湿比 |
| --- | --- | ---: | ---: |
| Dimension | CC20 — Dimension 8–26 ms / Flange 0.3–12 ms | 21 | 22 |
| Sky | CC23 — pre-delay 0–200 ms | 24 | 25 |
| Time | CC26 — 25–2000 ms | 27 | 28 |
| Echo / Pedal | CC29 — 25–2000 ms (Digital, Tape, Reverse) | 30 | 31 |
| Ring | — | 86 | 87 |
| Studio | CC109 — Chorus 8–26 ms / Flange 0.7–9.7 ms / Dynamic 25–2000 ms | 110 | 111 |
| Mixer | — | 107 (A), 108 (B) | — |

時間とミックスは CC の全範囲を使います。出力ゲインは 0〜2 倍で、MIDI 1.0 の64、MIDI 2.0 の `0x80000000` が等倍です。ミキサーの A/B は 0〜1 倍です。リング変調とルーパーには時間 CC がなく、Loop モードの CC29 は録音済みループの長さに影響しません。CC は有効かつ出力につながるノードにのみ適用され、UMP では受信したルート内で反映します。

Time and mix use the full CC range. Output gain ranges from 0× to 2×, with unity at MIDI 1.0 value 64 or MIDI 2.0 value `0x80000000`. Mixer input gains range from 0× to 1×. Ring and Loop have no time control. CC29 leaves the recorded loop length unchanged in Loop mode. Controls apply to enabled nodes that feed the output and stay within the receiving UMP route.

时间和干湿比使用 CC 的完整范围。输出增益为 0 至 2 倍，MIDI 1.0 的 64 或 MIDI 2.0 的 `0x80000000` 对应 1 倍。混音器 A/B 输入增益为 0 至 1 倍。环形调制和循环录音模式无时间控制，Loop 模式下 CC29 不改变已录循环的长度。CC 仅作用于已启用且连接到输出的节点，并在接收的 UMP 路由内生效。

時間は約10 msでクロスフェードし、ゲインとミックスは同じ時間で平滑化します。変更は演奏中の状態に適用され、CC112 で明示的に保存できます。

Time changes crossfade over about 10 ms, and gain and mix changes ramp over the same interval. Changes apply to live state. Send CC112 to save them to JSON.

时间变化在约 10 毫秒内交叉淡化，增益和干湿比在同一时间内平滑变化。修改作用于演奏状态。发送 CC112 可保存到 JSON。


### 設定の保存 / Save live controls / 保存实时参数

| CC | 保存操作 / Save action / 保存操作 |
| ---: | --- |
| 112 | MIDI 1.0 は 0 → 127、MIDI 2.0 は `0x00000000` → `0xFFFFFFFF` / Send off, then on / 先发送关，再发送开 |

CC112 を、保存したい UMP グループと MIDI チャンネルに送ります。MIDI 1.0 の ALSA Sequencer では選択中のチャンネルが対象です。指定した `--effects-graph` の JSON に、ディレイ時間、エフェクトの出力ゲインとミックス、ミキサー入力のゲインの目標値を `routeControls` として書き込みます。次回、同じグループとチャンネルで起動すると復元します。録音済みループと音声履歴はメモリー内に保持されます。

Send CC112 to the UMP group and MIDI channel you want to save. With the MIDI 1.0 ALSA Sequencer, this is the selected channel. The worker writes delay time, effect output gain and mix, and mixer input gain targets to `routeControls` in the JSON passed to `--effects-graph`. They are restored when the same group and channel start again. Recorded loops and audio history stay in memory.

向要保存的 UMP 组和 MIDI 通道发送 CC112。MIDI 1.0 ALSA Sequencer 使用选中的通道。工作线程将延迟时间、效果输出增益和干湿比、混音器输入增益的目标值写入 `--effects-graph` 指定 JSON 的 `routeControls`。下次使用相同的组和通道启动时恢复。已录循环和音频历史保留在内存中。

保存結果はログに出ます。読み込み後に JSON が外部で変更されていた場合は保存を中止します。編集を取り込む場合は SIGUSR2 で再読み込みし、反映後に改めて保存してください。

The process logs the result. Saving is rejected if the JSON has changed on disk since it was loaded. To keep those edits, reload with SIGUSR2, then request the save again.

进程会记录保存结果。如果 JSON 在加载后被外部修改，保存会中止。若要保留外部编辑，请先通过 SIGUSR2 重载，再重新请求保存。

### エフェクトプリセット / Effect programs / 效果预设

1. 対象ルートに Bank Select と Program Change を送ります。空きスロットを選んだ場合は、現在のエフェクト設定を維持します。
2. ディレイ時間、ゲイン、ミックスを調整し、**CC113 をオフ→オン**で送ります。最後に指定したバンク／プログラムへ保存し、保存成功のログが出た後から選択できます。
3. 同じルートで Program Change を送ると、対応する設定を適用します。ディレイ、残響、録音済みループとその再生位置は引き継ぎます。

MIDI 1.0 では従来どおり CC0／CC32 と Program Change、MIDI 2.0 ではバンク付き Program Change を使えます。MIDI 2.0 でバンクを省略すると直前のエフェクトバンクを使います。エフェクトプリセットは `effectPrograms` にルート別の `bank:program`（プログラム番号は0始まり）で保存されます。音色プリセットと独立して同じイベントに反応します。CC112 は引き続き起動時のルート設定を保存します。

Send Bank Select and Program Change on the target route, then adjust the effects and send **CC113 off, then on**. An empty slot leaves current effect settings in place. The worker saves the last requested bank and program. After the success log, that program can be recalled on the same route. Recall retains delay and reverb history, recorded loops, and loop position.

MIDI 1.0 uses CC0/CC32 and Program Change. MIDI 2.0 can carry the bank within Program Change and uses the last effect bank when the bank is omitted. Slots are saved under `effectPrograms` by route and zero-based `bank:program` and are selected independently of instrument presets. CC112 still saves the route’s startup settings.

向目标路由发送 Bank Select 和 Program Change，调整效果后发送 **CC113 关→开**。选择空槽时保留当前效果设置。工作线程按最后指定的音色库和程序保存，成功日志出现后可在同一路由调用。调用时保留延迟与混响历史、已录循环和播放位置。

MIDI 1.0 使用 CC0／CC32 和 Program Change。MIDI 2.0 可在 Program Change 中携带音色库，省略时沿用上一个效果音色库。预设按路由和从零开始的 `bank:program` 保存到 `effectPrograms`，并独立于乐器预设进行选择。CC112 仍用于保存路由启动设置。

### 音色を維持した呼び出し / Effect-only recall / 仅调用效果

| CC | 操作 / Action / 操作 |
| ---: | --- |
| 114 | エフェクトバンク上位7ビット / Effect bank MSB / 效果库高7位 |
| 115 | エフェクトバンク下位7ビット / Effect bank LSB / 效果库低7位 |
| 116 | エフェクトプリセットの呼び出し / Recall effect program / 调用效果预设 |

バンク130・プログラム5を呼び出すには、同じルートに CC114=1、CC115=2、CC116=5 を送ります。番号は0始まりです。エフェクト専用バンクの初期値は0で、再指定するまで保持します。MIDI 2.0 UMP では値の上位7ビットを使います。例えば値5は `0x0A000000` です。

CC114・115 はバンクを指定し、CC116 を受けた時点で呼び出します。空きスロットの場合は現在のエフェクトを維持します。最後に指定したスロットは CC113 で保存できます。音色と通常の Program Change のバンクは維持されます。呼び出しには事前に読み込んだ設定を使い、ディレイや残響の履歴、録音済みループと再生位置を引き継ぎます。

For bank 130 and program 5, send CC114=1, CC115=2, then CC116=5 on the same route. Numbering starts at zero. The effect-only bank starts at zero and retains its value until changed. MIDI 2.0 UMP uses the top seven bits of the value. For example, transmit `0x0A000000` for selector value 5.

CC114 and CC115 stage the bank. CC116 recalls a preloaded slot, preserving the instrument patch, the regular Program Change bank, delay and reverb history, and recorded loops and their position. An empty slot leaves the current effects in place. CC113 saves to the last requested slot.

要调用库130中的程序5，请在同一路由依次发送 CC114=1、CC115=2、CC116=5。编号从零开始。专用效果库从0开始并保持到下一次修改。MIDI 2.0 UMP 使用数值的高7位，例如选择值5时发送 `0x0A000000`。

CC114 和 CC115 先指定库，收到 CC116 后调用已预加载的槽位。乐器音色、常规 Program Change 的库、延迟与混响历史、已录循环及播放位置均保持。空槽保留当前效果。CC113 可保存至最后指定的槽位。

### モニター API / Monitor API / 监控 API

`--monitor` で起動し、既存の `GET /api/v1/snapshot` を利用します。Pi 外からは既存の SSH トンネルを使用します。

Start with `--monitor` and use the existing `GET /api/v1/snapshot` endpoint. Use the existing SSH tunnel from a remote machine.

使用 `--monitor` 启动后访问现有的 `GET /api/v1/snapshot` 接口。远程访问沿用 SSH 隧道。

```sh
curl -fsS http://127.0.0.1:8765/api/v1/snapshot | jq '.routes[] | {group, channel, effects}'
```

- 日本語 — `routes[].effects` はグラフ未使用時に `null` です。`bank_number` と `program_number` はそのルートで最後に適用できたエフェクトプリセットを示し、未選択なら `null` です。空きスロットの指定では変わりません。配線・モードの変更やスロット削除で選択を解除します。`nodes` の `kind` と `mode` は上の対応表と同じです。`delay_time_ms` は Sky の場合はプリディレイ、コーラスの場合は変調の中心時間です。`gain` とミキサーの `input_a_gain`／`input_b_gain` は倍率、`mix` は 0〜1 です。そのノードで使わない項目は `null` です。値は CC やプリセットで指定した目標値を、従来どおり最大毎秒1回のスナップショットで返します。
- English — `routes[].effects` is `null` when the route has no graph. Its bank and program identify the last successfully recalled effect preset, or are `null` before selection. Empty slots leave that selection in place. Wiring or mode changes and slot removal clear it. Node `kind` and `mode` match the table above. `delay_time_ms` is the pre-delay for Sky and the center delay for chorus modes. Gains are linear multipliers and `mix` ranges from 0 to 1. Inapplicable fields are `null`. The existing snapshot rate of at most once per second reports effective CC and preset targets.
- 简体中文 — 未启用连接图时，`routes[].effects` 为 `null`。库号与程序号表示该路由最近一次成功调用的效果预设，尚未选择时为 `null`。选择空槽不改变该记录。连线或模式变更以及槽位删除会清除选择。节点的 `kind` 与 `mode` 对应上表。`delay_time_ms` 对 Sky 表示预延迟，对合唱模式表示中心延迟。增益为线性倍率，`mix` 范围为 0 至 1。不适用的字段为 `null`。沿用现有的每秒最多一次快照，返回生效的 CC 与预设目标值。

### 外部からの操作 / Remote effects control / 远程效果控制

`--monitor` と `--effects-graph` を指定して起動し、既存の SSH トンネル経由で `POST /api/v1/effects` を呼び出します。グループは0–15、チャンネルは1–16です。リクエストごとに `program`、`edit`、`save`、`delete`、`copy`、`move`、`rename` のいずれか一つ指定します。

Start with `--monitor` and `--effects-graph`, then use `POST /api/v1/effects` through the existing SSH tunnel. Groups are 0–15 and channels are 1–16. Include exactly one of `program`, `edit`, `save`, `delete`, `copy`, `move`, or `rename` in each request.

使用 `--monitor` 与 `--effects-graph` 启动，然后通过现有 SSH 隧道调用 `POST /api/v1/effects`。组编号为 0–15，通道为 1–16。每个请求指定 `program`、`edit`、`save`、`delete`、`copy`、`move` 或 `rename` 之一。

```sh
# Recall effect bank 0, program 5 on group 0, channel 1.
curl -fsS --json '{"group":0,"channel":1,"program":{"bank_number":0,"program_number":5}}' \
  http://127.0.0.1:8765/api/v1/effects

# Change node 3 (Time) on that route.
curl -fsS --json '{"group":0,"channel":1,"edit":{"kind":3,"delay_time_ms":320,"gain":0.85,"mix":0.30}}' \
  http://127.0.0.1:8765/api/v1/effects
```

`edit.kind` は既存のノード番号です。変更する項目だけを送信します。時間は ms、ゲインは0–2倍、ミックスは0–1です。ミキサーは `input_a_gain`／`input_b_gain` を0–1倍で指定します。成功時は音声処理への適用を確認して `200` を返します。対象がなければ `404`、モードで使用できない値なら `422`、音声処理が応答できない場合は `503` です。タイムアウト後はスナップショットで状態を確認できます。

`edit.kind` is the existing node number. Send only the fields to change. Time is in milliseconds, gain is 0–2×, and mix is 0–1. For the mixer, set `input_a_gain` or `input_b_gain` from 0–1×. A `200` confirms the audio side applied the request. Absent targets return `404`, mode-specific invalid values return `422`, and unavailable or timed-out processing returns `503`. Check the snapshot after a timeout.

`edit.kind` 为现有节点编号。仅发送要更改的字段。时间单位为毫秒，增益为 0–2 倍，干湿比为 0–1。混音器使用 `input_a_gain` 或 `input_b_gain`，范围为 0–1 倍。音频处理侧确认应用后返回 `200`。目标不存在返回 `404`，在当前模式下无效返回 `422`，处理不可用或超时返回 `503`。超时后可查看快照确认状态。

変更は演奏中の状態に反映されます。音色、ディレイ・残響の履歴、録音済みループと再生位置を保持し、パラメーターは既存のクロスフェードと平滑化を使います。

Edits apply to live state. The instrument patch, delay and reverb history, and recorded loops and their playback positions are retained. Changes use the existing crossfades and smoothing.

修改在演奏状态中生效。乐器音色、延迟与混响历史、已录循环和播放位置均保持。参数变化沿用现有的交叉淡化和平滑处理。

#### プリセットの保存 / Save an effect preset / 保存效果预设

```sh
curl -fsS --json '{"group":0,"channel":1,"save":{"bank_number":0,"program_number":5}}'   http://127.0.0.1:8765/api/v1/effects
```

対象ルートの現在の設定を、`--effects-graph` の JSON に指定番号で保存します。同じスロットがあれば上書きします。バンクは0〜16383、プログラムは0〜127です。`200 {"saved":true}` は、別スレッドでの保存と演奏中の登録が完了したことを示します。その後、同じ API の `program` や MIDI で呼び出せます。保存操作で現在のプリセット選択や DSP 履歴は変わりません。

The request saves the route’s current settings to the specified slot in the `--effects-graph` JSON, replacing an existing slot at that address. Banks are 0–16383 and programs are 0–127. `200 {"saved":true}` confirms both the worker write and live registration. The slot can then be recalled via the `program` request or MIDI. Saving leaves the current selection and DSP history in place.

请求将该路由当前参数保存到 `--effects-graph` JSON 的指定槽位；已有槽位会被覆盖。库号为 0–16383，程序号为 0–127。`200 {"saved":true}` 表示工作线程已写入且播放侧已登记。随后可通过 `program` 请求或 MIDI 调用。保存时保持当前选择及 DSP 历史。

書き込み失敗は `500`、グラフ切り替えで演奏中の登録を確認できない場合は `409` です。待機は最大2秒で、`503` のタイムアウト後に受理済みの保存が完了する場合があります。

A write failure returns `500`. A graph replacement that prevents confirmation of live registration returns `409`. The response waits up to two seconds. A save already accepted by the worker can finish after a `503` timeout.

写入失败返回 `500`。连接图替换导致无法确认实时登记时返回 `409`。响应最多等待两秒。已受理的保存可能在 `503` 超时后完成。

#### 保存済みプリセットの一覧 / List saved effect presets / 列出已保存效果预设

```sh
curl -fsS 'http://127.0.0.1:8765/api/v1/effects/programs?group=0&channel=1'
```

既存の SSH トンネル経由でアクセスします。グループは0〜15、チャンネルは1〜16です。`programs` はバンク・プログラム番号順で、各項目に `bank_number`、`program_number`、`nodes` が入ります。ノードの項目と単位はスナップショットと同じで、プリセットに省略された値には呼び出し時と同じ既定値を使います。登録がなければ空配列、未設定のルートまたはグラフは `404` です。一覧は起動時、保存成功時、再読み込み成功時に更新されます。

Use the existing SSH tunnel. Groups are 0–15 and channels are 1–16. The `programs` array is sorted by bank and program number. Each entry includes `bank_number`, `program_number`, and `nodes`. Node fields and units match the snapshot. Omitted preset values use the same defaults as recall. Configured routes with no presets return an empty array. An unconfigured route or missing graph returns `404`. The catalog refreshes at startup and after successful saves and reloads.

通过现有 SSH 隧道访问。组编号为 0–15，通道编号为 1–16。`programs` 按库号和程序号排序，每项包含 `bank_number`、`program_number` 和 `nodes`。节点字段与单位沿用快照格式，预设中省略的参数使用与调用时相同的默认值。已配置路由没有预设时返回空数组，路由未配置或没有效果图时返回 `404`。列表在启动、保存成功和重载成功后更新。

#### プリセットの削除 / Delete an effect preset / 删除效果预设

```sh
curl -fsS --json '{"group":0,"channel":1,"delete":{"bank_number":0,"program_number":5}}'   http://127.0.0.1:8765/api/v1/effects
```

`200 {"deleted":true}` は JSON、一覧、演奏中の呼び出し用登録の更新完了を示します。指定スロットがなければ `404` です。現在適用中のスロットを削除した場合はスナップショットのエフェクトバンク・番号が `null` になります。音色、エフェクト設定、DSP 履歴、録音済みループは維持します。タイムアウト後は一覧で削除結果を確認できます。

`200 {"deleted":true}` confirms the JSON, catalog, and live recall table were updated. An absent slot returns `404`. Deleting the active slot clears its effect bank and program metadata in the snapshot. The instrument patch, effect settings, DSP history, and recorded loops are retained. After a timeout, check the catalog for the result.

`200 {"deleted":true}` 表示 JSON、列表及实时调用表均已更新。槽位不存在时返回 `404`。删除当前生效的槽位后，快照中的效果库号和程序号变为 `null`。乐器音色、效果设置、DSP 历史及已录循环均保持。超时后可查看列表确认结果。

#### プリセットのコピー・移動 / Copy or move an effect preset / 复制或移动效果预设

```sh
curl -fsS --json '{
  "group": 0,
  "channel": 1,
  "copy": {
    "source": {"bank_number": 0, "program_number": 5},
    "destination": {"group": 1, "channel": 2, "bank_number": 3, "program_number": 7}
  }
}' http://127.0.0.1:8765/api/v1/effects
```

移動する場合は `copy` を `move` に変更します。トップレベルのグループ・チャンネルはコピー元です。コピー元とコピー先は起動時に構成されたルートを指定します。同じルート内の別スロットも指定できます。コピー先が使用済みなら `409`、コピー元が存在しなければ `404` です。成功時は `200 {"copied":true}` または `200 {"moved":true}` が返り、再起動せずに一覧と呼び出し用登録に反映されます。

Use `move` instead of `copy` to remove the source in the same update. The top-level group and channel identify the source. Both routes must be configured, and the destination may be a different slot on the same route. An occupied destination returns `409`. A missing source preset returns `404`. A `200 {"copied":true}` or `200 {"moved":true}` confirms the catalog and live recall table were updated.

将 `copy` 改为 `move` 即可在同一次更新中移除源槽位。顶层的组和通道指向源路由。源和目标必须是已配置的路由，也可使用同一路由中的不同槽位。目标已占用返回 `409`，源预设不存在返回 `404`。`200 {"copied":true}` 或 `200 {"moved":true}` 表示列表及实时调用表已更新。

操作は保存済みの設定を対象とし、演奏中の音色、エフェクト設定、残響、録音済みループを維持します。適用中のスロットを移動すると、コピー元ルートの選択番号が解除されます。タイムアウト後は一覧で結果を確認できます。

These operations use the saved values. The instrument patch, live effect settings, tails, and recorded loops remain in place. Moving the active slot clears the source route’s selected slot metadata. Check the catalog after a timeout.

操作以已保存参数为准。乐器音色、实时效果参数、残响与已录循环保持。移动当前生效的槽位会清除源路由的选择编号。超时后可查看列表确认结果。

#### プリセットの名前 / Effect preset names / 效果预设名称

```sh
curl -fsS --json '{"group":0,"channel":1,"rename":{"bank_number":0,"program_number":5,"name":"Warm Echo"}}'   http://127.0.0.1:8765/api/v1/effects
```

`200 {"renamed":true}` が返ると、保存済み一覧の `programs[].name` と、対象が適用中の場合はスナップショットの `routes[].effects.name` に反映されます。未命名のプリセット名は `null` です。名前は UTF-8 で最大128バイトで、空白だけの名前と制御文字は使えません。存在しないルートやスロットは `404` です。名前は別スレッドが JSON に保存し、コピー・移動にも引き継がれます。

A `200 {"renamed":true}` confirms the name is visible in `programs[].name` and, if that preset is active, in `routes[].effects.name`. Unnamed slots report `null`. Names may use up to 128 UTF-8 bytes. Blank names and control characters are rejected. A missing route or slot returns `404`. A worker writes names to JSON, and copies and moves carry the name with the preset.

`200 {"renamed":true}` 表示名称已显示在列表的 `programs[].name` 中，若该预设正在生效，也会反映在快照的 `routes[].effects.name` 中。未命名槽位返回 `null`。名称最多 128 个 UTF-8 字节，禁止纯空白名称和控制字符。路由或槽位不存在时返回 `404`。名称由工作线程写入 JSON，并随预设一起复制或移动。

#### プリセットの検索 / Filter effect presets / 筛选效果预设

```sh
curl -fsS -G 'http://127.0.0.1:8765/api/v1/effects/programs' \
  --data 'group=0&channel=1&bank_number=0' \
  --data-urlencode 'name=エコー'
```

既存の一覧 API に `name`、`bank_number`（0〜16383）、`program_number`（0〜127）を個別または組み合わせて指定できます。名前は大文字・小文字を区別しない部分一致で、番号は完全一致です。複数条件はすべて満たす必要があります。一致なしは空配列、不正な条件は `400` です。絞り込み後もバンク・プログラム番号順です。

Use the existing list endpoint with any combination of `name`, `bank_number` (0–16383), and `program_number` (0–127). Names match by case-insensitive substring. Numeric filters match exactly. Entries must satisfy every supplied filter. No matches return an empty array, and invalid filters return `400`. Results remain sorted by bank and program number.

在现有列表接口中可单独或组合使用 `name`、`bank_number`（0–16383）和 `program_number`（0–127）。名称按不区分大小写的子字符串匹配，编号精确匹配。结果必须满足所有已指定条件。无匹配时返回空数组，条件无效时返回 `400`。结果仍按库号和程序号排序。

#### 並べ替えとページ指定 / Sort and page results / 排序与分页

```sh
curl -fsS -G 'http://127.0.0.1:8765/api/v1/effects/programs' \
  --data 'group=0&channel=1&sort=name&order=asc&page=1&page_size=20'
```

`sort` は `name`、`bank_number`、`program_number`、`order` は `asc` または `desc` です。既定はバンク順の昇順です。名前は大文字・小文字を区別せず、未命名は末尾です。同値はバンク・プログラム番号の昇順で並びます。従来の条件で絞り込んだ後に並べ替え、ページを切り出します。

`sort` accepts `name`, `bank_number`, or `program_number`. `order` accepts `asc` or `desc`. The default is ascending bank order. Name sorting ignores case and puts unnamed entries last. Ties use ascending bank and program numbers. Filtering precedes sorting and pagination.

`sort` 可设为 `name`、`bank_number` 或 `program_number`，`order` 可设为 `asc` 或 `desc`。默认按库号升序。名称排序不区分大小写，未命名项排在最后。值相同时按库号和程序号升序排列。处理顺序为筛选、排序、分页。

`page` は1始まり、`page_size` は1〜128です。いずれかを指定すると、省略した値にそれぞれ1と20を使い、応答に `pagination`（`page`、`page_size`、`total_items`、`total_pages`）が入ります。件数は絞り込み後の値です。範囲外のページは `programs: []` を返します。ページ指定を両方省略すると、従来どおり全件を返します。

`page` starts at 1 and `page_size` accepts 1–128. Supplying either enables pagination, with defaults of 1 and 20 for omitted values. The response adds `pagination` with `page`, `page_size`, `total_items`, and `total_pages`. Counts are calculated after filtering. A page beyond the results returns `programs: []`. Omitting both parameters returns every match as before.

`page` 从 1 开始，`page_size` 为 1–128。指定任一参数即启用分页，省略的值分别默认为 1 和 20。响应增加 `pagination`，包含 `page`、`page_size`、`total_items` 和 `total_pages`。计数以筛选结果为准。超出范围的页返回 `programs: []`。两项均省略时仍返回全部匹配项。

#### プリセットの書き出し・読み込み / Export and import presets / 导出与导入预设

```sh
# Export all saved presets on group 0, channel 1.
curl -fsS 'http://127.0.0.1:8765/api/v1/effects/programs/archive?group=0&channel=1' \
  -o effects.json

# Import into a configured destination route.
curl -fsS --json @effects.json \
  'http://127.0.0.1:8765/api/v1/effects/programs/archive?group=1&channel=2'
```

既存の SSH トンネルを使います。書き出し形式は `version: 1` と `programs` で、各項目に `bank_number`、`program_number`、`name`、`controls` が入ります。名前がない場合は `null` です。保存時に省略されたコントロールは、インポート先でそのルートの既定値を使います。

Use the existing SSH tunnel. The version 1 archive contains a `programs` array with `bank_number`, `program_number`, `name`, and `controls` per entry. Unnamed presets use `null`. Controls omitted from a stored preset use the destination route’s defaults when recalled.

沿用现有 SSH 隧道。第 1 版归档包含 `programs` 数组，每项包括 `bank_number`、`program_number`、`name` 和 `controls`。未命名的预设使用 `null`。已保存预设中省略的控制参数在调用时使用目标路由的默认值。

インポート元ファイル内、または既存の保存先に同じバンク・プログラム番号がある場合は `409` を返し、全件の書き込みを中止します。成功応答の例は `200 {"imported":3}` です。一覧と呼び出し用登録は再起動せず更新されます。インポート本文の上限は64 KiB、ルートの保存上限は128件です。書き込み後に応答がタイムアウトすることがあるため、その場合は一覧で確認してください。

Duplicate bank/program addresses within the archive or in the destination return `409` and leave the entire batch unwritten. A successful response is, for example, `200 {"imported":3}`. The catalog and live recall table update without a restart. The import body limit is 64 KiB and each route can hold 128 presets. If the response times out, check the catalog because the write may already have completed.

归档内或目标路由中存在重复的库号和程序号时返回 `409`，整批不写入。成功响应示例为 `200 {"imported":3}`。列表与实时调用表无需重启即可更新。导入请求正文上限为 64 KiB，每个路由最多保存 128 个预设。响应超时时请查看列表，写入可能已经完成。

#### インポートの事前確認 / Import preview / 导入预检

```sh
# Preview the import through the existing SSH tunnel.
curl -fsS --json @effects.json \
  'http://127.0.0.1:8765/api/v1/effects/programs/archive?group=1&channel=2&dry_run=true'

# Import only addresses that are unique in the file and vacant on the route.
curl -fsS --json @effects.json \
  'http://127.0.0.1:8765/api/v1/effects/programs/archive?group=1&channel=2&skip_duplicates=true'
```

`dry_run=true` は `duplicates` に重複するバンク・番号を返します。`candidates` は重複を除いた件数で、`addable` はその全件が上限内なら同じ件数です。ルートの件数や JSON サイズの上限を超える場合、`limit_exceeded` は `true`、`addable` は0です。ドライランでは書き込みや演奏中の登録変更は発生しません。

`dry_run=true` returns conflicting bank/program addresses in `duplicates`. `candidates` counts the entries left after excluding duplicates. `addable` gives that count when the entire remaining batch fits. If the route or JSON size limit would be exceeded, `limit_exceeded` is `true` and `addable` is zero. A preview leaves the file and live recall table unchanged.

`dry_run=true` 在 `duplicates` 中返回冲突的库号与程序号。`candidates` 为排除重复项后的件数。仅在剩余批次全部符合限制时，`addable` 等于该件数。超出路由容量或 JSON 大小限制时，`limit_exceeded` 为 `true`，`addable` 为 0。预检不修改文件或实时调用表。

既定のインポートは重複があれば `409` です。`skip_duplicates=true` の場合は保存先に存在する番号と、ファイル内で複数回現れる番号をすべて除外し、残りをまとめて取り込みます。残りが上限を超える場合も全件を中止します。実行時には、その時点の保存先に対して再検証します。

A normal import returns `409` on duplicates. With `skip_duplicates=true`, the worker excludes occupied destination slots and every entry at an address repeated in the archive, then commits the rest as a batch. If the remaining batch exceeds a limit, the entire write is rejected. Import rechecks the destination when it runs.

普通导入遇到重复项返回 `409`。指定 `skip_duplicates=true` 时，工作线程跳过目标中已占用的槽位，以及归档中同一地址的所有重复条目，然后整批导入其余条目。剩余批次超限时整批拒绝写入。实际导入时会重新验证目标状态。

#### 重複番号の自動振り替え / Remap duplicate slots / 自动重分配重复槽位

```sh
curl -fsS --json @effects.json \
  'http://127.0.0.1:8765/api/v1/effects/programs/archive?group=1&channel=2&dry_run=true&remap_duplicates=true'
```

`remap_duplicates=true` を指定すると、保存済み番号とファイル内でそのまま使える番号を先に確保し、重複分をファイル順で同じバンク内の最小の空き番号へ振り替えます。空いている番号がファイル内で複数回現れる場合、最初の項目が元の番号を使います。`remapped` の各項目には `entry_index`（0始まり）、`from`、`to` が入ります。ドライランで確認後、`dry_run=true` を外し、返された確認トークンを指定すると実行できます。空きがない項目は `unassigned` に入り、実行時は全件の取り込みを中止します。`skip_duplicates=true` との併用は `400` です。

With `remap_duplicates=true`, the worker reserves existing slots and free addresses requested by the file first. It assigns conflicting entries, in file order, to the lowest free program in the same bank. If a free address repeats in the file, its first entry keeps the original address. Each `remapped` entry includes a zero-based `entry_index`, `from`, and `to`. After reviewing the preview, remove `dry_run=true` and supply its confirmation token to commit. Entries without a free slot appear in `unassigned`, and the entire import is rejected on commit. Combining this option with `skip_duplicates=true` returns `400`.

指定 `remap_duplicates=true` 后，工作线程先保留已有槽位和归档中可直接使用的地址，再按文件顺序把冲突项分配到同一库中编号最小的空槽。文件中重复出现的空闲地址由第一项保留。`remapped` 的各项包含从零开始的 `entry_index`、`from` 和 `to`。预检后移除 `dry_run=true` 并提供返回的确认令牌即可提交。无可用槽位的条目列在 `unassigned` 中，提交时整批拒绝。与 `skip_duplicates=true` 同时启用会返回 `400`。

#### 振り替え結果の確定 / Confirm an import plan / 确认导入方案

```sh
url='http://127.0.0.1:8765/api/v1/effects/programs/archive?group=1&channel=2&remap_duplicates=true'
curl -fsS --json @effects.json "${url}&dry_run=true" -o preview.json
jq '.remapped, .addable' preview.json
# After reviewing the result:
token=$(jq -er '.confirmation_token' preview.json)
curl -fsS --json @effects.json "${url}&confirmation_token=${token}"
```

確認トークンは5分間有効で、実行要求で一度使えます。取り込み先ルート、保存先のグラフ全体、JSON 本文のバイト列、重複処理の指定がプレビュー時と一致する必要があります。自動振り替えの実行にはトークンが必須です。他の取り込みでもトークンを指定すれば同じ照合を行います。条件が変わった場合やトークンが失効した場合は `409 effect_import_reconfirm` を返します。保存先を外部編集した場合は、先にグラフを再読み込みしてください。

Confirmation tokens expire after five minutes and are single-use. The destination route, entire destination graph, exact archive bytes, and duplicate policy must match the preview. A token is required to commit a remap and optional for other imports. A mismatch or expired token returns `409 effect_import_reconfirm`. Reload the graph first if the destination file was edited externally.

确认令牌有效期为五分钟，仅可使用一次。目标路由、整个目标连接图、归档的精确字节及重复处理策略必须与预检时一致。提交自动重分配必须提供令牌，其他导入可选。条件不符或令牌过期时返回 `409 effect_import_reconfirm`。如果目标文件在外部被修改，请先重载连接图。
