# Voxloom: development, CI and integration-test image. Production targets native NixOS (see nix/).
FROM rust:1-bookworm AS build
RUN apt-get update \
 && apt-get install -y --no-install-recommends libsqlite3-dev libclang-dev pkg-config \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p voxloom

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates ffmpeg libsqlite3-0 \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --home-dir /var/lib/voxloom --create-home voxloom
COPY --from=build /src/target/release/voxloom /usr/local/bin/voxloom
USER voxloom
ENV VOXLOOM_CONFIG=/etc/voxloom/config.toml
EXPOSE 8787
ENTRYPOINT ["voxloom"]
CMD ["serve"]
