# Linux with valgrind, for scripts/instructions.sh. The compiler is the one in
# rust-toolchain.toml.
FROM rust:1.100.1-slim-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends valgrind && rm -rf /var/lib/apt/lists/*
WORKDIR /src
