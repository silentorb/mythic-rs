# mythic-rs toolchain: stable Rust, nothing engine- or game-specific. The workbench runs it
# as the `mythic-rs` service (silentorb-workbench docker/compose.yml); mythic-rs's own full
# verify is `cargo test` here. Runs as root: the workbench maps container root to the user.
FROM docker.io/library/rust:1-slim-trixie

# g++ for mythic_nav's C++ (recastnavigation + shim, built by the cc crate).
RUN apt-get update \
	&& apt-get install -y --no-install-recommends g++ git ca-certificates \
	&& rm -rf /var/lib/apt/lists/*

RUN rustup component add clippy rustfmt

# Upstream recastnavigation sources (Recast, Detour, DetourCrowd) for mythic_nav, which
# compiles them from RECAST_ROOT and never downloads them. Keep the version in step with the
# game images (marloth-rogue-godot docker/marloth-godot*/Dockerfile).
ARG RECASTNAVIGATION_VERSION=v1.6.0
RUN git clone --depth 1 --branch "${RECASTNAVIGATION_VERSION}" \
	https://github.com/recastnavigation/recastnavigation /opt/recastnavigation
ENV RECAST_ROOT=/opt/recastnavigation

# The workbench runs commands in login shells, which reset PATH (and drop ENV-only PATH
# entries) from /etc/profile.
RUN printf '%s\n' 'case ":$PATH:" in *:/usr/local/cargo/bin:*) ;; *) PATH="/usr/local/cargo/bin:$PATH" ;; esac' \
		> /etc/profile.d/mythic-rs-path.sh

WORKDIR /opt/mythic-rs
