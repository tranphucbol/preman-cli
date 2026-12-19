# The Linux box the WebdriverIO suites run in, so a run never opens a window on the developer's
# screen or takes the keyboard (record 098). Ubuntu 24.04 is what CI builds the desktop on
# (ADR-018: WebKitGTK 4.1); native arch, so Apple silicon builds and runs arm64 without emulation.
FROM ubuntu:24.04

ENV DEBIAN_FRONTEND=noninteractive \
    LANG=en_US.UTF-8 \
    LC_ALL=en_US.UTF-8 \
    TZ=UTC

# The first line is what ci.yml's rust-desktop job installs to build the shell. Xvfb is the
# display; openbox gives windows focus and activation the way a desktop does, and xdotool asks it
# for them (launch.ts); dbus is the session bus GTK and WebKitGTK expect. ffmpeg records the app's
# window off the display for an evidence video (`cargo xtask evidence`, record 132). The fonts stand
# in for the macOS ones the tokens name (fonts.conf).
RUN apt-get update && apt-get install -y --no-install-recommends \
      libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev \
      build-essential pkg-config curl ca-certificates git unzip xz-utils \
      xvfb xauth openbox x11-utils xdotool dbus dbus-x11 at-spi2-core ffmpeg \
      locales fonts-dejavu-core fonts-liberation fonts-noto-core fonts-noto-color-emoji \
      fonts-jetbrains-mono \
  && sed -i 's/^# *\(en_US.UTF-8 UTF-8\)/\1/' /etc/locale.gen && locale-gen \
  && rm -rf /var/lib/apt/lists/*

COPY fonts.conf /etc/fonts/local.conf
RUN fc-cache -f

# Node runs WebdriverIO, vite and npm; the official image's build runs on 24.04's newer glibc.
COPY --from=node:22-bookworm /usr/local/bin/node /usr/local/bin/node
COPY --from=node:22-bookworm /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
  && ln -s ../lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx

# Where the rust image keeps them, outside /root: the registry is a volume shared by every
# checkout (compose.yml), the toolchain stays in the image.
ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:$PATH

# Build args are declared just before the layer that uses them: an arg's value is part of the
# cache key of every RUN after it, so bumping one rebuilds only its own layer and those below.
# `cargo xtask e2e headless` passes the repository's values.
ARG RUST_VERSION=stable
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path --profile minimal \
      --default-toolchain "${RUST_VERSION}" --target wasm32-unknown-unknown

# dx must equal the dioxus crate exactly (AGENTS.md); its release binary, not a 10-minute compile.
ARG DX_VERSION=0.7.10
RUN curl -sSfL "https://github.com/DioxusLabs/dioxus/releases/download/v${DX_VERSION}/dx-$(uname -m)-unknown-linux-gnu.tar.gz" \
      | tar -xz -C /usr/local/cargo/bin dx \
  && dx --version

ARG BUN_VERSION=1.4.4
RUN npm install -g "bun@${BUN_VERSION}"

WORKDIR /work
ENTRYPOINT ["/work/tests/e2e/docker/entrypoint.sh"]
