# Raspberry Pi synthesizer design

[日本語](architecture-review.md#日本語) · English · [简体中文](design.zh-CN.md) · [Docker testing guide](docker-testing.md)

An offline polyphonic instrument and groovebox for Raspberry Pi 5. USB MIDI drives the sound engines and a USB audio interface provides stereo output.

## Hardware and operating system

Use Raspberry Pi OS Lite (64-bit) on microSD with the official 27 W USB-C PD power supply, capable of supplying 5 A at the 5 V profile. Fit a Raspberry Pi Active Cooler. Use class-compliant USB MIDI and USB Audio devices. Use a DAC that supports the selected stereo rate. The default is 48 kHz and the highest selectable rate is 384 kHz. Connect the DAC line outputs to an amplifier or powered speakers. The Pi 5 has no onboard 3.5 mm analog audio jack. Check for undervoltage, high temperatures, and thermal throttling with all USB devices connected. [Raspberry Pi 5 hardware documentation](https://www.raspberrypi.com/documentation/computers/raspberry-pi.html) · [Raspberry Pi 5 announcement](https://www.raspberrypi.com/news/introducing-raspberry-pi-5/) · [Raspberry Pi OS](https://www.raspberrypi.com/software/operating-systems/)

## MIDI and audio engine

```text
ALSA Sequencer / UMP → timestamped MIDI queue → routed instruments and effects → ALSA PCM
Internal clock / MIDI Clock → song tracks → renderer
Graph loader → prepared graphs → renderer
```

- Input workers timestamp MIDI with a monotonic clock. The renderer schedules events within each block and applies late events at the next available frame.
- The basic synth has eight voices with oscillators, low-pass filters and amplitude ADSRs. It supports sine and band-limited sawtooth. Sum the voices, apply output gain, and limit peaks. When all voices are busy, reuse the oldest releasing voice first, then the oldest sounding voice.
- Treat a MIDI 1.0 velocity-zero Note On as Note Off. A MIDI 2.0 Note On retains its note-on semantics at zero velocity. Pair repeated notes in onset order and retain their identity after voice stealing so an old Note Off cannot silence a new note. Release voices belonging to a disconnected input.
- Preallocate voices and buffers. Keep allocations, locks, disk I/O, and logging out of rendering. Smooth continuous parameter changes. If the queue overflows, signal the audio thread to clear queued events and fade out all voices briefly.
- Store waveform, filter, ADSR, and output level in versioned JSON. Validate ranges and apply the preset at a block boundary. Save via a temporary file in the same directory and replace the previous file after writing.
- Count PCM underruns and recover eligible errors with `snd_pcm_recover()`. Reopen the configured output after a USB disconnect and restart playback from silence. [ALSA PCM reference](https://alsa.alsa-project.org/alsa-doc/alsa-lib/pcm.html) · [ALSA Sequencer reference](https://www.alsa-project.org/alsa-doc/alsa-lib/seq.html)

## Hardware validation

1. List devices with `aplay -l` and `aconnect -l`. Start at 48 kHz stereo with a 128-frame period and a three-period buffer. Record the values accepted by ALSA. A 128-frame period takes about 2.67 ms at 48 kHz. Measure end-to-end latency separately.
2. Run eight sustained voices and continuous MIDI CC for 30 minutes. Target zero xruns. If unstable, retest with a 256-frame period and compare latency and stability.
3. Use a test device that emits MIDI and a trigger together. Capture the trigger and line output on the same instrument. Use a short-attack patch, collect 100 samples, and report median and p95 latency. The initial target is p95 ≤ 20 ms.
4. Check repeated notes, ninth-note voice stealing, USB MIDI and audio reconnection, and malformed presets. Record the Pi model, OS, audio device, effective PCM settings, power and cooling setup, temperature, undervoltage and thermal throttling events, and xrun count.

## Roadmap

[Implementation order and acceptance criteria](roadmap.md#english) · [Architecture review and priorities](architecture-review.md#english)
