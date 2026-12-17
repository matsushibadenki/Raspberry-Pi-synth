# 物理モデルの比較 / Physical model comparison / 物理模型对比

## 実行例 / Quick start / 快速开始

```sh
cargo build --release --locked --bin instrument-lab
case_file=docs/examples/instrument-lab/stage-93/cello.json
target/release/instrument-lab render "$case_file" cello-v2.wav --profile builtin_v2 > cello-v2.json
target/release/instrument-lab render "$case_file" cello-v3.wav --profile builtin_v3 > cello-v3.json
target/release/instrument-lab compare cello-v2.json cello-v3.json > comparison.json
```

このコマンドは既存DSPと通常の楽器用MIDI処理で、ALSAやMIDI機器を開かずにステレオFloat32 WAVを生成します。弦とピアノの内蔵ルーム残響を切り、胴や響板の共鳴は測定に含めます。候補の描画では同じイベント列を使い、`render.revision` にコミットIDなど比較対象が分かる値を入れてください。同じビルド・環境・設定では、決まった初期シードから再現できます。

The command renders stereo Float32 WAV through the existing DSP and its MIDI handlers without opening ALSA or MIDI hardware. It disables room reverb on strings and piano and includes body and soundboard resonance. For a candidate, use the same event sequence and identify the model or source revision in `render.revision`. Fixed engine seeds make a render repeatable for the same build, environment and settings.

该命令经过现有 DSP 及其 MIDI 处理生成立体声 Float32 WAV，运行时无需打开 ALSA 或 MIDI 设备。弦乐和钢琴的内置房间混响会关闭，测量包含琴体和音板共鸣。渲染候选模型时使用相同的事件序列，并在 `render.revision` 中记录源代码提交或模型版本。在同一构建、环境和设置下，引擎从固定的初始种子开始，便于复现。

[Violin](examples/instrument-lab/violin.json) · [Clarinet](examples/instrument-lab/clarinet.json) · [Trumpet](examples/instrument-lab/trumpet.json) · [Timpani](examples/instrument-lab/timpani.json)

## レンダリング設定 / Render settings / 渲染设置

**日本語**　`schema_version` は `1`、`render.profile` は `builtin_v1`、`builtin_v2`、`builtin_v3` から選びます。イベントは `at_ms` の昇順に並べます。同じフレームに丸められるイベントは記述順に適用します。イベント型は `note_on`、`note_off`、`cc`、`pitch_bend`、`poly_pressure` と、それぞれに対応する `midi2_` 付きの型です。ピアノは `metadata.instrument` で `piano`、`piano-cfx`、`piano-d274`、`piano-d282` を選べます。MIDI 2.0の `midi2_note_off` には離鍵速度の `velocity` を指定します。MIDI 1.0の `note_off` では `velocity`（0〜127）を省略できます。比較用テイクのJSONにはイベント列を含む設定と生成WAVの絶対パスが入ります。別環境に渡す場合はWAVのパスを調整してください。

**English**　Use `schema_version: 1` and select `builtin_v1`, `builtin_v2` or `builtin_v3` in `render.profile`. List events by ascending `at_ms`. Events that round to the same frame keep their listed order. Supported types are `note_on`, `note_off`, `cc`, `pitch_bend` and `poly_pressure`, plus their `midi2_` forms. Set `metadata.instrument` to `piano`, `piano-cfx`, `piano-d274`, or `piano-d282` for a piano render. Supply release `velocity` for MIDI 2.0 `midi2_note_off`. It is optional (0–127) in MIDI 1.0 `note_off`. The printed take JSON contains the exact render settings and an absolute WAV path. Adjust that path when moving a take to another machine.

**简体中文**　使用 `schema_version: 1`，在 `render.profile` 中选择 `builtin_v1`、`builtin_v2` 或 `builtin_v3`。事件按 `at_ms` 升序排列，取整到同一帧的事件按填写顺序执行。支持 `note_on`、`note_off`、`cc`、`pitch_bend` 和 `poly_pressure` 及其 `midi2_` 形式。渲染钢琴时，在 `metadata.instrument` 中选择 `piano`、`piano-cfx`、`piano-d274` 或 `piano-d282`。MIDI 2.0 的 `midi2_note_off` 需提供松键 `velocity`。MIDI 1.0 的 `note_off` 可省略 `velocity`（0–127）。输出的录音 JSON 包含完整渲染设置和 WAV 的绝对路径。移到其他机器时请调整文件路径。

## 実録音の登録 / Acoustic reference / 实录参考

```json
{
  "schema_version": 1,
  "wav": "violin-reference.wav",
  "metadata": {
    "instrument": "violin",
    "sounding_note": 69,
    "string_or_fingering": "A string",
    "articulation": "arco",
    "dynamics": "mf",
    "microphone": "1 m in front, bridge height",
    "usage_terms": "Project-owned recording, internal calibration"
  },
  "analysis": {
    "attack": {"start_ms": 100, "end_ms": 400},
    "sustain": {"start_ms": 460, "end_ms": 600},
    "decay": {"start_ms": 620, "end_ms": 740}
  }
}
```

**日本語**　実録音の `wav` はJSONからの相対パスでも指定できます。モノ／ステレオの整数PCM（8・16・24・32 bit）またはFloat32 WAVを測定できます。比較するテイクでは楽器・実音・奏法・強弱・弦や運指のラベルと、測定する周波数比をそろえます。録音位置や無音の長さに応じて測定区間を調整します。レベル差を解釈するときは、録音時のゲインとマイク位置をそろえてください。

**English**　The WAV path may be relative to the reference JSON. Analysis supports mono or stereo 8/16/24/32-bit integer PCM and Float32 WAV. Match instrument, sounding note, articulation, dynamics, string or fingering, and partial ratios across takes. Adjust analysis windows to the recording's timing. Match recording gain and microphone position when comparing levels.

**简体中文**　WAV 路径可以相对于参考 JSON。支持单声道或立体声 8/16/24/32 位整数 PCM 和 Float32 WAV。对比的录音应使用相同的乐器、实际音高、奏法、力度、琴弦或指法标签以及分音频率比。按各次录音的实际时序调整分析区间。对比电平时请匹配录音增益和麦克风位置。

## 指標 / Metrics / 指标

| JSON | 日本語 | English | 简体中文 |
| --- | --- | --- | --- |
| `pitch_cents`, `pitch_periodicity` | `sustain` の定常単音を測定。基準音から±100 cent以内で周期性が十分な場合に音程偏差を返す。 | Measures one steady note in `sustain`. Reports cents when periodicity is sufficient within ±100 cents of the reference pitch. | 测量 `sustain` 内的稳定单音。仅在参考音高 ±100 音分内且周期性足够时返回偏差。 |
| `attack_to_10_ms`, `attack_10_to_90_ms` | `attack` 内の約1 msごとのRMSピークを基準に、区間先頭から10%と、10%から90%までを測定。 | Uses roughly 1 ms RMS bins. Measures time from window start to 10% of its peak RMS and rise from 10% to 90%. | 采用约 1 ms 的 RMS 分段，测量窗口起点到峰值 RMS 的 10%，以及从 10% 到 90% 的时间。 |
| `sustain_dbfs`, `decay_db_per_s` | 窓付きの周波数分析で各部分音のレベルを測定し、`decay` 内の連続区間から傾きを推定。 | Uses a windowed frequency estimate for each partial's level and a contiguous series within `decay` to estimate its slope. | 对各分音使用加窗频率估计测量电平，再由 `decay` 内的连续片段估算衰减斜率。 |
| `candidate_minus_baseline` | 両テイクで値が取れた指標の候補版−基準版。 | Candidate minus baseline where both values are available. | 两份录音均有数值时，返回候选值减去基线值。 |

`channel` は `mid`（既定の左右平均）、`left`、`right` から指定します。基準周波数は既定でA4＝440 Hzの平均律です。`reference_hz` で上書きできます。非調和音では `measure_pitch: false` と、基準周波数に掛ける `partial_ratios` を指定できます。区間が短い、信号が小さい、または測定周波数がナイキスト以上などで推定できない値は `null` になります。発音の揺れが大きいフレーズは、安定区間を測り、遷移自体は波形と試聴で比較してください。

Choose `mid` (the default stereo average), `left` or `right` for `channel`. The default reference is equal temperament at A4 = 440 Hz. Override it with `reference_hz`. For inharmonic sounds, set `measure_pitch: false` and supply `partial_ratios` as multiples of the reference. Estimates return `null` for insufficient duration, low signal level, or frequencies at or above Nyquist. For moving pitches, measure a steady segment and compare transitions by waveform and listening.

`channel` 可选 `mid`（默认，左右平均）、`left` 或 `right`。参考频率默认按 A4 = 440 Hz 的十二平均律计算，也可用 `reference_hz` 指定。对非谐音可设 `measure_pitch: false`，并通过 `partial_ratios` 指定相对于参考频率的倍数。区间过短、音量过低或频率达到或超过奈奎斯特频率时，估计值为 `null`。音高变化较大的乐句可选稳定部分测量，并结合波形和听辨对比过渡。

## 第92段階の比較 / Stage 92 comparison / 第 92 阶段对比

第92段階の改良版は `builtin_v2` です。`instrument-lab` の `--profile` で旧版 `builtin_v1` と切り替え、同じ入力JSONを両方に渡します。改良版の係数は初期調整値です。下の結果はオフラインの合成音による比較で、実録音による校正とPi 5上での測定は保留です。

Stage 92 uses the revised `builtin_v2` profile. Use `--profile` to render the same case with `builtin_v1` and `builtin_v2`. The revised coefficients are initial values. The figures below compare offline renders. Calibration against acoustic recordings and Pi 5 performance measurements are pending.

第 92 阶段的改进版本为 `builtin_v2`。通过 `--profile` 用 `builtin_v1` 和 `builtin_v2` 渲染同一配置。改进版采用初始调校系数。下表为离线合成结果，实录校准与 Pi 5 性能测量待进行。

```sh
case_file=docs/examples/instrument-lab/stage-92/clarinet.json
target/release/instrument-lab render "$case_file" clarinet-v1.wav --profile builtin_v1 > clarinet-v1.json
target/release/instrument-lab render "$case_file" clarinet-v2.wav --profile builtin_v2 > clarinet-v2.json
target/release/instrument-lab compare clarinet-v1.json clarinet-v2.json
```

[弓返し / Bow reversal / 换弓](examples/instrument-lab/stage-92/violin.json) · [音域をまたぐレガート / Register break / 跨音区连奏](examples/instrument-lab/stage-92/clarinet.json) · [息圧と唇の張り / Breath and lip tension / 气压与唇部张力](examples/instrument-lab/stage-92/trumpet.json) · [単打とロール / Strike and roll / 单击与滚奏](examples/instrument-lab/stage-92/timpani.json)

| 楽器 / Instrument / 乐器 | 実装と操作 / Model and controls / 模型及操作 |
| --- | --- |
| ヴァイオリン / Violin / 小提琴 | 滑走履歴で変わる付着・滑走摩擦と、駒の周波数依存の損失を反射に加える。CC2で弓圧、CC4で弓の位置（値を上げると駒側）、CC5で弓速と方向（中央で停止）。<br>Stick–slip friction responds to recent sliding. The bridge reflection has frequency-dependent loss. CC2 sets bow pressure, CC4 moves the bow toward the bridge as it increases, and CC5 sets signed speed with stop at center.<br>黏滑摩擦随滑动历史变化，琴桥反射加入频率相关损耗。CC2 控制弓压，CC4 增大时靠近琴桥，CC5 控制方向和弓速，中点为停止。 |
| クラリネット / Clarinet / 单簧管 | 1,850 Hzの減衰付きリードと開口を通る流量を管に結合。実音A4からレジスター孔の効果を加え、CC68でのレガートでは孔の開きと管長を連続的に変更する。<br>Couples a damped 1,850 Hz reed and flow through its opening to the bore. The register vent opens from sounding A4. CC68 legato ramps the opening and tube length.<br>将 1,850 Hz 有阻尼簧片及簧口流量与管体耦合。实际音高 A4 起加入泛音孔作用，CC68 连奏时平滑改变开孔与管长。 |
| トランペット / Trumpet / 小号 | 唇の変位と速度で開口を変え、820 Hzのマウスピース共鳴から圧力を唇へ返す。CC2は息圧、CC5は唇の張りを調整する。<br>Lip displacement and velocity control the opening. An 820 Hz mouthpiece mode feeds pressure back to the lips. CC2 sets breath pressure and CC5 sets lip tension.<br>唇位移和速度控制开口，820 Hz 号嘴模态将压力反馈至唇部。CC2 控制气压，CC5 控制唇部张力。 |
| ティンパニ / Timpani / 定音鼓 | 円形膜のモード形状をCC75の打点に対応させる。CC4と打鍵強度でマレットの接触時間を変え、ロールは鳴っている膜の状態に力を加える。<br>Circular membrane mode shapes vary with strike position on CC75. CC4 and strike velocity set mallet contact time. Roll strikes add force to the ringing modes.<br>圆膜模态随 CC75 击点变化，CC4 和击打力度决定槌头接触时间。滚奏在仍在振动的膜上继续施力。 |

| 楽器 / Instrument / 乐器 | レート / Rate / 采样率 | 音程偏差 / Pitch error / 音高偏差 (cent) | 起音10% / To 10% / 至10% (ms) | 起音10–90% / Rise / 上升 (ms) | 基準部分音のレベル / 1× partial level / 1倍分音电平 (dBFS) | 同じ部分音の減衰 / Decay / 衰减 (dB/s) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Violin | 48 kHz | −1.5 → −1.3 | 23 → 14 | 230 → 163 | −34.4 → −49.5 | −928.8 → −916.7 |
| Violin | 384 kHz | +0.9 → +2.9 | 28 → 16 | 202 → 209 | −31.5 → −45.2 | −924.8 → −931.2 |
| Clarinet | 48 kHz | +7.7 → −0.9 | 0 → 0 | 0 → 0 | −28.8 → −29.7 | −402.4 → −393.5 |
| Clarinet | 384 kHz | +7.8 → −0.8 | 0 → 0 | 0 → 1 | −28.8 → −29.6 | −402.0 → −392.5 |
| Trumpet | 48 kHz | +4.7 → +4.7 | 24 → 25 | 41 → 43 | −64.8 → −39.8 | −201.2 → −462.5 |
| Trumpet | 384 kHz | +4.4 → +4.4 | 28 → 29 | 29 → 39 | −52.9 → −50.6 | −299.4 → −395.9 |
| Timpani | 48 kHz | — | 0 → 0 | 1 → 1 | −29.3 → −26.1 | −74.1 → −67.6 |
| Timpani | 384 kHz | — | 0 → 0 | 1 → 1 | −29.3 → −26.1 | −74.1 → −67.6 |

**日本語**　数値は旧→新です。384 kHz比較は同じ設定の `render.sample_rate` を `384000` に変えました。クラリネットの起音欄は旧ノートが鳴っている区間のRMSなので、レジスター切替時間の推定には使いません。切替指示の20 ms後から25 msの区間では両レートの改良版が概ね −1 cent でした。ヴァイオリンとトランペットの部分音レベルはレートによって変動が残ります。ティンパニの測定は非調和部分音に合わせ、音程推定を無効にしました。

**English**　Figures show V1 → V2. For the 384 kHz runs, set `render.sample_rate` to `384000` in the same cases. The already sounding note contributes to the clarinet's RMS attack figures. Pitch was also measured in short windows after the register change. In the 25 ms window starting 20 ms after the change, V2 measured about −1 cent at both rates. Violin and trumpet partial levels still vary with rate. The timpani case tracks inharmonic partials with pitch estimation disabled.

**简体中文**　数据顺序为旧版 → 新版。384 kHz 使用相同配置并将 `render.sample_rate` 改为 `384000`。单簧管的 RMS 起音值包含仍在发声的旧音，无法据此推断音区切换时长。切换指令后 20 ms 开始的 25 ms 窗口内，新版在两种采样率均约为 −1 音分。小提琴和小号的分音电平仍随采样率变化。定音鼓配置跟踪非谐分音，关闭了音高估计。

[弓弦摩擦 / Bowed-string friction / 弓弦摩擦](https://doi.org/10.17863/CAM.20507) · [クラリネットの音響測定 / Clarinet acoustics / 单簧管声学](https://phys.unsw.edu.au/music/clarinet/) · [金管の唇と管 / Brass lip and bore / 铜管唇振与管体](https://phys.unsw.edu.au/jw/brassacoustics.html) · [ティンパニの膜と打撃 / Timpani membrane and excitation / 定音鼓鼓膜与激励](https://www.pure.ed.ac.uk/ws/portalfiles/portal/11222102/timpani.pdf)

## 第93段階の独奏弦 / Stage 93 solo strings / 第 93 阶段独奏弦乐

**日本語**　ライブ演奏の既定は `builtin_v3` です。冒頭の比較例はチェロの弓返し、レガート、MIDI 1.0／2.0のノート単位の弓圧を同じフレーズで描画します。48 kHzでは `render.sample_rate` を `48000` に変更します。駒の反射と摩擦の係数は初期調整値です。滑走時の摩擦を履歴に応じて変える設計は弓弦摩擦の研究を参考にしています。 [Woodhouse & Galluzzo](https://api.repository.cam.ac.uk/server/api/core/bitstreams/5f4c1051-7ef1-492b-adf1-a0e799c218fb/content)

**English**　Live playback defaults to `builtin_v3`. The quick start renders the same cello phrase with a bow reversal, legato and MIDI 1.0 and 2.0 per-note bow pressure. Set `render.sample_rate` to `48000` for the 48 kHz run. Bridge reflection and friction use initial voicings. The design draws on bowed-string research to vary sliding friction with recent contact history. [Woodhouse & Galluzzo](https://api.repository.cam.ac.uk/server/api/core/bitstreams/5f4c1051-7ef1-492b-adf1-a0e799c218fb/content)

**简体中文**　实时演奏默认使用 `builtin_v3`。快速开始示例用同一大提琴乐句比较换弓、连奏以及 MIDI 1.0 和 2.0 逐音符弓压。将 `render.sample_rate` 改为 `48000` 可对比 48 kHz。琴桥反射和摩擦采用初始调校值。滑动摩擦随近期接触历史变化的设计参考了弓弦摩擦研究。 [Woodhouse 和 Galluzzo](https://api.repository.cam.ac.uk/server/api/core/bitstreams/5f4c1051-7ef1-492b-adf1-a0e799c218fb/content)

| チェロ / Cello / 大提琴 | 音程偏差 / Pitch error / 音高偏差 (cent) | 起音10–90% / Rise / 上升 (ms) | 基音 / Fundamental / 基频电平 (dBFS) |
| --- | ---: | ---: | ---: |
| 48 kHz | −2.4 → −2.7 | 221 → 245 | −24.0 → −24.1 |
| 384 kHz | −2.6 → −2.3 | 221 → 245 | −26.0 → −26.8 |

数値はV2 → V3です。起音の測定区間にはプレッシャー操作を含みます。 / Figures show V2 → V3. The attack window includes a pressure change. / 数值顺序为 V2 → V3。起音测量区间包含一次触后变化。
