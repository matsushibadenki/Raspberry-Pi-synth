# Vophex ボコーダー / Vophex vocoder / Vophex 声码器

```sh
cargo run --release --locked --bin vocode -- voice.wav carrier.wav vocoded.wav
```

**日本語**　音声WAVをモジュレーター、シンセの持続音などをキャリアに指定します。入力は同じサンプルレートのモノラル／ステレオWAVで、8〜384 kHzのPCM8／16／24／32とFloat32に対応します。ステレオのモジュレーターは左右を平均します。出力はキャリアと同じ長さ・サンプルレートのステレオFloat32 WAVです。モジュレーターが先に終わった場合は無音を入力し、帯域別エンベロープは設定したリリースで減衰します。

**English**　Use a voice WAV as the modulator and a sustained synth or other sound as the carrier. Both inputs must have the same sample rate. Mono and stereo PCM8/16/24/32 and Float32 WAVs are supported at 8–384 kHz. A stereo modulator is averaged to mono. Output is stereo Float32 WAV at the carrier's rate and length. When the modulator ends first, silence enters the analysis path and the envelopes follow their release time.

**简体中文**　用人声 WAV 作为调制信号，合成器持续音等作为载波。两个输入须使用相同采样率。支持 8–384 kHz 的单声道和立体声 PCM8/16/24/32 及 Float32 WAV。立体声调制信号取左右平均。输出为与载波采样率和长度相同的立体声 Float32 WAV。调制信号先结束时，分析输入补静音，包络按设定的释放时间衰减。

## 設定 / Settings / 设置

`vocode … --settings settings.json`

| JSON | 日本語 | English | 简体中文 | Default |
| --- | --- | --- | --- | ---: |
| `attack_ms` | 帯域エンベロープの立ち上がり時定数 | Band envelope attack time constant | 频带包络启动时间常数 | 6 |
| `release_ms` | 帯域エンベロープの減衰時定数 | Band envelope release time constant | 频带包络释放时间常数 | 65 |
| `modulator_gain_db` | モジュレーター入力ゲイン | Modulator input gain | 调制信号输入增益 | 0 |
| `carrier_gain_db` | ウェット経路のキャリア入力ゲイン | Carrier input gain for the wet path | 湿声路径的载波输入增益 | 0 |
| `wet_gain_db` | ウェット出力ゲイン | Wet output gain | 湿声输出增益 | 12 |
| `mix` | ウェット比率 | Wet mix | 湿声混合比例 | 1 |
| `unvoiced_mix` | 歯擦音などを補う帯域制限ノイズ量 | Band-limited noise reinforcement for sibilants | 用于补充齿音等清音的限带噪声量 | 0.12 |

- 時定数 / Time constants / 时间常数　0–5000 ms
- ゲイン / Gain / 增益　−24–+24 dB
- ミックス / Mix / 混合比例　0–1

## ライブ演奏 / Live performance / 实时演奏

```sh
synth 20:0 hw:CARD=USB,DEV=0 --instrument analog --sample-rate 384000 \
  --vocoder-mic hw:CARD=Input,DEV=0 --vocoder-mic-rate 48000

synth 20:0 hw:CARD=USB,DEV=0 --instrument analog --sample-rate 384000 \
  --vocoder-wav voice.wav
```

**日本語**　最初のライブMIDIルートをキャリアに使います。別のルートを選ぶ場合は `--vocoder-route GROUP:CHANNEL` を追加します。`--vocoder-wav` は再生開始からWAVを繰り返し、`--vocoder-mic` は既定48 kHzで取り込みます。ステレオ機器では左チャンネルを使います。上のJSONは `--vocoder-settings` で読み込めます。対象ルートのMIDI 1.0／2.0のCC51でウェット比率を約10 msかけて切り替えます。ボコーダーはルートのミックス処理の後、コンプレッサーとその他のエフェクトの前にかかります。

**English**　The first live MIDI route supplies the carrier. To choose a different route, add `--vocoder-route GROUP:CHANNEL`. `--vocoder-wav` loops the file from playback start. `--vocoder-mic` captures at 48 kHz by default and uses the left channel on stereo devices. Load the settings above with `--vocoder-settings`. MIDI 1.0 or 2.0 CC51 on the selected route changes the wet mix over about 10 ms. The vocoder runs after the route mix strip and before the compressor and other effects.

**简体中文**　默认使用第一条实时 MIDI 路由作为载波。可用 `--vocoder-route GROUP:CHANNEL` 选择其他路由。`--vocoder-wav` 从播放开始循环 WAV。`--vocoder-mic` 默认以 48 kHz 采集，立体声设备使用左声道。通过 `--vocoder-settings` 加载上述设置。选定路由上的 MIDI 1.0 或 2.0 CC51 在约 10 毫秒内平滑调整湿声比例。声码器位于路由混音之后、压缩器和其他效果之前。

**日本語**　WAVの読み込み、ALSA取り込み、帯域制限付きレート変換は別スレッドで行います。マイクの再生側バッファは通常約8 msを目標にし、長いPCM周期に合わせて増やします。独立した入力・出力クロックの差はバッファ量から少しずつ補正します。入力が途切れた場合はモジュレーターをフェードし、入力が戻ったらバッファを再準備します。

**English**　WAV reads, ALSA capture and band-limited sample rate conversion run on workers. The playback-side microphone buffer targets about 8 ms for short periods and grows for longer PCM periods. Buffer occupancy guides gradual correction of independent clock drift. The modulator fades on input loss and resumes after buffering fresh audio.

**简体中文**　WAV 读取、ALSA 采集及限带采样率转换在工作线程完成。短 PCM 周期下，播放侧麦克风缓冲的目标约为 8 毫秒，较长周期会增大目标。根据缓冲量逐步修正独立时钟的漂移。输入中断时淡出调制信号，输入恢复后重新缓冲再继续处理。

**日本語**　再生側は共有キューから最大128サンプルずつ読み出し、読み出し済みの未処理サンプルもバッファ量に含めます。入力が復帰すると、最後に出力したモジュレーターの値から約2 msで新しい入力へ移行します。

**English**　Playback reads up to 128 samples at a time from the shared queue and counts staged samples toward buffer occupancy. When input resumes, it blends from the last modulator value to the new input over about 2 ms.

**简体中文**　播放侧每次从共享队列读取最多 128 个采样，暂存中尚未处理的采样也计入缓冲量。输入恢复后，从调制信号的最后输出值过渡到新输入，约需 2 毫秒。

### モニター / Monitoring / 监控

**日本語**　`--monitor` を追加すると、既存のSSHトンネル経由で対象ルートの `vocoder` を確認できます。マイク取り込み側のxrunと再生側のバッファ不足を区別できます。JSONの生成はモニター側で行います。

**English**　Add `--monitor` to read the selected route's `vocoder` status over the existing SSH tunnel. The snapshot reports microphone capture xruns and playback-side buffer starvation separately. The monitor handles JSON serialization.

**简体中文**　添加 `--monitor` 后，可通过现有 SSH 隧道查看目标路由的 `vocoder` 状态。快照分别报告麦克风采集 xrun 和播放侧缓冲耗尽次数。JSON 由监控线程生成。

```sh
curl -fsS http://127.0.0.1:8765/api/v1/snapshot |
  jq '.routes[] | select(.vocoder) | {group, channel, vocoder}'
```

| JSON | 日本語 | English | 简体中文 |
| --- | --- | --- | --- |
| `source` | `microphone` または `wav` | `microphone` or `wav` | `microphone` 或 `wav` |
| `ready` | 再生側で入力を使用できる状態 | Playback can consume the input | 播放侧可读取输入 |
| `buffered_frames` | 再生レートでの未処理フレーム数 | Queued frames at the playback rate | 按播放采样率计的待处理帧数 |
| `buffer_underflows` | 準備完了後に再生側の入力が尽きた回数 | Number of times playback ran out of input after prefill | 预缓冲后播放侧输入耗尽的次数 |
| `capture_xruns` | マイクのALSA取り込みxrun累計 | Microphone ALSA capture xruns | 麦克风 ALSA 采集 xrun 累计次数 |
| `capture_queue_overruns` | マイクの取り込み処理で転送キューが満杯になった回数 | Number of times the microphone worker found the transfer queue full | 麦克风线程遇到传输队列已满的次数 |

### オフライン検証 / Offline verification / 离线验证

```sh
cargo test --release --locked --bin synth vocoder_keeps -- --nocapture
```

**日本語**　Linuxのテストで、バッファ済みのモジュレーターとアナログ8音、連続CCを384 kHz・512フレームで処理します。描画時間の平均・p95・最大値、1.333 msのPCM周期を超えたブロック数、MIDIイベントから出力までのフレーム数を表示します。マイクから実際の音声出力までの遅延はPi 5実機検証の項目です。

**English**　The Linux test renders a buffered modulator, eight analog voices and continuous CC at 384 kHz in 512-frame blocks. It reports the mean, p95 and maximum render time, the number of blocks above the 1.333 ms PCM period, and the frame count from the MIDI event to output. Microphone-to-output latency is tracked in the Pi 5 hardware validation stage.

**简体中文**　Linux 测试使用缓冲的调制信号、八个模拟声部及连续 CC，以 384 kHz、每块 512 帧进行渲染。报告渲染时间的平均值、p95、最大值，超过 1.333 毫秒 PCM 周期的块数，以及从 MIDI 事件到输出的帧数。麦克风到实际音频输出的延迟在 Pi 5 实机验证阶段测量。

### 描画時間の切り分け / Render profiling / 渲染时间分析

```sh
cargo test --release --locked --bin synth profile_vocoder -- --ignored --nocapture --test-threads=1
```

**日本語**　384 kHz・512フレームでアナログ8音を保持し、64フレームごとにCC74とCC51を交互に送ります。音源単体、Vophexと入力キュー、Vophexとマイクのクロック補正（±1,200 ppm）を比較します。マイク入力は48 kHzの2.5 ms周期に相当する960フレーム単位で供給し、投入は計測区間の外で行います。各条件で256ブロックのウォームアップ後に2,048ブロックを測ります。描画スレッドのCPU時間と実経過時間を集計し、超過前後のコンテキスト切り替えとページフォールトも数えます。入力単体の計測では、配列からの変換、キュー読み出し、キューとクロック補正を比較します。

**English**　Hold eight analog notes at 384 kHz in 512-frame blocks and alternate CC74 and CC51 every 64 frames. Compare the synth alone, Vophex with its FIFO, and Vophex with microphone clock correction at ±1,200 ppm. The microphone fixture queues bursts of 960 frames, corresponding to a 2.5 ms capture period at 48 kHz. Feeding the queue takes place outside the timed section. Each case warms up for 256 blocks and measures 2,048 blocks. The benchmark records render-thread CPU time, wall time, and context switches and page faults around deadline misses. The input-only benchmark compares slice conversion, FIFO reads, and FIFO reads with clock correction.

**简体中文**　以 384 kHz、每块 512 帧持续发出八个模拟音源音符，每隔 64 帧交替发送 CC74 和 CC51。对比独立音源、带输入队列的 Vophex，以及启用 ±1,200 ppm 麦克风时钟校正的 Vophex。模拟麦克风在计时区间外以每批 960 帧填充队列，对应 48 kHz 下 2.5 毫秒的采集周期。每种条件预热 256 块，测量 2,048 块。记录渲染线程 CPU 时间、实际经过时间，以及超时前后的上下文切换与缺页。独立输入测试对比数组转换、队列读取及带时钟校正的队列读取。

**日本語**　再生側では入力を最大128サンプルずつ取り出し、クロック補間とフェードをまとめて処理します。補間の位相と直前の入力を、キューの再充填とMIDIイベントで描画を分割する箇所の両方で引き継ぎます。

**English**　The playback path reads up to 128 samples at a time and processes clock interpolation and fades in batches. It retains interpolation phase and the previous input across FIFO refills and MIDI event boundaries.

**简体中文**　播放通路每批读取最多 128 个采样，批量处理时钟插值和淡入淡出。跨队列补充点及 MIDI 事件边界保留插值相位与上一个输入。

| ARM64 Docker · 512 frames | Before p95 | After p95 | Period misses, before → after |
| --- | ---: | ---: | ---: |
| 入力キューのみ / FIFO only / 仅输入队列 | 1.71 µs | 0.54 µs | 0 → 0 |
| キューと補正 / FIFO and correction / 队列与校正 (+1,200 ppm) | 4.25 µs | 2.08 µs | 0 → 0 |
| キューと補正 / FIFO and correction / 队列与校正 (−1,200 ppm) | 4.42 µs | 2.08 µs | 0 → 1 |
| シンセ単体 / Synth only / 独立音源 | 0.516 ms | 0.594 ms | 33 → 61 |
| シンセとVophex、キューのみ / Synth and Vophex, FIFO only / 音源与 Vophex，仅队列 | 0.610 ms | 0.579 ms | 115 → 67 |
| シンセとVophex、マイク補正 / Synth and Vophex, mic correction / 音源与 Vophex，麦克风校正 (+1,200 ppm) | 0.559 ms | 0.559 ms | 88 → 63 |
| シンセとVophex、マイク補正 / Synth and Vophex, mic correction / 音源与 Vophex，麦克风校正 (−1,200 ppm) | 0.552 ms | 0.672 ms | 104 → 110 |

**日本語**　ARM64 Dockerで同じゲストCPUに固定し、変更前後を交互に各3回測定しました。p95は各回の値の中央値、周期超過は条件ごとの6,144ブロックの合計です。入力単体はスレッドCPU時間、シンセを含む行は実経過時間を示します。クロック補正の負荷は数µsで、シンセ単体にもp95の悪化が出ています。変更後のマイク2条件の超過173件のうち、CPU時間が周期内だったのは5件、ゲスト側のコンテキスト切り替えが記録されたのは49件でした。固定なしの比較ではシンセ単体を含む全条件でp95が大きく変動しました。ゲストから観測できる値で残りの外れ値の発生箇所を特定するには至っていません。

**English**　Alternate the before and after builds three times each in ARM64 Docker pinned to the same guest CPU. Each p95 is the median of the three run-level values. Miss counts are summed over 6,144 blocks per case. Input-only rows use thread CPU time. Rows with the synth use wall time. Clock correction takes a few microseconds, and p95 also increased for the synth alone. Of the 173 misses across the two microphone cases after the change, 5 stayed within the period on CPU time and 49 had a recorded guest context switch. With the guest CPU unpinned, p95 varied substantially in every case, including the synth alone. The guest counters did not locate the source of the remaining outliers.

**简体中文**　在 ARM64 Docker 中固定同一个客户机 CPU，交替运行修改前后版本各三次。p95 取三次对应结果的中位数，每种条件累计测量 6,144 块。仅输入的行采用线程 CPU 时间，包含音源的行采用实际经过时间。时钟校正耗时仅数微秒，独立音源的 p95 也有所上升。修改后两种麦克风条件合计超时 173 次，其中 5 次的 CPU 时间仍在周期预算内，49 次记录了客户机上下文切换。未固定 CPU 时，所有条件的 p95 都有较大波动，包括独立音源。现有客户机计数器尚无法定位剩余异常值的来源。

#### PCM周期の比較 / PCM period comparison / PCM 周期对比

```sh
cargo test --release --locked --bin synth profile_vocoder_mic_periods -- --ignored --nocapture --test-threads=1
```

**日本語**　同じサンプル数とCC間隔で512、1024、2048フレームを比較します。384 kHzの既定値は1024フレーム（2.667 ms）です。USB機器の遅延、ALSAのxrun、マイク取り込みスレッドの負荷はPi 5で測定します。

**English**　Compare 512, 1024 and 2048 frames using the same total number of samples and MIDI CC spacing. The default at 384 kHz is 1024 frames (2.667 ms). USB latency, ALSA xruns and microphone capture-thread load are measured on the Pi 5.

**简体中文**　以相同的总采样数和 MIDI CC 间隔对比 512、1024、2048 帧。384 kHz 的默认值为 1024 帧（2.667 毫秒）。USB 延迟、ALSA xrun 与麦克风采集线程负载在 Pi 5 实机上测量。

| PCM frames | Period | Wall p95 | Period misses / blocks |
| ---: | ---: | ---: | ---: |
| 512 | 1.333 ms | 0.609 ms | 36 / 6,144 |
| 1024 | 2.667 ms | 1.394 ms | 20 / 3,072 |
| 2048 | 5.333 ms | 2.477 ms | 39 / 1,536 |

**日本語**　変更後の+1,200 ppm条件で各3回比較しました。描画した総サンプル数は各周期で同じです。この比較では既定の1024フレームの超過件数が最も少なく、2048フレームでも超過が残りました。

**English**　Run each period three times with the updated build at +1,200 ppm. Every period size renders the same total number of samples. The 1024-frame default produced the fewest misses in this comparison, and 2048-frame misses remained.

**简体中文**　使用更新后的版本在 +1,200 ppm 下对每种周期运行三次。各周期渲染的总采样数相同。此次对比中，默认的 1024 帧超时次数最少，2048 帧仍有超时。

#### 1024フレームの処理内訳 / 1024-frame stage timing / 1024 帧处理分项

```sh
cargo test --release --locked --bin synth profile_vocoder_stages_384_khz -- --ignored --nocapture --test-threads=1
```

**日本語**　既定の1024フレーム（2.667 ms）でアナログ8音、連続CC74・CC51、+1,200 ppmのマイク入力を使います。模擬MIDIのキュー投入、イベント時刻の換算と振り分け、音源の描画、Vophexの入力準備とDSPを分けて測ります。振り分けの時間からイベント境界で呼ばれるルート描画を引き、重複計上を避けます。区間計測を無効にした通し測定も実行します。固定回数の整数演算を描画の直前に計測し、処理内容が変わらない対照のばらつきと比較します。

**English**　Use the default 1024 frames (2.667 ms) with eight analog voices, continuous CC74 and CC51, and simulated microphone input at +1,200 ppm. Time MIDI queue submission, event timestamp conversion and dispatch, instrument rendering, and Vophex input preparation and DSP separately. Subtract route rendering at event boundaries from dispatch time. Also measure the full callback with stage timing disabled. A fixed number of integer operations immediately before rendering provides a control for timing variation.

**简体中文**　使用默认的 1024 帧（2.667 毫秒），运行八个模拟声部、连续 CC74 和 CC51，以及偏移 +1,200 ppm 的模拟麦克风输入。分别测量 MIDI 入队、事件时间换算与分发、音源渲染以及 Vophex 输入准备和 DSP。事件边界的路由渲染时间从分发时间中扣除。还会关闭分项计时测量完整回调，并在渲染前测量固定次数的整数运算，作为时间波动的对照。

| ARM64 Docker · 1024 frames | p50, before → after | p95, before → after |
| --- | ---: | ---: |
| MIDI入隊 / MIDI enqueue / MIDI 入队 | 0.86 → 0.88 µs | 1.81 → 2.08 µs |
| MIDI振り分け / MIDI dispatch / MIDI 分发 | 11.90 → 10.77 µs | 35.31 → 33.54 µs |
| 音源 / Instrument / 音源 | 779 → 587 µs | 1.370 → 1.001 ms |
| Vophex | 117 → 117 µs | 279 → 242 µs |
| 全描画の実経過時間 / Whole render wall time / 完整渲染实际用时 | 0.954 → 0.717 ms | 1.612 → 1.296 ms |

**日本語**　同じゲストCPUに固定し、変更前後を各5回交互に測定した後、開始順を逆にして各3回繰り返しました。p50とp95は全8回の値の中央値です。変更後は共通のラダー係数を各サンプルで一度準備し、同じカットオフのボイスが再利用します。MPEなどの変調やオーバーサンプリングでカットオフが異なるときは、その値の係数を計算します。

**English**　Alternate the before and after builds five times each on the same guest CPU, then start with the other build and repeat three times each. Percentiles show the median of all eight run-level values. The updated synth prepares the common ladder coefficients once per sample and reuses them across voices with the same cutoff. A different cutoff from MPE, other modulation or oversampling gets its own coefficients.

**简体中文**　在同一个客户机 CPU 上交替运行修改前后版本各五次，再交换先运行的版本，各重复三次。百分位值取八次对应结果的中位数。更新后的音源每个采样仅准备一次共享梯形滤波系数，供截止频率相同的声部复用。MPE、其他调制或过采样改变截止频率时，按实际值计算系数。

**日本語**　区間計測を外した描画の周期超過は最初の比較で83 → 151件、反復測定で63 → 7件となり、合計では8,192ブロックあたり146 → 158件でした。区間計測を有効にした場合の合計は236 → 112件です。固定の整数演算は通常約22 µsで、最大28.88 msを記録しました。通し測定の変更後の超過158件のうち38件でゲスト側のコンテキスト切り替え、4件で実経過時間だけの超過を観測しました。外れ値の発生源の確定と実機での周期超過の評価は保留です。

**English**　With stage timing disabled, misses changed from 83 to 151 in the first comparison and from 63 to 7 in the repeat, for 146 to 158 misses per 8,192 blocks overall. With stage timing enabled, totals changed from 236 to 112. The fixed integer workload typically took about 22 µs and reached 28.88 ms. Of the 158 whole-render misses after the change, 38 showed a guest context switch and 4 exceeded the period only in wall time. The source of the outliers and deadline performance on hardware remain open.

**简体中文**　关闭分项计时时，第一轮对比的超时次数从 83 次变为 151 次，重复测量从 63 次变为 7 次，每 8,192 块累计从 146 次变为 158 次。启用分项计时时累计从 236 次变为 112 次。固定整数运算通常耗时约 22 µs，最大达到 28.88 ms。修改后的完整渲染超时中，38 次观测到客户机上下文切换，4 次仅实际经过时间超时。异常值来源和实机周期超时仍待确认。

#### 周期超過ブロックの記録 / Per-block deadline trace / 逐块超时记录

```sh
cargo test --release --locked --bin synth profile_vocoder_stages_384_khz -- \
  --ignored --nocapture --test-threads=1 > vophex-profile.log &&
  sed -n 's/^deadline_miss //p' vophex-profile.log > vophex-deadline-misses.jsonl
```

**日本語**　周期を超えた各ブロックについて、全描画、MIDI振り分け、音源、Vophex、残りの描画処理のCPU時間と実経過時間をナノ秒で記録します。MIDI入隊と固定整数演算は描画前に別々に測り、音源とVophexでは最長の処理区間も記録します。区間計測を外した通し測定は全描画と固定整数演算の時間を記録します。ゲストのコンテキスト切り替えとページフォールトは各描画の前後で数えます。JSONは各測定の終了後に出力します。

**English**　Each missed block records CPU and wall time in nanoseconds for the whole render, MIDI dispatch, instrument, Vophex and the remaining render work. MIDI enqueue and the fixed integer workload are timed separately before rendering. The trace also captures the longest instrument and Vophex spans. With stage timing disabled, each miss records the whole render and fixed-work timings. Guest context switches and page faults are counted around each render. JSON is emitted after each run.

**简体中文**　每个超时块以纳秒记录完整渲染、MIDI 分发、音源、Vophex 及其余渲染处理的 CPU 时间和实际经过时间。MIDI 入队与固定整数运算在渲染前单独计时，同时记录音源与 Vophex 各自最耗时的处理区间。关闭分项计时时，仅记录完整渲染和固定运算的时间。还会在每次渲染前后统计客户机上下文切换及缺页。每次测试结束后输出 JSON。

| ARM64 Docker · 1024 frames | p50, before → after | p95, before → after |
| --- | ---: | ---: |
| MIDI入隊 / MIDI enqueue / MIDI 入队 | 0.67 → 0.65 µs | 1.21 → 1.19 µs |
| MIDI振り分け / MIDI dispatch / MIDI 分发 | 9.77 → 9.31 µs | 24.46 → 23.73 µs |
| 音源 / Instrument / 音源 | 362 → 304 µs | 668 → 614 µs |
| Vophex | 98.54 → 93.85 µs | 154.85 → 155.62 µs |
| 全描画の実経過時間 / Whole render wall time / 完整渲染实际用时 | 432 → 389 µs | 773 → 757 µs |

**日本語**　同じゲストCPUに固定し、変調量がゼロのときのオシレーター処理を短縮する前後を各6回交互に測定しました。表は各回のp50・p95の中央値です。区間計測を外した周期超過は18 → 7件、区間計測つきでは57 → 30件でした。各条件の合計は6,144ブロックです。112件すべての超過記録に版、実行番号、計測モードを付けました。 [ブロック別JSONL](benchmarks/vophex-1024-deadline-misses.jsonl)

**English**　On the same guest CPU, alternate six runs per build before and after simplifying the oscillator path at zero modulation. The table reports the median p50 and p95 across runs. Deadline misses changed from 18 to 7 with stage timing disabled and from 57 to 30 with it enabled, over 6,144 blocks per condition. All 112 records include the build, run number and timing mode. [Per-block JSONL](benchmarks/vophex-1024-deadline-misses.jsonl)

**简体中文**　在同一个客户机 CPU 上交替运行修改前后版本各六次，比较零调制时的振荡器简化路径。表格为各次 p50 和 p95 的中位数。每种条件共 6,144 块。关闭分项计时时，超时次数从 18 降至 7；启用时从 57 降至 30。全部 112 条记录均附有版本、运行编号和计时模式。 [逐块 JSONL](benchmarks/vophex-1024-deadline-misses.jsonl)

**日本語**　変更後の通し測定では、7件中3件でCPU時間が周期内に収まり、3件すべてでゲストのコンテキスト切り替えがありました。たとえば第2回のブロック806はCPU時間0.822 ms、実経過時間3.618 msでした。一方、区間計測つきの30件ではCPU時間も周期を超え、実経過時間が最長の区間は22件で音源、4件でVophex、4件で残りの描画処理でした。固定演算自体も通常約24 µsから最大5.329 msまで変動しました。処理区間のCPU時間にはゲスト内で計測された外れ値も含まれ、残る超過の発生源には実機での確認が必要です。

**English**　In the updated whole-render runs, CPU time stayed within the deadline in three of seven misses, and all three had a guest context switch. For example, run 2 block 806 took 0.822 ms of thread CPU time and 3.618 ms of wall time. In the 30 instrumented misses, CPU time also exceeded the deadline. The largest wall-time component was the instrument in 22 cases, Vophex in four and other rendering in four. The fixed control workload typically took about 24 µs and reached 5.329 ms. The stage CPU measurements also include outliers observed in the guest, and hardware validation is needed to resolve the remaining misses.

**简体中文**　修改后的完整渲染中，7 次超时有 3 次 CPU 时间仍在周期预算内，这 3 次均出现客户机上下文切换。例如第 2 次运行的第 806 块，CPU 时间为 0.822 毫秒，实际耗时为 3.618 毫秒。启用分项计时的 30 次超时中，CPU 时间也超过周期。实际耗时最高的分项有 22 次是音源、4 次是 Vophex、4 次是其余渲染处理。固定对照运算通常耗时约 24 微秒，最大达到 5.329 毫秒。各阶段的 CPU 时间也包含客户机中观测到的异常值，剩余超时来源仍需实机确认。

#### ゲストの実行待ちの切り分け / Guest scheduling attribution / 客户机调度分析

**日本語**　周期超過の記録に、描画前後の `/proc/thread-self/schedstat` の差分を追加しました。 `guest_scheduler` には実行時間、実行キューでの待ち時間、スケジューラーのタイムスライス数が入ります。CPU時間と実経過時間の差に加え、ゲストで観測できた実行待ちを確認できます。カウンターの取得はオフライン計測の描画区間外で行います。 [Linuxのスケジューラー統計](https://docs.kernel.org/scheduler/sched-stats.html#proc-pid-schedstat)

**English**　Each overrun now includes the difference between `/proc/thread-self/schedstat` snapshots taken around rendering, when the file is available. The `guest_scheduler` fields report runtime, run-queue wait and the number of timeslices. Compare the reported guest wait with the gap between render CPU and wall time. The offline benchmark reads the counters outside the timed render. [Linux scheduler statistics](https://docs.kernel.org/scheduler/sched-stats.html#proc-pid-schedstat)

**简体中文**　超时记录增加了渲染前后 `/proc/thread-self/schedstat` 的差值。文件可读取时，`guest_scheduler` 中记录运行时间、运行队列等待时间和时间片数量。可将客户机等待时间与渲染 CPU 时间和实际耗时之差对照。离线测试在渲染计时区间外读取计数器。 [Linux 调度器统计](https://docs.kernel.org/scheduler/sched-stats.html#proc-pid-schedstat)

**日本語**　較正では、同じゲストCPU上で短時間の競合プロセスを1つ実行し、通常時と同じ音声ベンチマークを繰り返しました。対象のCPUに固定したARM64コンテナで、リリースビルドを済ませてから比較します。

**English**　For calibration, run the same audio benchmark with one short-lived competing process on the same guest CPU. Build in release mode before comparing the runs in a pinned ARM64 container.

**简体中文**　校准时，在同一个客户机 CPU 上加入一个短时竞争进程，并重复相同的音频测试。先完成 release 构建，再在固定 CPU 的 ARM64 容器中对照运行。

```sh
(
  (while :; do :; done) &
  competitor=$!
  trap 'kill "$competitor" 2>/dev/null || :' EXIT
  cargo test --release --locked --bin synth profile_vocoder_stages_384_khz -- \
    --ignored --nocapture --test-threads=1
)
```

| Whole render · 1,024 blocks each | Wall deadline misses | CPU within deadline | Run-queue wait ≥ 1 ms on a miss | Median run-queue wait on misses |
| --- | ---: | ---: | ---: | ---: |
| 競合を追加せずに計測 / No added contender / 未添加竞争进程 | 93 | 2 | 4 | 0 ms |
| 同じゲストCPUに競合を追加 / Contender on the same guest CPU / 同核加入竞争进程 | 313 | 234 | 286 | 3.060 ms |

**日本語**　競合ありのCPU時間が周期内だった234件のうち229件で、実経過時間とCPU時間の差がゲストの実行待ちと0.1 ms以内で一致しました。以前の記録にも、変更後の通し測定でCPU時間が周期内だった超過が3件ありました。その記録にはゲストの実行待ち時間が含まれていません。区間計測つきの変更後の30件では、音源の単一区間だけで周期を超えたものが12件、Vophexの単一区間で超えたものが3件ありました。短い区間に集中したこれらの外れ値について、今回の待ち時間の計測はゲスト内で観測できる要因を示します。

**English**　Under contention, the wall-minus-CPU gap was within 0.1 ms of guest run-queue wait in 229 of the 234 misses whose CPU time fit the deadline. The earlier updated-build trace had three whole-render misses with CPU time within budget. That trace predates the wait counter. Among its 30 instrumented misses, a single instrument span exceeded the period in 12 cases, and a single Vophex span did so in three. The new counter identifies waiting that the guest scheduler can observe.

**简体中文**　加入竞争后，234 次 CPU 时间仍在周期内的超时中，有 229 次的实际耗时与 CPU 时间之差和客户机运行队列等待时间相差不超过 0.1 毫秒。较早的更新版完整渲染记录中有 3 次 CPU 时间仍在预算内的超时，当时尚未记录运行队列等待时间。旧记录中启用分项计时的 30 次超时里，12 次音源单个区间就超过周期，3 次 Vophex 单个区间超过周期。新计数器可识别客户机调度器观测到的等待因素。

| ARM64 Docker · 1024 frames | p50, before → after | p95, before → after |
| --- | ---: | ---: |
| MIDI振り分け / MIDI dispatch / MIDI 分发 | 9.65 → 9.81 µs | 19.29 → 18.33 µs |
| 音源 / Instrument / 音源 | 358 → 316 µs | 702 → 679 µs |
| Vophex | 111 → 113 µs | 147 → 166 µs |
| 全描画の実経過時間 / Whole render wall time / 完整渲染实际用时 | 493 → 420 µs | 934 → 990 µs |

**日本語**　4段ラダーのフィードバック計算に使った中間値を各段の出力にも使い、ARM64では積和演算でまとめました。競合プロセスを追加しない同じゲストCPUで変更前後を各6回交互に測定し、表に各回のp50とp95の中央値を示しました。6,144ブロックあたりの周期超過は、区間計測を外した場合で27 → 43件、区間計測つきで36 → 39件でした。変更後の通し測定の43件中34件ではゲストの実行キュー待ちが0で、42件ではCPU時間も周期を超えました。ゲストの待ち時間から説明できる超過を切り分けられます。残るCPUタイミングの大きな外れ値の発生箇所は、Pi 5実機での検証項目です。

**English**　The four-pole ladder reuses the feedback calculation intermediates for the four taps, with fused multiply-add on ARM64. Alternate six runs per build on the same guest CPU with no added contender. The table reports the median run-level p50 and p95. Deadline misses per 6,144 blocks changed from 27 to 43 with stage timing disabled and from 36 to 39 with it enabled. In the 43 updated whole-render misses, guest run-queue wait was zero in 34 and CPU time exceeded the period in 42. The guest wait counter separates the misses explained by recorded wait. The remaining large CPU timing outliers require Pi 5 validation.

**简体中文**　四极梯形滤波器在计算各级输出时复用反馈计算的中间值，并在 ARM64 上使用融合乘加。在同一个客户机 CPU 上交替运行修改前后版本各六次，期间不另外加入竞争进程。表格为各次 p50 和 p95 的中位数。每 6,144 块在关闭分项计时时超时从 27 次增至 43 次，启用时从 36 次增至 39 次。修改后的完整渲染超时中，34 次的客户机运行队列等待为零，42 次 CPU 时间也超过周期。等待计数器可单独识别观测到的客户机排队延迟，其余较长的 CPU 计时异常仍需 Pi 5 实机验证。

**記録 / Trace / 记录**　全922件の超過 / 922 deadline misses / 全部 922 条超时记录 [JSONL](benchmarks/vophex-1024-scheduler-misses.jsonl)

#### 実行待ち0の短区間 / Short spans with zero run-queue wait / 零运行队列等待的短区间

```sh
cargo test --release --locked --bin synth profile_vocoder_stages_384_khz -- \
  --ignored --nocapture --test-threads=1
cargo test --release --locked --bin synth profile_vocoder_fixed_spans_384_khz -- \
  --ignored --nocapture --test-threads=1
```

**日本語**　以前の変更後の区間計測では、ゲストの実行待ちが0だった超過37件のうち、音源の単一区間で周期を超えたものが20件、Vophexで超えたものが3件ありました。今回は、超過ブロック内のすべての音源・Vophex区間について、処理フレーム数、CPU時間、実経過時間を記録します。描画前の固定演算に加え、超過直後にも同じ演算を計測します。別の対照では実際の描画を外し、固定整数演算を1ブロックあたり16区間実行して、1 ms以上かかった区間を含むブロックと周期超過を記録します。

**English**　In the preceding updated-build trace, 37 instrumented overruns had zero guest run-queue wait. A single instrument span exceeded the period in 20 cases and a single Vophex span in three. The updated trace records frames, CPU time and wall time for every instrument and Vophex span in a missed block. It repeats the fixed workload immediately after a miss. A separate control runs 16 fixed integer workloads per block in place of audio rendering and records blocks with a span of at least 1 ms or a deadline miss.

**简体中文**　此前更新版的分项记录中，有 37 次超时的客户机运行队列等待为零。其中 20 次音源单个区间就超过周期，3 次为 Vophex 单个区间。新记录保存每个超时块中所有音源及 Vophex 区间的帧数、CPU 时间和实际耗时。超时后立即重复渲染前的固定运算。独立对照每块执行 16 个固定整数运算区间，记录含耗时至少 1 毫秒区间的块和周期超时。

**日本語**　対照は6回、合計98,304区間を計測しました。各回の中央値は約21〜24 µsでした。第6回のブロック709では、ゲストの実行待ちが0で、固定演算の単一区間がCPU時間2.670 ms、実経過時間2.671 msになりました。音声処理を含まない対照で、周期超過と同じ型のタイミング外れ値が再現しました。

**English**　Across six control runs, 98,304 spans were measured, with run medians of about 21–24 µs. In run 6, block 709 had zero guest run-queue wait, and one fixed-work span took 2.670 ms of CPU time and 2.671 ms of wall time. This reproduces the timing signature in a workload with no audio processing.

**简体中文**　独立对照共运行六次，测量 98,304 个区间。各次运行的中位数约为 21–24 微秒。第 6 次运行的第 709 块中，客户机运行队列等待为零，单个固定运算区间的 CPU 时间为 2.670 毫秒，实际耗时为 2.671 毫秒。仅运行固定运算即可复现同类计时异常。

| ARM64 Docker · 1024 frames | p50, before → after | p95, before → after |
| --- | ---: | ---: |
| 音源のCPU時間 / Instrument CPU / 音源 CPU 时间 | 294 → 253 µs | 388 → 327 µs |
| VophexのCPU時間 / Vophex CPU / Vophex CPU 时间 | 96 → 89 µs | 116 → 109 µs |
| 全描画の実経過時間 / Whole render wall time / 完整渲染实际用时 | 411 → 343 µs | 614 → 523 µs |

**日本語**　ラダーの非線形フィードバック補正では、ソフトクリップとその微分が共有する分母を打ち消し、通常の補正経路で各反復の除算を2回から1回に減らしました。誤差判定にも同じ変形を適用しています。同じARM64ゲストCPUで変更前後を各6回交互に測り、各回のp50とp95の中央値を比較しました。6,144ブロックあたりの超過は、区間計測を外すと14 → 2件、区間計測つきでは2 → 16件でした。後者の変更後16件のうち15件は1回の測定に集中しました。

**English**　The ladder cancels the denominator shared by the soft clip and its derivative, reducing the usual correction path from two divisions to one per iteration. The same transformation preserves the error test. Six alternating runs per build on the same ARM64 guest CPU produce the reported median run-level p50 and p95. Over 6,144 blocks per case, misses changed from 14 to 2 with stage instrumentation disabled and from 2 to 16 with it enabled. Fifteen of the 16 instrumented misses after the change occurred in one run.

**简体中文**　梯形滤波器消去软削波函数及其导数的共同分母，使常规校正路径中每次迭代的除法从两次减为一次。误差判断也使用同样的变换。在同一个 ARM64 客户机 CPU 上交替运行修改前后版本各六次，表格取各次 p50 和 p95 的中位数。每种条件共 6,144 块。关闭分项计时时超时从 14 次降至 2 次，启用时从 2 次增至 16 次，修改后的 16 次中有 15 次集中在同一次运行。

**日本語**　変更後の区間計測で実行待ちが0だった16件のうち、同じ64フレームの音源区間ひとつが周期を超えたものは7件、Vophexは3件でした。第5回のブロック384では音源の1区間が16.031 msで、同じブロックの他の音源区間の中央値は27.8 µsでした。直前のブロック383ではVophexの1区間が実経過8.560 ms、CPU時間0.106 msで、ブロック全体の両時計の差は0.501 µsでした。このように区間のCPU時間と実経過時間の差がブロック全体の差と一致しない場合があります。固定演算でも実行待ち0の外れ値が出たため、個々の外れ値が発生した箇所はPi 5で引き続き確認します。

**English**　After the change, 16 instrumented overruns had zero recorded run-queue wait. A single 64-frame instrument span exceeded the period in seven of those overruns and a single Vophex span did so in three. In run 5, block 384 had an instrument span of 16.031 ms, while the median of the other instrument spans in that block was 27.8 µs. In block 383, a Vophex span took 8.560 ms of wall time and 0.106 ms of CPU time, while the whole block's clock difference was 0.501 µs. The CPU-versus-wall gap for an individual span can diverge from the whole-block gap. The fixed workload also exhibited zero-wait outliers, and Pi 5 validation remains pending.

**简体中文**　修改后的分项计时中，有 16 次超时的运行队列等待为零。其中 7 次音源单个 64 帧区间超过周期，3 次是 Vophex 单个区间。第 5 次运行的第 384 块中，一个音源区间耗时 16.031 毫秒，同块其余音源区间的耗时中位数为 27.8 微秒。前一个第 383 块中，一个 Vophex 区间实际耗时 8.560 毫秒、CPU 时间为 0.106 毫秒，而整块的两种计时仅相差 0.501 微秒。单个区间的两种计时之差可能与整块差值不同。固定运算也出现零等待的异常耗时，仍待 Pi 5 实机验证。

**記録 / Trace / 记录**　描画の超過34件と固定演算の外れ値13件 / 34 render misses and 13 fixed-work outliers / 34 条渲染超时与 13 条固定运算异常 [JSONL](benchmarks/vophex-1024-short-span-outliers.jsonl)

#### 計測負荷の比較 / Profiler overhead / 计时开销

```sh
cargo test --release --locked --bin synth profile_vocoder_instrumentation_384_khz -- \
  --ignored --nocapture --test-threads=1
cargo test --release --locked --bin synth profile_vocoder_wall_384_khz -- \
  --ignored --nocapture --test-threads=1
```

**日本語**　低負荷モードはMIDI・音源・Vophexの区間を単調時計で測り、ブロックごとの合計を保持します。スレッドCPU時間はブロック単位で測ります。詳細モードは区間ごとにCPU時間と実経過時間を測り、短区間の明細も記録します。本番の描画コードでは計測フックはテストビルドにだけ含まれます。

**English**　The low-overhead mode uses a monotonic clock for MIDI, instrument and Vophex spans and keeps their totals per block. It measures thread CPU time once per block. Detailed mode measures CPU and wall time per span and retains individual samples. The renderer includes the profiling hooks only in test builds.

**简体中文**　低开销模式使用单调时钟测量 MIDI、音源和 Vophex 区间，并保留每块的合计值。线程 CPU 时间按块测量。详细模式逐区间测量 CPU 时间和实际经过时间，并保留单项记录。渲染器的分析钩子仅编译到测试构建中。

**日本語**　前回15件が集中した第5回では、12件がブロック383〜480に発生しました。15件すべてでゲストの実行待ち、コンテキスト切り替え、ページフォールトは0でした。前後の固定演算で100 µsを超えたのは1件で、描画は最大16.656 msでした。

**English**　In the previous run 5, 12 of the 15 clustered misses occurred between blocks 383 and 480. All 15 recorded zero guest run-queue wait, context switches and page faults. The fixed probe before or after the render exceeded 100 µs in one case. Render time reached 16.656 ms.

**简体中文**　此前第 5 次运行中集中的 15 次超时，有 12 次出现在第 383 至 480 块。15 次的客户机运行队列等待、上下文切换和缺页均为零。渲染前后固定运算超过 100 微秒的只有 1 次，最长渲染耗时达到 16.656 毫秒。

| ARM64 Docker · 1024 frames | Interval timing | CPU p50 | Wall p95 | Deadline misses |
| --- | --- | ---: | ---: | ---: |
| 描画 / Render / 渲染 | Off | 294.5 µs | 395.9 µs | 0 |
| 描画 / Render / 渲染 | Wall | 302.0 µs | 468.3 µs | 1 |
| 描画 / Render / 渲染 | Detailed | 348.3 µs | 467.6 µs | 0 |
| 固定演算 / Fixed / 固定运算 | Off | 416.9 µs | 478.4 µs | 6 |
| 固定演算 / Fixed / 固定运算 | Wall | 424.7 µs | 523.6 µs | 1 |
| 固定演算 / Fixed / 固定运算 | Detailed | 454.5 µs | 539.7 µs | 18 |

**日本語**　ゲストCPUを1つに固定し、3モードを全6通りの順番で測定しました。条件ごとに6,144ブロックで、表のp50・p95は各回の値の中央値です。描画は384 kHzの8音と連続CC、固定演算は描画と同じ計測箇所を持つ16組の整数演算です。同じ回の区間計測なしとの差の中央値は、描画の追加CPU時間が低負荷4.9 µs、詳細48.4 µs、固定演算が低負荷8.0 µs、詳細37.5 µsでした。

**English**　Pin to one ARM64 guest CPU and run the three modes in all six orders. Each condition covers 6,144 blocks. The table uses medians of the run-level p50 and p95 values. The render uses eight voices at 384 kHz with continuous CC. The control runs 16 groups of fixed integer work with the same timing boundaries. Relative to the off mode in the same round, median extra CPU time was 4.9 µs for wall timing and 48.4 µs for detailed timing in the render, and 8.0 µs and 37.5 µs in the control.

**简体中文**　固定一个 ARM64 客户机 CPU，按所有六种顺序运行三种模式。每种条件共 6,144 块，表中的 p50 和 p95 为各次运行结果的中位数。渲染以 384 kHz 运行八个音符及连续 CC；对照使用与渲染相同计时边界的 16 组固定整数运算。相较同轮关闭分项计时，渲染额外 CPU 时间的中位数为低开销 4.9 微秒、详细 48.4 微秒，对照组分别为 8.0 微秒和 37.5 微秒。

**日本語**　固定演算の詳細計測は18件中17件が第3回に、区間計測なしは6件すべてが第1回に集中しました。区間計測なしの固定演算でも、ゲストの実行待ちが0で実経過10.989 msを記録しました。通常の計測コストと、測定回にまとまって発生する長い外れ値を区別できます。前回の集中の直接原因は未確定です。

**English**　With the fixed workload, 17 of 18 detailed-mode misses fell in round 3, and all six off-mode misses fell in round 1. One off-mode control block took 10.989 ms of wall time with zero recorded guest wait. The benchmark separates typical profiling overhead from bursts of long outliers. The trigger of the previous cluster remains unresolved.

**简体中文**　固定运算的详细模式 18 次超时中有 17 次集中在第 3 轮，关闭分项计时的 6 次全部集中在第 1 轮。关闭分项计时的对照也出现了客户机等待为零、实际耗时 10.989 毫秒的块。可区分通常的计时开销与成组出现的长耗时异常。此前那组突发的直接原因仍未确定。

**記録 / Trace / 记录**　測定36件と外れ値121件 / 36 case summaries and 121 outliers / 36 个条件摘要和 121 条异常记录 [JSONL](benchmarks/vophex-1024-profiler-comparison.jsonl)

#### キャリア最適化時の測定 / Carrier optimization results / 载波优化结果

| ARM64 Docker | CPU p50, before → after | Wall p50, before → after | Wall p95, before → after | Wall > 1.333 ms, before → after |
| --- | ---: | ---: | ---: | ---: |
| シンセ単体 / Synth only / 独立音源 | 329 → 213 µs | 331 → 213 µs | 622 → 570 µs | 24 → 18 |
| Vophex + WAV queue | 392 → 262 µs | 393 → 263 µs | 809 → 561 µs | 54 → 50 |
| Vophex + microphone queue | 400 → 264 µs | 402 → 265 µs | 626 → 658 µs | 43 → 13 |

**日本語**　変更前後を同じARM64 Docker環境で各3回計測しました。p50とp95は各回の値の中央値で、周期超過数は条件ごとの3,072ブロックの合計です。変更前は実経過時間の超過121件のうち120件が描画スレッドのCPU時間でも超過しました。シンセ単体でも超過したため、各ボイスのラダーで誤差上限を満たした場合は2回目の反復を省き、低振幅の出力飽和を多項式で計算するようにしました。マイク条件のp95は上昇し、周期超過も残りました。実機での原因の確定と安定性の判定は保留です。

**English**　The before and after builds each ran three times in the same ARM64 Docker environment. The p50 and p95 columns show the median of the three run-level values. Miss counts are summed over 3,072 blocks per case. Before the changes, the render thread's CPU time exceeded the period in 120 of 121 wall-time misses. The synth alone also missed deadlines. Each voice now skips the ladder's second iteration when its error bound is met and uses a polynomial for low-amplitude output saturation. Microphone p95 increased and some misses remain. Hardware diagnosis and validation are pending.

**简体中文**　修改前后各自在同一 ARM64 Docker 环境运行三次。p50 和 p95 取三次对应结果的中位数，周期超时数按每种条件的 3,072 块合计。修改前实际经过时间有 121 次超时，其中 120 次的渲染线程 CPU 时间也超过周期。独立音源也出现超时。因此，梯形滤波每个声部在满足误差上限后省略第二次迭代，低振幅输出饱和用多项式计算。麦克风条件的 p95 上升，仍有部分周期超时。原因确认和稳定性验证留待实机完成。

## Rust API

**日本語**　`effects::Vocoder` はサンプル単位と任意サイズのブロックに対応します。`with_bands` で1〜32帯域を指定できます。`audio::filter_bank` の `BandSpec`、`FilterBank`、`EnvelopeFollower` は単独で再利用できます。出力の左右に同じ分析エンベロープを使い、キャリアの左右信号は独立に処理します。係数とバッファは初期化時に準備します。

**English**　`effects::Vocoder` accepts individual samples and arbitrary-sized blocks. Use `with_bands` for custom layouts with 1–32 bands. `BandSpec`, `FilterBank` and `EnvelopeFollower` are reusable through `audio::filter_bank`. Both carrier channels use the same analysis envelopes and retain their own filtering state. Coefficients and buffers are prepared at initialization.

**简体中文**　`effects::Vocoder` 支持逐帧处理和任意大小的缓冲区。可用 `with_bands` 自定义 1–32 个频带。`audio::filter_bank` 中的 `BandSpec`、`FilterBank` 和 `EnvelopeFollower` 可单独复用。载波左右声道共享分析包络，各自保留滤波状态。系数和缓冲区在初始化时准备。

[フィルターバンク方式 / Filter-bank vocoding / 滤波器组声码器](https://cycling74.com/tutorials/a-basic-vocoder-tutorial-part-2) · [バンドパスの設計 / Band-pass biquads / 带通双二阶滤波器](https://www.w3.org/TR/audio-eq-cookbook/)
