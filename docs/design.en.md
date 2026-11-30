# Raspberry Pi synthesizer design

[日本語](../README.md) · English · [简体中文](design.zh-CN.md) · [Docker testing guide](docker-testing.md)

The proposed MVP is an offline polyphonic instrument. A USB MIDI keyboard controls a Raspberry Pi 5, and a USB audio device provides stereo output.

## Hardware and operating system

Use Raspberry Pi OS Lite (64-bit) on microSD with the official 27 W USB-C PD power supply, capable of supplying 5 A at the 5 V profile. Fit a Raspberry Pi Active Cooler. Use class-compliant USB MIDI and USB Audio devices. Use a DAC that supports the selected stereo rate. The default is 48 kHz and the highest selectable rate is 384 kHz. Connect the DAC line outputs to an amplifier or powered speakers. The Pi 5 has no onboard 3.5 mm analog audio jack. Check for undervoltage, high temperatures, and thermal throttling with all USB devices connected. [Raspberry Pi 5 hardware documentation](https://www.raspberrypi.com/documentation/computers/raspberry-pi.html) · [Raspberry Pi 5 announcement](https://www.raspberrypi.com/news/introducing-raspberry-pi-5/) · [Raspberry Pi OS](https://www.raspberrypi.com/software/operating-systems/)

## MIDI and audio engine

```text
USB MIDI → ALSA Sequencer → bounded event queue → Rust engine → ALSA PCM → USB audio
Presets and settings ──────→ control thread ────→ same event queue
```

- The control thread receives MIDI and parameter changes. Use a monotonic clock to schedule MIDI events within each audio block and apply late events at the next available frame.
- Give each of eight voices an oscillator, low-pass filter, and amplitude ADSR. Start with sine and band-limited sawtooth. Sum the voices, apply output gain, and limit peaks. When all voices are busy, reuse the oldest releasing voice first, then the oldest sounding voice.
- Treat velocity-zero Note On as Note Off. Pair repeated notes in onset order and retain their identity after voice stealing so an old Note Off cannot silence a new note. Release voices belonging to a disconnected input.
- Preallocate voices and buffers. Keep allocations, locks, disk I/O, and logging out of rendering. Smooth continuous parameter changes. If the queue overflows, signal the audio thread to clear queued events and fade out all voices briefly.
- Store waveform, filter, ADSR, and output level in versioned JSON. Validate ranges and apply the preset at a block boundary. Save via a temporary file in the same directory and replace the previous file after writing.
- Count PCM underruns and recover eligible errors with `snd_pcm_recover()`. Reopen the configured output after a USB disconnect and restart playback from silence. [ALSA PCM reference](https://alsa.alsa-project.org/alsa-doc/alsa-lib/pcm.html) · [ALSA Sequencer reference](https://www.alsa-project.org/alsa-doc/alsa-lib/seq.html)

## Hardware validation

1. List devices with `aplay -l` and `aconnect -l`. Start at 48 kHz stereo with a 128-frame period and a three-period buffer. Record the values accepted by ALSA. A 128-frame period takes about 2.67 ms at 48 kHz. Measure end-to-end latency separately.
2. Run eight sustained voices and continuous MIDI CC for 30 minutes. Target zero xruns. If unstable, retest with a 256-frame period and compare latency and stability.
3. Use a test device that emits MIDI and a trigger together. Capture the trigger and line output on the same instrument. Use a short-attack patch, collect 100 samples, and report median and p95 latency. The initial target is p95 ≤ 20 ms.
4. Check repeated notes, ninth-note voice stealing, USB MIDI and audio reconnection, and malformed presets. Record the Pi model, OS, audio device, effective PCM settings, power and cooling setup, temperature, undervoltage and thermal throttling events, and xrun count.

## Roadmap

[Implementation order and acceptance criteria](roadmap.md#english)
