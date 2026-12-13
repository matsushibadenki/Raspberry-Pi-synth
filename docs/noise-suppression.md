# ノイズ抑制 / Noise suppression / 降噪

```sh
cargo run --release --locked --bin denoise -- noisy.wav clean.wav --reduction-db 18
cargo run --release --locked --bin denoise -- recorded.wav clean.wav --profile-ms 250 --reduction-db 24
```

**日本語**　8〜384 kHzのモノラル／ステレオWAVを処理し、入力のサンプルレート、チャンネル数、サンプル形式、フレーム数で保存します。入力はPCM8／16／24／32とFloat32に対応します。`--reduction-db` は帯域ごとの最大減衰で、範囲は0〜36 dB、既定は18 dBです。`--profile-ms` は先頭の指定時間を背景音だけの区間として学習し、そのプロファイルでファイル全体を処理します。冒頭から目的音が入っている場合は省略し、適応推定を使用します。出力ファイル名には新しいパスを指定します。

**English**　Process mono or stereo WAV at 8–384 kHz. Output preserves the input sample rate, channel count, sample format, and frame count. Supported formats are PCM8/16/24/32 and Float32. `--reduction-db` sets the maximum attenuation in each frequency band from 0 to 36 dB and defaults to 18 dB. `--profile-ms` learns from a noise-only prefix, then processes the entire file using that profile. Omit it for adaptive estimation when the recording starts with material you want to keep. Use a new output path.

**简体中文**　支持 8–384 kHz 的单声道或立体声 WAV，输出保留原采样率、声道数、采样格式和帧数。支持 PCM8/16/24/32 与 Float32。`--reduction-db` 指定各频带最大衰减，范围为 0–36 dB，默认 18 dB。`--profile-ms` 用开头只有背景噪声的一段学习频谱，再处理整个文件。录音开头已有需要保留的声音时，可省略该选项来使用自适应估计。输出请使用新的路径。

## Rust API

- `effects::NoiseSuppressor::new(rate, max_reduction_db)` prepares all buffers.
- `process` accepts Float32 stereo frames and `process_f64` accepts Float64 stereo frames. Duplicate the input channel for mono. Both methods accept arbitrary block sizes.
- `latency_frames()` reports the streaming delay. Append that many zero frames to drain the stream. The WAV command compensates for the delay automatically.
- Use `begin_calibration`, feed at least one complete analysis window of background noise, then call `finish_calibration`. `reset` clears the profile as well as the audio history.

**日本語**　Vorbis窓と50%オーバーラップで、全帯域を入力レートのまま処理します。左右に同じ周波数別ゲインを適用します。48／384 kHzでのストリーミング遅延は約21.3 msです。処理中のメモリ確保はありません。この方式の対象は定常的な背景ノイズで、複数話者の分離は今後の課題です。録音済みWAVとRustのストリーミングAPIから使用できます。

**English**　The Vorbis window and 50% overlap operate on the full bandwidth at the input rate. Both channels share the same spectral gain. Streaming delay is about 21.3 ms at 48 and 384 kHz. Processing uses preallocated buffers. The suppressor targets steady background noise. Speaker separation is future work. Use it through the WAV tool or the streaming Rust API.

**简体中文**　以输入采样率处理全频带，使用 Vorbis 窗和 50% 重叠。左右声道应用相同的频谱增益。48 和 384 kHz 下的流式延迟约为 21.3 毫秒。处理使用预分配缓冲区。当前面向稳定背景噪声，混合说话人的分离留待后续。可通过 WAV 工具或 Rust 流式 API 使用。

## 参考 / References / 参考资料

The streaming analysis and overlap-add design takes inspiration from Suyash Singh’s `fast-dpdfnet` (`04a2b38`, Apache-2.0), which streams Ceva’s DPDFNet speech-enhancement model. This Rust implementation uses spectral noise estimation and attenuation. [fast-dpdfnet](https://github.com/suyash-singh101/fast-dpdfnet) · [DPDFNet](https://github.com/ceva-ip/DPDFNet)
