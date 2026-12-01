# サンプラー / Sampler / 采样器

## 384 kHz / 32-bit PCM

```sh
target/release/synth --record-sample hw:CARD=USB,DEV=0 take.wav 384000 2 384000 --pcm-format s32
target/release/synth 20:0 hw:CARD=DAC,DEV=0 --instrument sampler --sample-bank bank.json --sample-rate 384000 --pcm-format s32
```

`bank.json`

```json
{"zones":[{"note":60,"wav":"take.wav"}]}
```

**日本語**　上の例はステレオで1秒録音し、MIDIノート60に割り当てます。384 kHz・S32対応の入出力デバイスを指定してください。PCM32 WAVは整数のまま起動時に読み込みます。補間、ループ継ぎ目、エンベロープ、8音の加算は倍精度です。エフェクトを使わないサンプラールートでは、ゲイン・パン・トラックミックス・ピーク制限まで倍精度で処理し、最後にS32へ丸めます。ディレイ使用中、またはコーラス・リバーブ・パッチグラフを構成したルートは既存のFloat32エフェクト経路を通ります。

**English**　The example records one second of stereo audio and maps it to MIDI note 60. Use input and output devices that support 384 kHz and signed 32-bit PCM. The engine preloads PCM32 samples as integers and uses double precision for interpolation, loop crossfades, envelopes and the eight-voice sum. Dry sampler routes also use double precision for gain, balance, track mixing and peak limiting before the final S32 conversion. Routes with an active delay or a configured chorus, reverb or patch graph pass through the existing Float32 effects path.

**简体中文**　示例录制一秒立体声音频并映射到 MIDI 音符 60。输入和输出设备需支持 384 kHz 及有符号 32 位 PCM。引擎在启动时以整数载入 PCM32 采样，以双精度处理插值、循环交叉淡化、包络和八声部求和。干声采样轨道的增益、声像、混音和限峰也采用双精度，最终转换为 S32。启用延迟或配置合唱、混响、效果图的轨道经过原有 Float32 效果通路。

Rust API · `Clip::from_pcm32` · `Clip::pcm32_frames` · `Recorder::new_pcm32` · `Sampler::render_f64` · `Clip::write_native_wav`

## 録音・編集・再生 / Record, edit, and play / 录音、编辑与播放

```sh
cargo build --release --locked --bin synth
target/release/synth --record-sample plughw:CARD=USB,DEV=0 take.wav 48000 1 24000
target/release/synth --trim-sample take.wav tone.wav 480 23520
target/release/synth --cut-sample take.wav cut.wav 7200 9600 96
target/release/synth 20:0 hw:CARD=DAC,DEV=0 \
  --instrument sampler --sample-bank bank.json --sample-rate 384000
```

`bank.json`

```json
{
  "zones": [
    {"note": 60, "wav": "tone.wav", "velocity_min": 1, "velocity_max": 79},
    {"note": 60, "wav": "tone.wav", "velocity_min": 80, "velocity_max": 127,
     "loop": {"start": 2400, "end": 22000, "crossfade_frames": 240}},
    {"note": 62, "wav": "cut.wav"}
  ]
}
```

### 日本語

録音コマンドの引数は ALSA 入力、出力 WAV、サンプルレート、チャンネル数、録音フレーム数です。デバイス名は環境に合わせて変更してください。録音形式の既定は16 bit PCMで、Float32 WAVに保存します。末尾に `--pcm-format s32` を指定すると、符号付き32 bit整数で録音・保存します。モノ入力は左右に複製し、32 bit整数WAVの編集結果も整数で保存します。編集範囲は元のファイルのフレーム番号で、開始を含み終了を含みません。`--trim-sample` は範囲を残し、`--cut-sample` は範囲を削除します。カット末尾のオプション引数は継ぎ目のクロスフェード長で、その分も出力が短くなります。編集後の波形に合わせて、バンクのループ点を指定してください。

ノート番号で WAV を割り当て、同じノートに重複しないベロシティ範囲を指定できます。WAV はバンク JSON からの相対パスで指定できます。ベロシティ範囲の省略時は 1〜127 です。レイヤー選択は 7 ビット相当で行い、再生ゲインには MIDI 2.0 の16ビットベロシティもそのまま反映します。ループの終点は含みません。Note Off で約5 msかけて消音し、CC64 で消音を保留できます。既存の MIDI 1.0／UMP 入力を使い、最大8音を各ルートで独立して再生します。

WAV は mono／stereo の非圧縮 PCM または32ビット浮動小数点を読み込みます。起動時に検証・デコードし、ライブ入力とソングのトラックは同じバンクを共有します。異なるバンクが同じWAVを参照してもデコードは1回です。再生位置とエンベロープはトラックごとに独立します。起動ログには共有PCMのバイト数とルート別のエフェクトバッファ容量を表示します。演奏中は元のサンプルレートから線形補間で再生します。Rust では `sampler::{Bank, Sampler, Clip, Recorder}` が利用でき、ALSA 録音は `hardware::capture::record_clip` で行えます。

### English

The recording arguments are ALSA input, output WAV, sample rate, channel count, and number of frames. Replace the device names with your own. Capture defaults to 16-bit PCM with Float32 WAV export. Append `--pcm-format s32` to capture and save signed 32-bit PCM. Mono input is duplicated. Editing signed PCM32 retains the integer format. Edit ranges use source frame indices with an inclusive start and exclusive end. Trim keeps the range and cut removes it. An optional cut crossfade blends the join and shortens the output by the overlap. Set loop points against the edited file.

Each MIDI note can map to one or more WAVs using disjoint velocity ranges. Paths can be relative to the bank manifest. Velocity ranges default to 1–127. Layer selection uses a seven-bit equivalent, and playback gain retains full MIDI 2.0 velocity resolution. Loops use an exclusive end. Note Off applies an approximately 5 ms fade, which the CC64 pedal can defer. MIDI 1.0 and UMP routes each have eight independent voices.

The bank decodes mono or stereo uncompressed PCM and 32-bit float WAV at startup. Live input and song tracks share prepared banks. A WAV used by several banks is decoded once. Playback cursors and envelopes remain independent. Startup logs report shared PCM bytes and per-route effect buffer bytes. Playback interpolates directly from the source sample rate. The Rust APIs are `sampler::{Bank, Sampler, Clip, Recorder}` and, for ALSA capture, `hardware::capture::record_clip`.

### 简体中文

录音参数依次为 ALSA 输入设备、输出 WAV、采样率、声道数和帧数。请按实际环境替换设备名称。默认以 16 位 PCM 录音并保存为 Float32 WAV。在末尾加上 `--pcm-format s32` 即可录制并保存有符号 32 位整数 PCM。单声道复制到左右声道，编辑 PCM32 文件后仍保存为整数格式。编辑使用原文件帧索引，包含起点且不含终点。Trim 保留选区，Cut 删除选区。可选的交叉淡化会平滑拼接处，并按重叠帧数缩短文件。请根据编辑后的文件设置循环点。

每个 MIDI 音符可通过互不重叠的力度区间分配多个 WAV。文件路径可相对于采样库清单，力度区间默认是 1 至 127。分层选择使用等效的 7 位力度，播放增益保留 MIDI 2.0 的完整力度精度。循环终点不包含在循环内。Note Off 会触发约 5 ms 的淡出，CC64 可延后淡出。MIDI 1.0 和 UMP 的各路由独立支持八复音。

启动时解码单声道或立体声的非压缩 PCM 与 32 位浮点 WAV，实时输入和歌曲轨道共享已加载的采样库。多个库引用同一 WAV 时只解码一次。各轨独立维护播放位置和包络。启动日志分别列出共享 PCM 字节数和各路由的效果缓冲区字节数。播放时根据源采样率进行线性插值。Rust 接口为 `sampler::{Bank, Sampler, Clip, Recorder}`，ALSA 录音接口为 `hardware::capture::record_clip`。

[リズムマシンで鳴らす / Trigger from the drum machine / 通过鼓机触发](rhythm.md)

## 鍵盤範囲と発音エンベロープ / Key range and amplitude envelope / 键位范围与振幅包络

```json
{
  "zones": [
    {
      "note": 60,
      "key_min": 54,
      "key_max": 66,
      "wav": "tone.wav",
      "envelope": {"attack_ms": 4, "decay_ms": 180, "sustain_level": 0.65, "release_ms": 120}
    }
  ]
}
```

`note` は原音の基準音です。両端を含む `key_min`／`key_max` を指定すると、基準音からの差に応じて再生速度を変えます。省略時は従来どおり `note` のみです。アタック・ディケイ・リリースは0〜10秒で指定できます。既定値は順に1 ms、0 ms、5 msです。`sustain_level` は発音ピークに対する保持レベルで、0〜1、既定値は1です。Note Off がアタックやディケイ中に届いても、その時点の音量からリリースします。CC64 ペダルでリリースを保留できます。手弾きのピッチベンドは±2半音で平滑化し、リズムマシンの打音はマッピングの音程を使います。大きく上に移調する場合は原音を鍵盤範囲ごとに用意すると、線形補間による折り返しを抑えられます。

`note` sets the sample's root pitch. The optional inclusive `key_min` and `key_max` map it across a range. With both omitted, only `note` plays. Attack, decay, and release range from 0 to 10 seconds and default to 1 ms, 0 ms, and 5 ms. The sustain level ranges from 0 to 1 relative to the velocity-scaled peak and defaults to 1. Note Off releases from the current level, even during attack or decay. The CC64 pedal can defer release. Live pitch bend is smoothed over a ±2-semitone range. Sequenced hits use their mapped pitch. Use recordings with nearby root notes to reduce aliasing on large upward transpositions with linear interpolation.

`note` 指定采样的根音。`key_min` 与 `key_max` 指定包含两端的键位范围，省略时仅触发 `note`。起音、衰减与释放可设为 0 至 10 秒，默认分别为 1 ms、0 ms 和 5 ms。持续电平为力度峰值的 0 至 1 倍，默认为 1。即使在起音或衰减期间收到 Note Off，也会从当时的电平进入释放。CC64 踏板可延后释放。实时弯音在 ±2 个半音内平滑变化，鼓机触发使用映射音高。大幅向上移调时，使用根音较近的录音可减轻线性插值导致的混叠。

[JUCE SamplerSound](https://docs.juce.com/master/classjuce_1_1SamplerSound.html) · [JUCE ADSR](https://docs.juce.com/master/classjuce_1_1ADSR.html)

Rust API · `sampler::AdsrZone` / `Bank::with_adsr_mappings`

## 帯域制限補間 / Band-limited interpolation / 带限插值

```json
{
  "interpolation": "windowed_sinc",
  "zones": [{"note": 60, "key_min": 54, "key_max": 72, "wav": "tone.wav"}]
}
```

トップレベルの `interpolation` を `windowed_sinc` にすると、上方移調や出力レートの違いで間引きが発生し得るボイスに、24タップの窓付き sinc 補間を使います。係数は起動時に準備し、カットオフは発音ごとに最大ベンドを見込んで選びます。省略時の `linear` は従来と同じ処理です。帯域制限を有効にしたボイスでは CPU 負荷が増え、ベンドが中央でも高域を抑える場合があります。大幅な移調では基準音に近いサンプルも併用してください。

Set the bank's `interpolation` to `windowed_sinc` for 24-tap filtering on voices that may downsample due to transposition or the output rate. Coefficients are prepared at startup. Each voice chooses a fixed cutoff that accounts for its bend range. The default is `linear`. Filtering increases CPU use on affected voices and can attenuate highs even with the wheel centered. Use nearby root samples for large transpositions.

在采样库顶层将 `interpolation` 设为 `windowed_sinc`，对可能因移调或输出采样率而降采样的声部启用 24 抽头窗函数 sinc 插值。系数在启动时生成，每个声部按最大弯音选择固定截止频率。默认值为 `linear`。滤波会增加相应声部的 CPU 开销，弯音归中时也可能衰减高频。大幅移调时宜配合根音相近的采样。

[JUCE Interpolators](https://docs.juce.com/master/classjuce_1_1Interpolators.html)
