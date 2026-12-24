FROM rust:1.100-bookworm AS build
WORKDIR /xo
COPY . .
RUN cargo build --release --locked -p xo

FROM debian:bookworm-slim
RUN useradd --system --uid 10001 --user-group --no-create-home xo \
    && install -d -o xo -g xo /data
COPY --from=build /xo/target/release/xo /usr/local/bin/xo
COPY --from=build /xo/LICENSE /usr/share/doc/xo/LICENSE
USER 10001:10001
WORKDIR /data
VOLUME /data
EXPOSE 19132/tcp 19132/udp
STOPSIGNAL SIGTERM
ENTRYPOINT ["/usr/local/bin/xo"]
