# devkitA64 + a nightly Rust with rust-src, for building rust/ (kazumi-core) into the NRO.
FROM devkitpro/devkita64:latest
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain nightly-2026-11-01 \
    && rustup component add rust-src \
    && chmod -R a+rwX /opt/rustup /opt/cargo
