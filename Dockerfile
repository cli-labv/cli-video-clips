# syntax=docker/dockerfile:1.7
ARG RUST_IMAGE

FROM --platform=linux/amd64 ${RUST_IMAGE} AS ffmpeg
ARG FFMPEG_URL
ARG FFMPEG_VERSION
WORKDIR /build
RUN apt-get update && apt-get install --yes --no-install-recommends ca-certificates curl xz-utils && rm -rf /var/lib/apt/lists/*
COPY config/ffmpeg.sha256 /tmp/ffmpeg.sha256
RUN curl --fail --location --retry 2 --silent --show-error --output /tmp/ffmpeg.tar.xz "$FFMPEG_URL" && \
    expected="$(tr -d '[:space:]' < /tmp/ffmpeg.sha256)" && \
    printf '%s  %s\n' "$expected" /tmp/ffmpeg.tar.xz | sha256sum --check --status && \
    mkdir -p /opt/ffmpeg && \
    tar -xJf /tmp/ffmpeg.tar.xz --strip-components=1 -C /opt/ffmpeg \
      "ffmpeg-${FFMPEG_VERSION}-amd64-static/ffmpeg" \
      "ffmpeg-${FFMPEG_VERSION}-amd64-static/ffprobe" \
      "ffmpeg-${FFMPEG_VERSION}-amd64-static/GPLv3.txt" && \
    test -x /opt/ffmpeg/ffmpeg && test -x /opt/ffmpeg/ffprobe

FROM --platform=linux/amd64 ${RUST_IMAGE} AS builder
ARG APP_NAME
WORKDIR /src
RUN apt-get update && apt-get install --yes --no-install-recommends ca-certificates musl-tools && rm -rf /var/lib/apt/lists/*
RUN rustup target add x86_64-unknown-linux-musl
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY src/ src/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --locked --release --target x86_64-unknown-linux-musl --bin "$APP_NAME" && \
    install -D -m 755 "target/x86_64-unknown-linux-musl/release/$APP_NAME" /out/cli && \
    mkdir -p /data/input /data/output /tmp

FROM scratch AS runtime
COPY --from=builder /out/cli /app/cli
COPY --from=builder /data /data
COPY --from=builder /tmp /tmp
COPY --from=ffmpeg /opt/ffmpeg/ffmpeg /app/ffmpeg
COPY --from=ffmpeg /opt/ffmpeg/ffprobe /app/ffprobe
COPY --from=ffmpeg /opt/ffmpeg/GPLv3.txt /app/FFMPEG-LICENSE.txt
COPY config/FFMPEG-BUILD-INFO.md /app/FFMPEG-BUILD-INFO.md
ENTRYPOINT ["/app/cli"]