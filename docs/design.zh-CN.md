# Raspberry Pi 合成器设计

[日本語](architecture-review.md#日本語) · [English](design.en.md) · 简体中文 · [Docker 测试指南](docker-testing.md)

这是一台可离线运行的 Pi 5 复音合成器与多轨音序器，使用 USB MIDI 输入，通过 USB 音频接口输出立体声。

## 硬件与操作系统

使用 microSD 安装 64 位 Raspberry Pi OS Lite，使用支持 5 V 档位供电 5 A 的官方 27 W USB-C PD 电源，并安装 Raspberry Pi Active Cooler。键盘和音频设备应符合相应的 USB 类规范。确认音频设备支持所选的立体声采样率。默认 48 kHz，最高可选 384 kHz。将线路输出连接到功放或有源音箱。Pi 5 机身没有 3.5 mm 模拟音频接口。接齐 USB 外设后检查欠压、温度和过热降频。 [Raspberry Pi 5 硬件文档](https://www.raspberrypi.com/documentation/computers/raspberry-pi.html) · [Raspberry Pi 5 发布公告](https://www.raspberrypi.com/news/introducing-raspberry-pi-5/) · [Raspberry Pi OS](https://www.raspberrypi.com/software/operating-systems/)

## MIDI 与音频引擎

```text
ALSA Sequencer / UMP → 带时间戳的 MIDI 队列 → 各路由音源与效果器 → ALSA PCM
内部时钟或 MIDI Clock → 歌曲轨道 → 渲染器
效果图加载线程 → 已准备的效果图 → 渲染器
```

- 输入线程用单调时钟为 MIDI 事件加上时间戳。渲染器确定它们在音频块内的位置，迟到事件在下一可用采样帧处理。
- 基础合成器的 8 个发音单元各自具有振荡器、低通滤波器和振幅 ADSR 包络，支持正弦波和带限锯齿波。混合后应用输出增益与峰值限制。发音单元用尽时，优先复用最早进入释放阶段的单元，其次复用正在发声且起音最早的单元。
- MIDI 1.0 中力度为 0 的 Note On 按 Note Off 处理；MIDI 2.0 中力度为 0 的 Note On 仍表示起音。同音重复触发时按起音顺序配对。复用发音单元后仍保留事件标识，防止旧 Note Off 停止新音符。输入断开时释放该输入对应的发音单元。
- 预分配发音单元和缓冲区，音频渲染期间避免动态分配、锁、磁盘访问和日志记录。对连续参数进行平滑处理。队列溢出时通知音频线程清理积压事件，并短暂淡出全部发音单元。
- 使用带版本号的 JSON 保存波形、滤波器、ADSR 和输出电平。验证参数范围，在音频块边界应用整套预设。保存时先写入同目录的临时文件，再替换原文件。
- 记录 PCM 欠载次数，并用 `snd_pcm_recover()` 处理可恢复的错误。USB 音频设备断开后重新查找指定设备，恢复播放时从静音开始。 [ALSA PCM 参考](https://alsa.alsa-project.org/alsa-doc/alsa-lib/pcm.html) · [ALSA Sequencer 参考](https://www.alsa-project.org/alsa-doc/alsa-lib/seq.html)

## 实机验证

1. 用 `aplay -l` 与 `aconnect -l` 确认设备。初始设置为 48 kHz 立体声、每周期 128 帧、缓冲区 3 个周期。记录 ALSA 实际接受的配置。128 帧的处理周期约为 2.67 ms，演奏的端到端延迟需单独测量。
2. 保持 8 音同时发声并持续发送 MIDI CC，运行 30 分钟，目标为零次 xrun。如果运行不稳定，将周期调整为 256 帧后复测，比较延迟和稳定性。
3. 用测试装置同时发出 MIDI 和触发信号，在同一仪器上记录触发信号及线路输出的起音。用短起音预设测量 100 次，记录延迟中位数和 p95。初始目标为 p95 ≤ 20 ms。
4. 检查同音连击、第 9 个音符的发音分配、USB MIDI 与音频设备重连，以及损坏预设的处理。记录 Pi 型号、操作系统、音频设备、实际 PCM 配置、供电与散热配置、温度、欠压与过热降频情况以及 xrun 次数。

## 路线图

[实现顺序与验收条件](roadmap.md#简体中文) · [架构评审与开发方向](architecture-review.md#简体中文)
