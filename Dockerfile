FROM rust:1.100-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl libssl3 && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home-dir /data macro && install -d -o macro -g macro /data
COPY --from=build /src/target/release/macromcp /usr/local/bin/macromcp
USER macro
WORKDIR /data
EXPOSE 8080
ENTRYPOINT ["macromcp"]
CMD ["serve"]
