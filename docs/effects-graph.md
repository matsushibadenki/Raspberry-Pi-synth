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
