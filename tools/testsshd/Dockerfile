# syntax=docker/dockerfile:1
# The App Review demo host: donut-testsshd --demo with the store scenario (DEMO.md).
# Build from the repository root:
#   docker build -f tools/testsshd/Dockerfile -t donut-demo .
# or with tools/testsshd/compose.demo.yaml, which also sets the sandboxing (read-only root,
# tmpfs sandbox, no capabilities, memory / CPU / process limits).

FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p donut-testsshd

FROM debian:bookworm-slim
# sftp-server (behind the demo's path filter), mosh-server (the terminal), git (the scenario's
# repos and the app's diff and branch lookups) and a UTF-8 locale, which mosh-server requires.
RUN apt-get update \
 && apt-get install -y --no-install-recommends openssh-sftp-server mosh git locales ca-certificates tini \
 && sed -i 's/^# *en_US.UTF-8 UTF-8/en_US.UTF-8 UTF-8/' /etc/locale.gen && locale-gen \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 10001 --user-group --home-dir /home/demo --create-home --shell /usr/sbin/nologin demo \
 && mkdir -p /srv/demo /var/lib/donut-demo \
 && chown demo:demo /srv/demo /var/lib/donut-demo && chmod 0700 /srv/demo /var/lib/donut-demo
COPY --from=build /src/target/release/donut-testsshd /usr/local/bin/donut-testsshd
COPY tools/testsshd/scenarios /opt/donut-demo/scenarios
ENV LANG=en_US.UTF-8 LC_ALL=en_US.UTF-8 HOME=/home/demo
USER demo
WORKDIR /home/demo
# 2222: SSH. 60001-60008/udp: mosh (one port per session; --demo-limit max_mosh and mosh_ports).
EXPOSE 2222/tcp 60001-60008/udp
# The host key lives in /var/lib/donut-demo (a volume): made on first start, kept across
# restarts, so the fingerprint in the review notes stays true. The sandbox is wiped and
# refilled from the scenario on every start: a restart resets the demo.
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/donut-testsshd", "--demo", \
  "--scenario", "/opt/donut-demo/scenarios/store.json", \
  "--sandbox", "/srv/demo/home", \
  "--host-key", "/var/lib/donut-demo/host_ed25519", \
  "--bind", "0.0.0.0", "--port", "2222"]
