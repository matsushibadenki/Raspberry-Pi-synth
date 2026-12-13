# Raspberry Pi Synthesizer

![Raspberry Pi 5 hardware setup with a USB MIDI keyboard, USB audio interface, and speakers](docs/images/raspberry-pi-5-hardware.png)

*Hardware setup illustration (generated image)*

![System overview. A USB MIDI keyboard drives the Rust audio engine and USB audio output. A remote computer can view status and parameters through an SSH tunnel.](docs/images/system-block-diagram.png)

[English design](docs/design.en.md) · [简体中文设计](docs/design.zh-CN.md) · [Docker testing](docs/docker-testing.md)

An offline polyphonic synthesizer for Raspberry Pi 5. Play it from a USB MIDI keyboard and send stereo audio to a USB DAC or audio interface.

## Hardware and OS

| Component | Reference setup |
| --- | --- |
| Board and OS | Raspberry Pi 5, microSD, and 64-bit Raspberry Pi OS Lite |
| Power | Official Raspberry Pi 27 W USB-C PD power supply, with 5 A available at 5 V |
| Cooling | Raspberry Pi Active Cooler. Check undervoltage, temperature, and thermal throttling with USB devices connected. |
| MIDI input | USB MIDI class-compliant keyboard or controller |
| Audio output | USB Audio class-compliant DAC or interface. Connect the line output to an amplifier or powered speakers. The default is 48 kHz, with rates up to 384 kHz available on compatible DACs. [PCM configuration and verification](docs/docker-testing.md#384-khz-pcm) |

Raspberry Pi 5 uses an external USB audio device for stereo output in this setup. The board has no 3.5 mm analog audio jack.

[Raspberry Pi 5 hardware specifications](https://www.raspberrypi.com/documentation/computers/raspberry-pi.html) · [Raspberry Pi 5 announcement](https://www.raspberrypi.com/news/introducing-raspberry-pi-5/) · [Raspberry Pi OS](https://www.raspberrypi.com/software/operating-systems/)

## Software architecture

```text
USB MIDI → ALSA Sequencer or UMP → Bounded event queue → Rust engine and effects → ALSA PCM → USB audio
```

- MIDI events carry monotonic timestamps so the renderer can apply them at the appropriate frame within an audio block. Late events apply at the next available frame.
- The default engine mixes eight voices, each with an oscillator, low-pass filter, and amplitude ADSR. It supports sine and band-limited saw waves and applies output gain and peak limiting. When all voices are in use, it reuses the oldest releasing voice, or the oldest sounding voice if none is releasing.
- Note Off and zero-velocity MIDI 1.0 Note On use the same release path. The synth tracks repeated strikes in order so a late Note Off cannot terminate a newer note on a reused voice. Input disconnection releases the affected voices.
- Voices and audio buffers are prepared in advance. Rendering avoids allocation, locks, disk I/O, and logging. Continuous parameter changes are smoothed. On queue overflow, the audio side drains stale events and releases voices with a short fade.
- Presets use versioned JSON for oscillator, filter, ADSR, and output settings. The loader validates value ranges before publishing updates. Saving writes a temporary file in the same directory and then replaces the destination.
- The PCM backend counts underruns and uses `snd_pcm_recover()` for recoverable errors. After an audio-device disconnection, it retries the configured device and restarts playback from silence.

[ALSA PCM reference](https://alsa.alsa-project.org/alsa-doc/alsa-lib/pcm.html) · [ALSA Sequencer reference](https://www.alsa-project.org/alsa-doc/alsa-lib/seq.html)

Sequence up to eight tracks, record MIDI loops, and assign a mix scene to each song section. You can also queue a scene for the next pattern boundary using the internal clock or MIDI Clock. [Groovebox controls and song format](docs/groovebox.md)

## Instruments and effects

Assign a piano and sampler to separate channels with `--live-route 0:1 piano --live-route 0:2 sampler samples/bank.json`. Each route has its own voices, controllers and program selection. [Live MIDI route examples](docs/instruments.md#live-midi-routes)

Use `--mpe-lower 8` (manager on channel 1) or `--mpe-upper 8` (manager on channel 16) for per-note pitch, brightness and pressure on the basic or analog synth. Combine the flags to play two independent zones. Start either zone at 0 for controller-led setup, use RPN 6 to set its size and RPN 0 to set its bend ranges. [MPE setup and dual-zone example](docs/instruments.md#mpe-upper-zone)

Groovebox loops quantize note starts by default. Set `"recording_timing": "as_played"` in the song JSON to keep played onsets and repeated strikes within a step. Both modes preserve gate durations to 1/256 of a step for ordinary MIDI and MPE. They record per-note MPE bend, timbre and pressure from the first live route at 1/256-step resolution. Basic and analog tracks replay these gestures in sync with the internal clock or incoming MIDI Clock. [Loop recording and JSON example](docs/groovebox.md#mpe-loop-expression)

The eight-voice sampler supports 384 kHz stereo PCM32, round-robin layers, streamed WAVs and granular playback. [Sampler setup and WAV formats](docs/sampler.md)

Use `denoise` to suppress background noise in mono or stereo recordings at the original sample rate up to 384 kHz. [Noise suppression and Rust API](docs/noise-suppression.md)

Use `vocode` to apply the spectral envelope of a voice WAV to a carrier WAV at up to 384 kHz. [Vophex vocoder and settings](docs/vocoder.md)

Select piano, spectral synthesis, bowed strings, analog synth, winds, or orchestral percussion with `--instrument`. Use `--effects-graph` to load a Synth patch graph and reconfigure it during playback. [Instrument options and MIDI CC](docs/instruments.md) · [Effects graphs and live reload](docs/effects-graph.md)

Use an ALSA MIDI bridge or immediate OSC messages to drive the synth, map a sensor to CC, send MIDI notes to a calibrated CV/Gate DAC, or assign routes to separate stereo outputs. [Performance I/O and examples](docs/performance-io.md)

## Song export

```sh
synth --export-song song.json mix.wav --sample-rate 384000 --repeats 2
```

The Linux binary writes stereo PCM32 without opening a MIDI or PCM device. Use `--effects-graph effects.json` to include a patch graph. [Recording and export controls](docs/groovebox.md)

Compare physical-model articulations using the hardware-independent `instrument-lab` CLI. It renders dry WAVs from timed MIDI events and measures pitch, attack and partial decay. [Instrument comparison guide](docs/instrument-lab.md)

## Raspberry Pi validation

Use the Pi comparison script for eight-note runs at 48 and 384 kHz. Pass `--sample-bank` to use a sampler bank and optionally `--effects-graph` to include effects. The CSV records MIDI loss counters, peak block render time and the negotiated PCM period alongside xruns, CPU and temperature. [Benchmark and metric definitions](docs/docker-testing.md#pi-5-benchmark)

1. List devices with `aplay -l` and `aconnect -l` or use `--list-devices`. Start with 48 kHz stereo, a 128-frame period, and a three-period buffer. Record the values ALSA accepts. A 128-frame period takes about 2.67 ms at 48 kHz. Measure end-to-end latency separately.
2. Run eight sustained notes with continuous CC for 30 minutes. The initial target is zero xruns. If playback is unstable, repeat with a 256-frame period and compare latency and stability.
3. Use a fixture that emits a trigger alongside each MIDI note. Record the trigger and line-output onset on the same instrument. Measure 100 notes with a short-attack patch and record the median and p95. The initial p95 target is 20 ms or less.
4. Check repeated notes, ninth-note voice reuse, MIDI and audio hotplug, and malformed presets. Record the Pi model, OS, audio device, actual PCM settings, power and cooling setup, temperature, undervoltage, thermal throttling, and xrun count.

## Roadmap

[Architecture review and priorities](docs/architecture-review.md#english) · [Implementation stages and completion criteria](docs/roadmap.md#english)
