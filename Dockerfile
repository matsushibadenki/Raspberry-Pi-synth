FROM rust:1.100.0-slim-trixie

RUN apt-get update \
    && apt-get install -y --no-install-recommends alsa-utils flac libasound2-dev pkg-config \
    && rm -rf /var/lib/apt/lists/*

COPY docker/smoke-test.sh /usr/local/bin/pi-smoke-test

WORKDIR /workspace
CMD ["sh", "/usr/local/bin/pi-smoke-test"]
