# mythic-rs toolchain: stable Rust, nothing engine- or game-specific. The workbench runs it
# as the `mythic-rs` service (silentorb-workbench docker/compose.yml); mythic-rs's own full
# verify is `cargo test` here. Runs as root: the workbench maps container root to the user.
FROM docker.io/library/rust:1-slim-trixie

RUN rustup component add clippy rustfmt

# The workbench runs commands in login shells, which reset PATH from /etc/profile.
RUN printf '%s\n' 'case ":$PATH:" in *:/usr/local/cargo/bin:*) ;; *) PATH="/usr/local/cargo/bin:$PATH" ;; esac' \
		> /etc/profile.d/mythic-rs-path.sh

WORKDIR /opt/mythic-rs
