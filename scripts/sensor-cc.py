"""Map a Linux IIO raw sensor reading to OSC /cc on a separate process."""

import argparse
import socket
import struct
import time
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("raw", type=Path)
    parser.add_argument("--range", type=int, nargs=2, required=True, metavar=("LOW", "HIGH"))
    parser.add_argument("--cc", type=int, required=True, choices=range(128), metavar="0..127")
    parser.add_argument("--channel", type=int, default=1, choices=range(1, 17))
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=9000)
    parser.add_argument("--hz", type=int, default=50)
    args = parser.parse_args()
    low, high = args.range
    if high == low or not 1 <= args.hz <= 200 or not 1 <= args.port <= 65535:
        parser.error("use distinct endpoints, 1–200 Hz and a valid UDP port")
    header = b"/cc\0,iii\0\0\0\0"
    last = None
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sender:
        sender.connect((args.host, args.port))
        while True:
            reading = int(args.raw.read_text().strip())
            value = min(127, max(0, round(127 * (reading - low) / (high - low))))
            if value != last:
                sender.send(header + struct.pack(">iii", args.channel, args.cc, value))
                last = value
            time.sleep(1 / args.hz)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
