#!/usr/bin/env python3
"""Compare the synthesizer at 48 and 384 kHz on a Raspberry Pi 5."""

import argparse
import bisect
import contextlib
import csv
import datetime
import http.client
import json
import math
import os
from pathlib import Path
import platform
import re
import select
import shutil
import statistics
import struct
import subprocess
import sys
import time
import wave


RATES = (48_000, 384_000)
FORMATS = {"s16": "S16_LE", "s24": "S24_3LE", "s32": "S32_LE"}
THERMAL_PATH = Path("/sys/class/thermal/thermal_zone0/temp")
TICKS = os.sysconf("SC_CLK_TCK")
MIDI_COUNTERS = ("midi_rejected", "midi_recovery_discards", "midi_pcm_restart_discards", "midi_input_overruns")
METRICS = (
    "elapsed_s", "utc", "xruns_total", "xruns_since_start",
    "synth_cpu_pct_one_core", "system_cpu_pct", "soc_temp_c", "active_voices",
    "snapshot_sequence", "period_frames", "period_us", "render_max_us", *MIDI_COUNTERS,
)
MONITOR_PORT = 8765


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def query_snapshot():
    connection = http.client.HTTPConnection("127.0.0.1", MONITOR_PORT, timeout=1.0)
    try:
        connection.request("GET", "/api/v1/snapshot")
        response = connection.getresponse()
        body = response.read()
        if response.status != 200:
            raise RuntimeError(f"monitor HTTP {response.status}: {body.decode(errors='replace')}")
        return json.loads(body)
    finally:
        connection.close()


def check_running(process, name):
    if process.poll() is not None:
        raise RuntimeError(f"{name} exited with status {process.returncode}; check its log")


def wait_until_ready(process, rate, encoding, timeout=15):
    deadline = time.monotonic() + timeout
    error = "MIDI or PCM is disconnected"
    while time.monotonic() < deadline:
        check_running(process, "synth")
        try:
            snapshot = query_snapshot()
        except (OSError, http.client.HTTPException, RuntimeError) as exc:
            error = str(exc)
        else:
            status = snapshot["status"]
            if not all(key in status for key in (*MIDI_COUNTERS, "render_max_us")):
                raise RuntimeError("monitor lacks playback diagnostics; rebuild the synth binary")
            if status["midi_connected"] and status["pcm_connected"]:
                if status["sample_rate_hz"] != rate or status["pcm_format"] != FORMATS[encoding]:
                    raise RuntimeError(f"unexpected ALSA configuration: {status}")
                return snapshot
        time.sleep(0.2)
    raise RuntimeError(f"synth readiness timed out: {error}")


def read_helper_line(process, timeout=10):
    if not select.select([process.stdout], [], [], timeout)[0]:
        raise RuntimeError("MIDI helper did not respond in time")
    line = process.stdout.readline().decode().strip()
    if not line:
        raise RuntimeError("MIDI helper stopped; check midi.log")
    return line


@contextlib.contextmanager
def running(command, **kwargs):
    process = subprocess.Popen(command, **kwargs)
    try:
        yield process
    finally:
        if process.poll() is None:
            process.terminate()
            try:
                process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
        for stream in (process.stdin, process.stdout, process.stderr):
            if stream is not None:
                stream.close()


def counters(pid):
    # The comm field can contain spaces and parentheses.
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    ticks = int(fields[11]) + int(fields[12])
    cpu = [int(n) for n in Path("/proc/stat").read_text().splitlines()[0].split()[1:9]]
    return time.monotonic(), ticks, sum(cpu), cpu[3] + cpu[4]


def sample_cpu(before, after):
    elapsed = after[0] - before[0]
    system = after[2] - before[2]
    return (
        100.0 * (after[1] - before[1]) / TICKS / elapsed,
        100.0 * (system - (after[3] - before[3])) / system if system else None,
    )


def temperature():
    return int(THERMAL_PATH.read_text().strip()) / 1000


def throttled():
    if not shutil.which("vcgencmd"):
        return None
    result = subprocess.run(["vcgencmd", "get_throttled"], capture_output=True, text=True, timeout=2)
    return result.stdout.strip() if result.returncode == 0 else None


def command_for(args, midi, rate, preset=None):
    command = [
        str(args.synth), midi, args.playback_device,
        "--sample-rate", str(rate), "--pcm-format", args.pcm_format, "--monitor",
    ]
    period = args.period_48 if rate == 48_000 else args.period_384
    if period is not None:
        command += ["--period-frames", str(period)]
    if args.sample_bank is not None:
        command += ["--instrument", "sampler", "--sample-bank", str(args.sample_bank)]
    if args.effects_graph is not None:
        command += ["--effects-graph", str(args.effects_graph)]
    if preset is not None:
        command += ["--preset", str(preset)]
    return command


def check_snapshot(snapshot, instance, args, rate):
    status = snapshot["status"]
    if snapshot["instance_id"] != instance:
        raise RuntimeError("the monitor instance changed during the run")
    if not status["pcm_connected"] or not status["midi_connected"]:
        raise RuntimeError(f"device disconnected during the run: {status}")
    if status["sample_rate_hz"] != rate or status["pcm_format"] != FORMATS[args.pcm_format]:
        raise RuntimeError(f"ALSA configuration changed during the run: {status}")
    return status


def sample_load(args, rate, synth, midi, initial, metrics_file):
    baseline = initial["status"]["xruns"]
    before = counters(synth.pid)
    begin = time.monotonic()
    midi.stdin.write(b"start\n")
    if read_helper_line(midi) != "loaded":
        raise RuntimeError("MIDI helper did not start the eight-note chord")
    end = begin + args.seconds
    csv_writer = csv.DictWriter(metrics_file, fieldnames=METRICS)
    csv_writer.writeheader()
    cpu_values, system_values, temperatures = [], [], []
    voice_mismatches = 0
    observed_peak = None

    def record(snapshot, during_load):
        nonlocal before, observed_peak
        status = snapshot["status"]
        elapsed = time.monotonic() - begin
        peak = status["render_max_us"]
        if peak is not None:
            observed_peak = peak if observed_peak is None else max(observed_peak, peak)
        row = {
            "elapsed_s": round(elapsed, 3),
            "utc": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
            "xruns_total": status["xruns"],
            "xruns_since_start": status["xruns"] - baseline,
            "active_voices": status["active_voices"],
            "snapshot_sequence": snapshot["sequence"],
            "period_frames": status["period_frames"],
            "period_us": round(status["period_frames"] * 1_000_000 / rate, 3),
            "render_max_us": peak,
            **{key: status[key] for key in MIDI_COUNTERS},
        }
        if during_load:
            after = counters(synth.pid)
            cpu, system_cpu = sample_cpu(before, after)
            temp = temperature()
            row.update(
                synth_cpu_pct_one_core=round(cpu, 2),
                system_cpu_pct=round(system_cpu, 2) if system_cpu is not None else None,
                soc_temp_c=temp,
            )
            cpu_values.append(cpu)
            if system_cpu is not None:
                system_values.append(system_cpu)
            temperatures.append(temp)
            before = after
        csv_writer.writerow(row)
        metrics_file.flush()
        return elapsed

    deadline = begin + args.interval
    while deadline < end:
        time.sleep(max(0.0, deadline - time.monotonic()))
        check_running(synth, "synth")
        if midi.poll() is not None:
            break
        snapshot = query_snapshot()
        status = check_snapshot(snapshot, initial["instance_id"], args, rate)
        elapsed = record(snapshot, during_load=True)
        if 2 <= elapsed < args.seconds - 1 and status["active_voices"] != 8:
            voice_mismatches += 1
        deadline = max(deadline + args.interval, before[0] + 0.001)

    done = read_helper_line(midi, max(10.0, end - time.monotonic() + 5.0))
    if not re.fullmatch(r"done [1-9][0-9]*", done) or midi.wait(timeout=3) != 0:
        raise RuntimeError(f"MIDI helper did not finish successfully: {done}")
    if time.monotonic() - begin < args.seconds - 0.1:
        raise RuntimeError("MIDI helper exited before the load interval completed")
    # Include the last Note Offs even if a monitor publication was skipped.
    stopped = time.monotonic()
    while True:
        check_running(synth, "synth")
        request_start = time.monotonic()
        final = query_snapshot()
        if request_start - (final["age_ms"] + 1) / 1000 >= stopped:
            break
        if request_start - stopped >= 4:
            raise RuntimeError("monitor did not publish after the load interval")
        time.sleep(0.2)
    state = final["status"]
    if (final["instance_id"] != initial["instance_id"] or not state["pcm_connected"]
            or state["sample_rate_hz"] != rate or state["pcm_format"] != FORMATS[args.pcm_format]
            or final["sequence"] <= initial["sequence"] or state["xruns"] < baseline):
        raise RuntimeError(f"invalid final PCM snapshot: {final}")
    record(final, during_load=False)
    cc_messages = int(done.split()[1])
    return {
        "load_seconds": args.seconds,
        "cc_messages": cc_messages,
        "cc_hz_requested": args.cc_hz,
        "cc_hz_actual": round(cc_messages / args.seconds, 3),
        "metrics_samples": len(cpu_values),
        "xruns": state["xruns"] - baseline,
        "observed_render_max_us": observed_peak,
        "voice_mismatch_samples": voice_mismatches,
        **{key: state[key] - initial["status"][key] for key in MIDI_COUNTERS},
        "xruns_start": baseline,
        "xruns_end": state["xruns"],
        "synth_cpu_mean_pct_one_core": statistics.fmean(cpu_values) if cpu_values else None,
        "synth_cpu_max_pct_one_core": max(cpu_values, default=None),
        "system_cpu_mean_pct": statistics.fmean(system_values) if system_values else None,
        "temperature_max_c": max(temperatures, default=None),
        "temperature_end_c": temperature(),
    }


def run_load(args, rate, directory, preset):
    with (directory / "midi.log").open("wb") as midi_log, (directory / "synth.log").open("wb") as synth_log:
        midi_command = [str(args.midi_helper), str(args.seconds), str(args.cc_hz)]
        with running(midi_command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                     stderr=midi_log, bufsize=0) as midi:
            source = read_helper_line(midi)
            if not re.fullmatch(r"[0-9]+:[0-9]+", source):
                raise RuntimeError(f"unexpected MIDI source: {source}")
            command = command_for(args, source, rate, preset)
            with running(command, stdout=synth_log, stderr=subprocess.STDOUT) as synth:
                initial = wait_until_ready(synth, rate, args.pcm_format, timeout=120 if args.sample_bank else 15)
                state = initial["status"]
                temp_start, throttled_start = temperature(), throttled()
                with (directory / "metrics.csv").open("w", newline="", encoding="utf-8") as output:
                    result = sample_load(args, rate, synth, midi, initial, output)
                return {
                    "sample_rate_hz": rate, "pcm_format": state["pcm_format"],
                    "period_frames": state["period_frames"], "command": command,
                    "temperature_start_c": temp_start, "throttled_start": throttled_start,
                    "throttled_end": throttled(), **result,
                }


def latency_analysis(args, input_file, csv_file):
    with wave.open(str(input_file), "rb") as capture:
        if capture.getnchannels() != 2 or capture.getsampwidth() != 2:
            raise ValueError("latency WAV must be signed 16-bit PCM with two channels")
        rate = capture.getframerate()
        frames = capture.readframes(capture.getnframes())

    trigger_min = args.trigger_threshold * 32768
    audio_min = args.audio_threshold * 32768
    window = round(args.max_latency_ms * rate / 1000)
    triggers, onsets = [], []
    last_trigger = last_audio = False
    last_loud_frame = -rate
    quiet_frames = round(rate * 0.010)
    min_trigger_spacing = round(rate * 0.10)
    for frame, (reference, output) in enumerate(struct.iter_unpack("<hh", frames)):
        trigger = abs(reference) >= trigger_min
        audio = abs(output) >= audio_min
        if trigger and not last_trigger and (not triggers or frame - triggers[-1][0] >= min_trigger_spacing):
            triggers.append((frame, frame - last_loud_frame >= quiet_frames))
        if audio and not last_audio:
            onsets.append(frame)
        if audio:
            last_loud_frame = frame
        last_trigger, last_audio = trigger, audio

    delays = []
    with csv_file.open("w", newline="", encoding="utf-8") as output:
        writer = csv.writer(output)
        writer.writerow(("event", "trigger_frame", "audio_frame", "latency_ms"))
        for index, (frame, quiet) in enumerate(triggers):
            position = bisect.bisect_left(onsets, frame)
            limit = min(frame + window, triggers[index + 1][0] - 1) if index + 1 < len(triggers) else frame + window
            onset = onsets[position] if quiet and position < len(onsets) and onsets[position] <= limit else None
            delay = 1000.0 * (onset - frame) / rate if onset is not None else None
            writer.writerow((index + 1, frame, onset, delay))
            if delay is not None:
                delays.append(delay)
    delays.sort()
    return {
        "capture_rate_hz": rate, "trigger_threshold": args.trigger_threshold,
        "audio_threshold": args.audio_threshold, "max_latency_ms": args.max_latency_ms,
        "triggers": len(triggers), "matched": len(delays), "expected": args.latency_count,
        "median_ms": statistics.median(delays) if delays else None,
        "p95_ms": delays[math.ceil(0.95 * len(delays)) - 1] if delays else None,
        "complete": len(delays) == len(triggers) == args.latency_count,
    }


def capture_latency(args, rate, directory):
    wav = directory / "latency.wav"
    command = command_for(args, args.latency_midi, rate)
    with (directory / "latency-synth.log").open("wb") as synth_log, (directory / "capture.log").open("wb") as capture_log:
        with running(command, stdout=synth_log, stderr=subprocess.STDOUT) as synth:
            initial = wait_until_ready(synth, rate, args.pcm_format, timeout=120 if args.sample_bank else 15)
            print(f"{rate} Hz: arm the MIDI/trigger fixture, then press Enter.", flush=True)
            input()
            recorder = [
                "arecord", "-q", "--fatal-errors", "-D", args.capture_device,
                "-t", "wav", "-f", "S16_LE", "-r", "48000", "-c", "2",
                "-d", str(args.capture_seconds), str(wav),
            ]
            with running(recorder, stdout=capture_log, stderr=subprocess.STDOUT) as capture:
                time.sleep(0.5)
                check_running(capture, "arecord")
                print(f"{rate} Hz: recording. Start {args.latency_count} MIDI/trigger pulses now.", flush=True)
                if capture.wait(timeout=args.capture_seconds + 10) != 0:
                    raise RuntimeError("arecord failed; see capture.log")
            check_running(synth, "synth")
            time.sleep(1.1)
            final = check_snapshot(query_snapshot(), initial["instance_id"], args, rate)
    result = latency_analysis(args, wav, directory / "latency.csv")
    result["playback_xruns"] = final["xruns"] - initial["status"]["xruns"]
    return result


def execute(args):
    model = Path("/proc/device-tree/model").read_bytes().rstrip(b"\0").decode()
    if "Raspberry Pi 5" not in model:
        raise RuntimeError(f"the benchmark requires Raspberry Pi 5; found {model}")
    for binary in (args.synth, args.midi_helper):
        if not binary.is_file() or not os.access(binary, os.X_OK):
            raise RuntimeError(f"missing executable: {binary} (build with cargo build --release --locked --bins)")
    with contextlib.closing(http.client.HTTPConnection("127.0.0.1", MONITOR_PORT, timeout=0.5)) as check:
        try:
            check.connect()
        except ConnectionRefusedError:
            pass
        else:
            raise RuntimeError(f"port {MONITOR_PORT} is in use; stop the existing monitor before running")
    if args.capture_device and not shutil.which("arecord"):
        raise RuntimeError("latency capture requires arecord from alsa-utils")
    args.synth = args.synth.resolve()
    args.midi_helper = args.midi_helper.resolve()
    args.output = args.output.resolve()
    args.output.mkdir(parents=True, exist_ok=False)
    metadata = {
        "instrument": "sampler" if args.sample_bank else "basic",
        "sample_bank": str(args.sample_bank) if args.sample_bank else None,
        "effects_graph": str(args.effects_graph) if args.effects_graph else None,
        "model": model, "kernel": platform.release(), "os": platform.freedesktop_os_release(),
        "playback_device": args.playback_device, "pcm_format": FORMATS[args.pcm_format],
        "interval_seconds": args.interval, "cooldown_seconds": args.cooldown,
        "capture_device": args.capture_device, "latency_midi": args.latency_midi,
        "utc_start": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
    }
    write_json(args.output / "environment.json", metadata)
    preset = None
    if args.sample_bank is None:
        preset = args.output / "load-preset.json"
        subprocess.run([str(args.synth), "--save-preset", str(preset)], check=True)
        patch = json.loads(preset.read_text(encoding="utf-8"))
        patch["parameters"]["waveform"] = "saw"
        write_json(preset, patch)

    results = []
    for rate in RATES:
        if results and args.cooldown:
            print(f"Cooling down for {args.cooldown}s before {rate} Hz.", flush=True)
            time.sleep(args.cooldown)
        directory = args.output / str(rate)
        directory.mkdir()
        print(f"{rate} Hz: starting {args.seconds}s of eight voices + {args.cc_hz} Hz MIDI CC.", flush=True)
        result = run_load(args, rate, directory, preset)
        result["latency"] = None
        write_json(directory / "summary.json", result)
        if args.capture_device:
            result["latency"] = capture_latency(args, rate, directory)
            write_json(directory / "summary.json", result)
        results.append(result)
        write_json(args.output / "summary.json", results)
        print(f"{rate} Hz: {result['xruns']} xruns; results in {directory}", flush=True)
    def failed(run):
        latency = run["latency"]
        if run["xruns"] or run["voice_mismatch_samples"] or any(run[key] for key in MIDI_COUNTERS):
            return True
        return (
            latency is not None
            and (not latency["complete"] or latency["playback_xruns"] > 0 or latency["p95_ms"] > 20)
        )

    return int(any(failed(run) for run in results))


def latency_options(parser):
    parser.add_argument("--latency-count", type=int, default=100)
    parser.add_argument("--trigger-threshold", type=float, default=0.15)
    parser.add_argument("--audio-threshold", type=float, default=0.02)
    parser.add_argument("--max-latency-ms", type=float, default=100.0)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest="mode", required=True)
    run = modes.add_parser("run", help="run the comparison on a Raspberry Pi 5")
    run.add_argument("--playback-device", required=True, help="native ALSA PCM, e.g. hw:CARD=USB,DEV=0")
    run.add_argument("--output", type=Path, required=True, help="new results directory")
    run.add_argument("--synth", type=Path, default=Path("target/release/synth"))
    run.add_argument("--midi-helper", type=Path, default=Path("target/release/pi-test-midi"))
    run.add_argument("--seconds", type=int, default=1800, help="load time per sample rate")
    run.add_argument("--interval", type=float, default=1.0, help="metrics sample interval in seconds")
    run.add_argument("--cooldown", type=int, default=60, help="pause between sample rates")
    run.add_argument("--cc-hz", type=int, default=50)
    run.add_argument("--pcm-format", choices=FORMATS, default="s32")
    run.add_argument("--sample-bank", type=Path, help="use the sampler with this bank instead of the basic synth")
    run.add_argument("--effects-graph", type=Path, help="apply this graph at both rates")
    run.add_argument("--period-48", type=int)
    run.add_argument("--period-384", type=int)
    run.add_argument("--latency-midi", help="ALSA source client:port of the external MIDI/trigger fixture")
    run.add_argument("--capture-device", help="two-channel ALSA capture PCM for the reference and DAC output")
    run.add_argument("--capture-seconds", type=int, default=45)
    latency_options(run)
    offline = modes.add_parser("latency", help="measure latency from an existing stereo WAV")
    offline.add_argument("wav", type=Path)
    offline.add_argument("--csv", type=Path, required=True)
    latency_options(offline)
    args = parser.parse_args()

    if (
        args.latency_count < 1 or not 0 < args.trigger_threshold < 1
        or not 0 < args.audio_threshold < 1 or not 0 < args.max_latency_ms <= 1000
    ):
        parser.error("invalid latency thresholds, window, or sample count")
    if args.mode == "run":
        for key in ("sample_bank", "effects_graph"):
            path = getattr(args, key)
            if path is not None:
                if not path.is_file():
                    parser.error(f"file does not exist: {path}")
                setattr(args, key, path.absolute())
        if (not args.playback_device.startswith("hw:") or args.seconds < 3
                or not 1 <= args.interval < args.seconds or args.cooldown < 0
                or not 1 <= args.cc_hz <= 200 or args.capture_seconds < 3
                or bool(args.latency_midi) != bool(args.capture_device)
                or any(period is not None and not 32 <= period <= 8192
                       for period in (args.period_48, args.period_384))):
            parser.error("use a native hw: playback device, valid timings, and both latency options or neither")
    try:
        if args.mode == "run":
            return execute(args)
        result = latency_analysis(args, args.wav, args.csv)
        print(json.dumps(result, indent=2))
        return 0 if result["complete"] else 1
    except (OSError, RuntimeError, ValueError, EOFError, subprocess.SubprocessError, http.client.HTTPException, wave.Error) as exc:
        print(f"pi-compare: {exc}", file=sys.stderr)
        return 2
    except KeyboardInterrupt:
        return 130


if __name__ == "__main__":
    sys.exit(main())
