# Pi 5 物理パネル / Pi 5 front panel / Pi 5 实体面板

```sh
synth 20:0 hw:CARD=DAC,DEV=0 --instrument analog \
  --program-bank presets --panel-gpio /dev/gpiochip0 --panel-oled /dev/i2c-1
```

| BCM / RP1 offset | Header pin | 操作 / Control / 操作 |
| --- | --- | --- |
| 17, 27 | 11, 13 | エンコーダ A、B / Encoder A, B / 编码器 A、B |
| 22 | 15 | 編集対象を切り替え / Select parameter / 切换参数 |
| 23 | 16 | 前のプリセット / Previous preset / 上一个预设 |
| 24 | 18 | 次のプリセット / Next preset / 下一个预设 |
| 25 | 22 | 波形を切り替え / Toggle waveform / 切换波形 |
| 2, 3 | 3, 5 | OLED SDA、SCL / OLED SDA, SCL / OLED SDA、SCL |

### 日本語

RP1 のヘッダー用 GPIO チップは OS によって番号が異なるため、`gpioinfo` で確認してから `--panel-gpio` に指定します。エンコーダとボタンは GND に落とす接点を使い、入力側の内部プルアップを有効にします。OLED は SSD1306 128×64、I²C アドレス `0x3c` を想定します。I²C を有効にし、3.3 V ロジックのモジュールを接続します。OLED を使わない場合は `--panel-oled` を省略できます。

`basic` と `analog` の先頭ルートを操作します。編集対象はカットオフ、アタック、ディケイの順に切り替わります。プリセットのボタンは現在のバンク内を巡回し、登録済みプログラムだけを選択します。OLED はファイルプリセット名またはバンク・番号、選択中の値、システム全体の CPU 使用率、xrun 数を表示します。プリセット名は英数字と一部記号を表示できます。

### English

Use `gpioinfo` to identify the RP1 header GPIO chip. Its number can vary by OS image. Wire encoder and buttons as contacts to ground with internal pull-ups. The optional display is a 128×64 SSD1306 at I²C address `0x3c`. Enable I²C and use a module with 3.3 V logic. Omit `--panel-oled` for a controls-only setup.

The panel controls the first route of `basic` or `analog`. The parameter button cycles cutoff, attack, and decay. The preset buttons cycle through populated slots in the current bank. The OLED displays the file preset name or bank/program number, selected value, system-wide CPU utilization, and xrun count. Preset names support ASCII letters, digits, and some punctuation.

### 简体中文

使用 `gpioinfo` 确认 RP1 排针 GPIO 芯片，编号随系统镜像而变化。编码器与按钮使用对地触点，输入启用内部上拉。可选屏幕为 I²C 地址 `0x3c` 的 128×64 SSD1306。请启用 I²C 并使用 3.3 V 逻辑模块。省略 `--panel-oled` 可仅使用实体控件。

面板控制 `basic` 或 `analog` 的第一条路由。参数按钮依次选择截止频率、起音和衰减。预设按钮在当前音色库的已有槽位间循环。屏幕显示文件预设名或库／程序编号、当前参数、整机 CPU 使用率和 xrun 数。预设名支持 ASCII 字母、数字和部分标点。

[Raspberry Pi hardware documentation](https://www.raspberrypi.com/documentation/computers/raspberry-pi.html)
