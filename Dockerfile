FROM rust:1.98-bookworm AS builder

RUN apt-get update \
    && apt-get install --yes --no-install-recommends clang libclang-dev \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /src
COPY . .
RUN cargo build --locked --release -p judy

FROM debian:bookworm-slim

RUN useradd --create-home --uid 10001 judy
COPY --from=builder /src/target/release/judy /usr/local/bin/judy
WORKDIR /opt/judy
COPY --from=builder /src/janet /opt/judy/janet
COPY --from=builder /src/conformance /opt/judy/conformance
COPY --from=builder /src/LICENSE /src/THIRD_PARTY_NOTICES.md /opt/judy/
LABEL org.opencontainers.image.source="https://github.com/shirvan/judy" \
      org.opencontainers.image.licenses="Apache-2.0" \
      org.opencontainers.image.title="Judy" \
      org.opencontainers.image.description="Experimental AWS verification engine for infrastructure-as-code"
USER judy
ENTRYPOINT ["/usr/local/bin/judy"]
CMD ["version"]
