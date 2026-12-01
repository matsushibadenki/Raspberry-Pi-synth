//! Opt-in front panel. GPIO and display I/O run on separate workers.

use crate::{Parameters, preset::ProgramAddress};
use rtrb::{Consumer, Producer, RingBuffer};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::fd::{AsRawFd, FromRawFd},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

const PINS: [u32; 6] = [17, 27, 22, 23, 24, 25];
const BUTTONS: usize = 4;
const POLL: Duration = Duration::from_millis(1);
const DEBOUNCE: Duration = Duration::from_millis(20);
const DISPLAY_INTERVAL: Duration = Duration::from_millis(200);

#[derive(Clone, Copy)]
pub enum Knob {
    Cutoff,
    Attack,
    Decay,
}

impl Knob {
    fn next(self) -> Self {
        match self {
            Self::Cutoff => Self::Attack,
            Self::Attack => Self::Decay,
            Self::Decay => Self::Cutoff,
        }
    }
}

#[derive(Clone, Copy)]
pub enum Command {
    Turn(Knob, i8),
    Program(i8),
    Waveform,
}

#[derive(Clone, Copy)]
pub struct Snapshot {
    pub parameters: Parameters,
    pub program: Option<ProgramAddress>,
    pub xruns: u64,
}

pub struct Panel {
    pub commands: Consumer<Command>,
    display: Option<Producer<Snapshot>>,
    last_update: Instant,
}

impl Panel {
    pub fn start(
        gpiochip: &Path,
        i2c: Option<&Path>,
        preset_name: Option<String>,
    ) -> io::Result<Self> {
        let lines = request_lines(gpiochip)?;
        let initial = read_lines(&lines)?;
        let oled = i2c.map(Oled::open).transpose()?;
        let (commands, receiver) = RingBuffer::new(64);
        let selection = Arc::new(AtomicU8::new(0));
        let knob_for_display = Arc::clone(&selection);
        std::thread::Builder::new()
            .name("panel-input".into())
            .spawn(move || {
                if let Err(error) = input_worker(lines, initial, commands, selection) {
                    eprintln!("GPIO panel: {error}");
                }
            })?;
        let display = if let Some(oled) = oled {
            let (send, receive) = RingBuffer::new(4);
            std::thread::Builder::new()
                .name("panel-oled".into())
                .spawn(move || {
                    if let Err(error) = display_worker(oled, receive, knob_for_display, preset_name)
                    {
                        eprintln!("Panel OLED: {error}");
                    }
                })?;
            Some(send)
        } else {
            None
        };
        Ok(Self {
            commands: receiver,
            display,
            last_update: Instant::now(),
        })
    }

    pub fn publish(&mut self, snapshot: Snapshot) {
        if let Some(display) = &mut self.display {
            let now = Instant::now();
            if now.duration_since(self.last_update) >= DISPLAY_INTERVAL {
                let _ = display.push(snapshot);
                self.last_update = now;
            }
        }
    }
}

// Linux GPIO character-device v1 line-handle ABI.
#[repr(C)]
struct LineRequest {
    offsets: [u32; 64],
    flags: u32,
    default_values: [u8; 64],
    label: [u8; 32],
    lines: u32,
    fd: i32,
}

#[repr(C)]
struct LineValues {
    values: [u8; 64],
}

const _: () = {
    assert!(size_of::<LineRequest>() == 364);
    assert!(size_of::<LineValues>() == 64);
};
nix::ioctl_readwrite!(gpio_request, 0xb4, 0x03, LineRequest);
nix::ioctl_readwrite!(gpio_values, 0xb4, 0x08, LineValues);

fn request_lines(path: &Path) -> io::Result<File> {
    let chip = File::open(path)?;
    let mut request = LineRequest {
        offsets: [0; 64],
        flags: (1 << 0) | (1 << 5), // Input, pull-up.
        default_values: [0; 64],
        label: [0; 32],
        lines: PINS.len() as u32,
        fd: -1,
    };
    request.offsets[..PINS.len()].copy_from_slice(&PINS);
    request.label[..11].copy_from_slice(b"synth-panel");
    // SAFETY: The live GPIO fd and initialized UAPI request are valid for ioctl.
    unsafe { gpio_request(chip.as_raw_fd(), &mut request) }?;
    if request.fd < 0 {
        return Err(io::Error::other("GPIO did not return a line handle"));
    }
    // SAFETY: A successful request supplies a new owned line-handle descriptor.
    Ok(unsafe { File::from_raw_fd(request.fd) })
}

fn read_lines(lines: &File) -> io::Result<[u8; PINS.len()]> {
    let mut values = LineValues { values: [0; 64] };
    // SAFETY: The initialized buffer lives through the synchronous ioctl.
    unsafe { gpio_values(lines.as_raw_fd(), &mut values) }?;
    Ok(std::array::from_fn(|index| {
        u8::from(values.values[index] != 0)
    }))
}

fn input_worker(
    lines: File,
    initial: [u8; PINS.len()],
    mut commands: Producer<Command>,
    selection: Arc<AtomicU8>,
) -> io::Result<()> {
    const QUADRATURE: [i8; 16] = [0, 1, -1, 0, -1, 0, 0, 1, 1, 0, 0, -1, 0, -1, 1, 0];
    let mut knob = Knob::Cutoff;
    let mut previous = initial;
    let mut stable = initial;
    let mut edges = [Instant::now(); BUTTONS];
    let mut turns = 0;
    while !commands.is_abandoned() {
        let raw = read_lines(&lines)?;
        let now = Instant::now();
        let from = (previous[0] << 1) | previous[1];
        let to = (raw[0] << 1) | raw[1];
        if from != to {
            let change = QUADRATURE[usize::from(from * 4 + to)];
            turns = if change == 0 { 0 } else { turns + change };
            if turns.abs() == 4 {
                let _ = commands.push(Command::Turn(knob, turns.signum()));
                turns = 0;
            }
        }
        for (button, edge) in edges.iter_mut().enumerate() {
            let line = button + 2;
            if raw[line] != previous[line] {
                *edge = now;
            }
            if raw[line] != stable[line] && now.duration_since(*edge) >= DEBOUNCE {
                stable[line] = raw[line];
                if raw[line] == 0 {
                    let command = match button {
                        0 => {
                            knob = knob.next();
                            selection.store(knob as u8, Ordering::Relaxed);
                            None
                        }
                        1 => Some(Command::Program(-1)),
                        2 => Some(Command::Program(1)),
                        _ => Some(Command::Waveform),
                    };
                    if let Some(command) = command {
                        let _ = commands.push(command);
                    }
                }
            }
        }
        previous = raw;
        std::thread::sleep(POLL);
    }
    Ok(())
}

struct Oled(File);

impl Oled {
    fn open(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new().write(true).open(path)?;
        // SAFETY: I2C_SLAVE takes an integer slave address for this fd.
        if unsafe { libc::ioctl(file.as_raw_fd(), 0x0703, 0x3c as libc::c_ulong) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut oled = Self(file);
        oled.write(&[
            0x00, 0xae, 0xd5, 0x80, 0xa8, 0x3f, 0xd3, 0, 0x40, 0x8d, 0x14, 0x20, 0, 0xa1, 0xc8,
            0xda, 0x12, 0x81, 0x7f, 0xd9, 0xf1, 0xdb, 0x40, 0xa4, 0xa6, 0xaf,
        ])?;
        Ok(oled)
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.0.write(bytes)? != bytes.len() {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "short OLED I2C transaction",
            ));
        }
        Ok(())
    }

    fn show(&mut self, rows: &[String; 4]) -> io::Result<()> {
        let mut data = [0; 1025];
        data[0] = 0x40;
        for (row, value) in rows.iter().enumerate() {
            for (column, byte) in value.bytes().take(21).enumerate() {
                let start = 1 + row * 256 + column * 6;
                data[start..start + 5].copy_from_slice(&glyph(byte));
            }
        }
        self.write(&[0, 0x21, 0, 127, 0x22, 0, 7])?;
        self.write(&data)
    }
}

fn display_worker(
    mut oled: Oled,
    mut snapshots: Consumer<Snapshot>,
    knob: Arc<AtomicU8>,
    preset_name: Option<String>,
) -> io::Result<()> {
    let mut last = None;
    let mut previous_cpu = cpu_ticks();
    while !snapshots.is_abandoned() {
        while let Ok(snapshot) = snapshots.pop() {
            last = Some(snapshot);
        }
        if let Some(snapshot) = last {
            let cpu = cpu_ticks();
            let percent = cpu
                .zip(previous_cpu)
                .and_then(|((busy, all), (old_busy, old_all))| {
                    let total = all.saturating_sub(old_all);
                    (total > 0).then(|| (100 * busy.saturating_sub(old_busy) / total).min(100))
                });
            previous_cpu = cpu;
            let parameters = snapshot.parameters;
            let selected = match knob.load(Ordering::Relaxed) {
                1 => format!("ATK {:.0} MS", parameters.attack_ms),
                2 => format!("DEC {:.0} MS", parameters.decay_ms),
                _ => format!("CUT {:.0} HZ", parameters.cutoff_hz),
            };
            let program = snapshot.program.map_or_else(
                || {
                    preset_name
                        .as_deref()
                        .unwrap_or("B--- P---")
                        .to_ascii_uppercase()
                },
                |p| format!("B{} P{}", p.bank, p.program),
            );
            oled.show(&[
                program,
                selected,
                percent.map_or_else(|| "CPU --".into(), |value| format!("CPU {value}%")),
                format!("XRUN {}", snapshot.xruns),
            ])?;
        }
        std::thread::sleep(DISPLAY_INTERVAL);
    }
    Ok(())
}

fn cpu_ticks() -> Option<(u64, u64)> {
    let contents = fs::read_to_string("/proc/stat").ok()?;
    let mut fields = contents.lines().next()?.split_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    let ticks: Vec<u64> = fields
        .take(8)
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    let idle = *ticks.get(3)? + ticks.get(4).copied().unwrap_or(0);
    let total: u64 = ticks.iter().sum();
    Some((total.saturating_sub(idle), total))
}

fn glyph(byte: u8) -> [u8; 5] {
    match byte {
        b'0' => [62, 81, 73, 69, 62],
        b'1' => [0, 66, 127, 64, 0],
        b'2' => [66, 97, 81, 73, 70],
        b'3' => [33, 65, 69, 75, 49],
        b'4' => [24, 20, 18, 127, 16],
        b'5' => [39, 69, 69, 69, 57],
        b'6' => [60, 74, 73, 73, 48],
        b'7' => [1, 113, 9, 5, 3],
        b'8' => [54, 73, 73, 73, 54],
        b'9' => [6, 73, 73, 41, 30],
        b'A' => [126, 9, 9, 9, 126],
        b'B' => [127, 73, 73, 73, 54],
        b'C' => [62, 65, 65, 65, 34],
        b'D' => [127, 65, 65, 34, 28],
        b'F' => [127, 9, 9, 9, 1],
        b'G' => [62, 65, 73, 73, 122],
        b'I' => [0, 65, 127, 65, 0],
        b'J' => [32, 64, 65, 63, 1],
        b'L' => [127, 64, 64, 64, 64],
        b'O' => [62, 65, 65, 65, 62],
        b'Q' => [62, 65, 81, 33, 94],
        b'V' => [31, 32, 64, 32, 31],
        b'W' => [63, 64, 56, 64, 63],
        b'Y' => [7, 8, 112, 8, 7],
        b'_' => [64; 5],
        b'E' => [127, 73, 73, 73, 65],
        b'H' => [127, 8, 8, 8, 127],
        b'K' => [127, 8, 20, 34, 65],
        b'M' => [127, 2, 12, 2, 127],
        b'N' => [127, 4, 8, 16, 127],
        b'P' => [127, 9, 9, 9, 6],
        b'R' => [127, 9, 25, 41, 70],
        b'S' => [38, 73, 73, 73, 50],
        b'T' => [1, 1, 127, 1, 1],
        b'U' => [63, 64, 64, 64, 63],
        b'X' => [99, 20, 8, 20, 99],
        b'Z' => [97, 81, 73, 69, 67],
        b'-' => [8; 5],
        b'%' => [99, 19, 8, 100, 99],
        _ => [0; 5],
    }
}
