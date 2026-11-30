# サンプラー / Sampler / 采样器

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

録音コマンドの引数は ALSA 入力、出力 WAV、サンプルレート、チャンネル数、録音フレーム数です。デバイス名は環境に合わせて変更してください。ALSA から16ビット PCM で録音します。モノ入力は左右に複製し、編集・録音結果は32ビット浮動小数点ステレオ WAV に保存します。編集範囲は元のファイルのフレーム番号で、開始を含み終了を含みません。`--trim-sample` は範囲を残し、`--cut-sample` は範囲を削除します。カット末尾のオプション引数は継ぎ目のクロスフェード長で、その分も出力が短くなります。編集後の波形に合わせて、バンクのループ点を指定してください。

ノート番号で WAV を割り当て、同じノートに重複しないベロシティ範囲を指定できます。WAV はバンク JSON からの相対パスで指定できます。ベロシティ範囲の省略時は 1〜127 です。レイヤー選択は 7 ビット相当で行い、再生ゲインには MIDI 2.0 の16ビットベロシティもそのまま反映します。ループの終点は含みません。Note Off で約5 msかけて消音し、CC64 で消音を保留できます。既存の MIDI 1.0／UMP 入力を使い、最大8音を各ルートで独立して再生します。

WAV は mono／stereo の非圧縮 PCM または32ビット浮動小数点を読み込みます。起動時に検証・デコードし、同じファイルはルート間・ゾーン間で共有します。演奏中は元のサンプルレートから線形補間で再生します。Rust では `sampler::{Bank, Sampler, Clip, Recorder}` が利用でき、ALSA 録音は `hardware::capture::record_clip` で行えます。

### English

The recording arguments are ALSA input, output WAV, sample rate, channel count, and number of frames. Replace the device names with your own. ALSA capture uses 16-bit PCM. Mono input is duplicated. Capture and editing export 32-bit float stereo WAVs. Edit ranges use source frame indices with an inclusive start and exclusive end. Trim keeps the range and cut removes it. An optional cut crossfade blends the join and shortens the output by the overlap. Set loop points against the edited file.

Each MIDI note can map to one or more WAVs using disjoint velocity ranges. Paths can be relative to the bank manifest. Velocity ranges default to 1–127. Layer selection uses a seven-bit equivalent, and playback gain retains full MIDI 2.0 velocity resolution. Loops use an exclusive end. Note Off applies an approximately 5 ms fade, which the CC64 pedal can defer. MIDI 1.0 and UMP routes each have eight independent voices.

The bank decodes mono or stereo uncompressed PCM and 32-bit float WAV at startup. Zones and routes share decoded files. Playback interpolates directly from the source sample rate. The Rust APIs are `sampler::{Bank, Sampler, Clip, Recorder}` and, for ALSA capture, `hardware::capture::record_clip`.

### 简体中文

录音参数依次为 ALSA 输入设备、输出 WAV、采样率、声道数和帧数。请按实际环境替换设备名称。ALSA 使用 16 位 PCM 录音。单声道会复制到左右声道，录音与编辑结果以 32 位浮点立体声 WAV 保存。编辑使用原文件帧索引，包含起点且不含终点。Trim 保留选区，Cut 删除选区。可选的交叉淡化会平滑拼接处，并按重叠帧数缩短文件。请根据编辑后的文件设置循环点。

每个 MIDI 音符可通过互不重叠的力度区间分配多个 WAV。文件路径可相对于采样库清单，力度区间默认是 1 至 127。分层选择使用等效的 7 位力度，播放增益保留 MIDI 2.0 的完整力度精度。循环终点不包含在循环内。Note Off 会触发约 5 ms 的淡出，CC64 可延后淡出。MIDI 1.0 和 UMP 的各路由独立支持八复音。

启动时解码单声道或立体声的非压缩 PCM 与 32 位浮点 WAV，各区间与路由共享已解码文件。播放时根据源采样率进行线性插值。Rust 接口为 `sampler::{Bank, Sampler, Clip, Recorder}`，ALSA 录音接口为 `hardware::capture::record_clip`。
