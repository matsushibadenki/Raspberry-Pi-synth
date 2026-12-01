//! Linux ALSA raw UMP input from a /dev/snd/umpC*D* endpoint.

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::Path;
use std::time::Instant;

use crate::midi::Message;
use crate::ump::{Decoder, RouteAddress};

mod discovery;
pub use discovery::endpoints;

pub struct Input {
    file: File,
    decoder: Decoder,
    route: RouteAddress,
}

impl Input {
    pub fn open(path: &Path, group: u8, channel: u8) -> io::Result<Self> {
        let route = RouteAddress::new(group, channel)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid UMP route"))?;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?;
        if !file.metadata()?.file_type().is_char_device() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a UMP character device",
            ));
        }
        Ok(Self {
            file,
            decoder: Decoder::new(group, channel),
            route,
        })
    }

    /// Reads batches on the MIDI worker and delivers decoded events in wire order.
    pub fn receive(&mut self, mut on_message: impl FnMut(Instant, Message)) -> io::Result<()> {
        let route = self.route;
        self.receive_routed(|at, address, message| {
            if address == route
                || (address.group() == route.group() && matches!(message, Message::Transport(_)))
            {
                on_message(at, message);
            }
        })
    }

    pub fn receive_routed(
        &mut self,
        mut on_message: impl FnMut(Instant, RouteAddress, Message),
    ) -> io::Result<()> {
        let mut poll_fds = [libc::pollfd {
            fd: self.file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        }];
        let mut bytes = [0; 1024];
        loop {
            match self.file.read(&mut bytes) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "UMP endpoint closed",
                    ));
                }
                Ok(count) => {
                    let at = Instant::now();
                    let (words, remainder) = bytes[..count].as_chunks::<4>();
                    if !remainder.is_empty() {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "unaligned UMP data",
                        ));
                    }
                    for &word in words {
                        if let Some((address, message)) =
                            self.decoder.push_routed(u32::from_ne_bytes(word))
                        {
                            on_message(at, address, message);
                        }
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    match alsa::poll::poll(&mut poll_fds, -1) {
                        Ok(_) => {
                            let events = poll_fds[0].revents;
                            // Read any remaining input before handling a simultaneous hangup.
                            if events & libc::POLLIN == 0
                                && events & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0
                            {
                                return Err(io::Error::from_raw_os_error(libc::ENODEV));
                            }
                        }
                        Err(error) if error.errno() == libc::EINTR => {}
                        Err(error) => return Err(io::Error::from_raw_os_error(error.errno())),
                    }
                }
                Err(error) => return Err(error),
            }
        }
    }
}
