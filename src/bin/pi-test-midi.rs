#[cfg(target_os = "linux")]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    use alsa::Direction;
    use alsa::seq::{EvCtrl, EvNote, Event, EventType, PortCap, PortType, Seq};
    use std::io::{self, Write};
    use std::time::{Duration, Instant};

    let mut args = std::env::args().skip(1);
    let seconds: u64 = args.next().ok_or("expected duration in seconds")?.parse()?;
    let cc_hz: u32 = args.next().ok_or("expected CC rate in Hz")?.parse()?;
    if args.next().is_some() || seconds == 0 || !(1..=200).contains(&cc_hz) {
        return Err("usage: pi-test-midi SECONDS CC_HZ (1–200)".into());
    }

    let seq = Seq::open(None, Some(Direction::Playback), false)?;
    seq.set_client_name(c"Synth load test")?;
    let port = seq.create_simple_port(
        c"Load Out",
        PortCap::READ | PortCap::SUBS_READ,
        PortType::MIDI_GENERIC | PortType::APPLICATION,
    )?;
    let send = |mut event: Event<'_>| -> alsa::Result<()> {
        event.set_source(port);
        event.set_subs();
        event.set_direct();
        seq.event_output_direct(&mut event)?;
        Ok(())
    };

    println!("{}:{port}", seq.client_id()?);
    io::stdout().flush()?;
    let mut command = String::new();
    io::stdin().read_line(&mut command)?;
    if command.trim() != "start" {
        return Err("expected start on stdin".into());
    }

    let note_event = |kind, note| {
        Event::new(
            kind,
            &EvNote {
                channel: 0,
                note,
                velocity: 100,
                off_velocity: 0,
                duration: 0,
            },
        )
    };
    let notes = [48, 52, 55, 59, 62, 65, 69, 72];
    for note in notes {
        send(note_event(EventType::Noteon, note))?;
    }
    let start = Instant::now();
    let end = start + Duration::from_secs(seconds);
    // Use one cutoff sweep with an identical cadence and range at both rates.
    send(Event::new(
        EventType::Controller,
        &EvCtrl {
            channel: 0,
            param: 74,
            value: 45,
        },
    ))?;
    println!("loaded");
    io::stdout().flush()?;

    let interval = Duration::from_secs_f64(1.0 / f64::from(cc_hz));
    let mut next = start + interval;
    let mut sent = 1u64;
    while next < end {
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
        if Instant::now() >= end {
            break;
        }
        let position = (sent % 96) as i32;
        let value = 45 + position.min(96 - position);
        send(Event::new(
            EventType::Controller,
            &EvCtrl {
                channel: 0,
                param: 74,
                value,
            },
        ))?;
        sent += 1;
        next += interval;
        // Avoid a burst of overdue CC after a scheduler stall.
        let now = Instant::now();
        if next <= now {
            next = now + interval;
        }
    }
    std::thread::sleep(end.saturating_duration_since(Instant::now()));
    for note in notes {
        send(note_event(EventType::Noteoff, note))?;
    }
    println!("done {sent}");
    Ok(())
}

fn main() -> std::process::ExitCode {
    #[cfg(target_os = "linux")]
    let result = run();
    #[cfg(not(target_os = "linux"))]
    let result: Result<(), &str> = Err("pi-test-midi requires Linux with ALSA Sequencer");
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("pi-test-midi: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
