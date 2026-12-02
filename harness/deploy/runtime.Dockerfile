# syntax=docker/dockerfile:1
FROM rust:1.91-bookworm AS rust-build
WORKDIR /source
COPY harness/Cargo.toml harness/Cargo.lock harness/
COPY worktrees worktrees
COPY harness/src harness/src
COPY harness/workflows harness/workflows
COPY third_party third_party
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/usr/local/cargo/git \
    cargo build --locked --release --manifest-path harness/Cargo.toml

FROM ubuntu:24.04 AS sdk
ARG TARGETARCH
ARG LEAN_VERSION=4.35.0
ARG LEAN_SHA256_AMD64=7289597a44543246c9227b8cae501767e095ce17f6d448b95fc4a8dc97268f6d
ARG LEAN_SHA256_ARM64=c8f0f8a3920e839718b1343e6781fd80a3e9b1024fbcd7078eb30f54e806b028
ARG BEAM_REV
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl git zstd cmake make gcc libc6-dev libgmp-dev python3 && rm -rf /var/lib/apt/lists/*
RUN case "$TARGETARCH" in amd64) archive=linux; checksum="$LEAN_SHA256_AMD64" ;; arm64) archive=linux_aarch64; checksum="$LEAN_SHA256_ARM64" ;; *) exit 1 ;; esac && \
    curl --fail --location --retry 3 "https://github.com/leanprover/lean4/releases/download/v${LEAN_VERSION}/lean-${LEAN_VERSION}-${archive}.tar.zst" -o /tmp/lean.tar.zst && \
    echo "$checksum  /tmp/lean.tar.zst" | sha256sum --check --strict && \
    mkdir /opt/lean && tar --zstd -xf /tmp/lean.tar.zst -C /opt/lean --strip-components=1 && rm /tmp/lean.tar.zst
RUN test -n "$BEAM_REV" && git init /opt/beam-source && cd /opt/beam-source && \
    git remote add origin https://github.com/leanprover/lean-beam.git && git fetch --depth=1 origin "$BEAM_REV" && git checkout --detach FETCH_HEAD && \
    cmake -DLEAN_PREFIX=/opt/lean -P scripts/build-toolchain.cmake && cmake -DLEAN_PREFIX=/opt/lean -DPREFIX=/opt/lean -P scripts/install-toolchain.cmake

FROM ubuntu:24.04 AS core
ARG LEAN_VERSION=4.35.0
ARG EUREKA_REVISION=development
LABEL org.opencontainers.image.source="https://github.com/by-eureka/eureka" org.opencontainers.image.revision=$EUREKA_REVISION io.eureka.runtime="1" io.eureka.profile="core"
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates git python3 curl libc6-dev libgmp10 libuv1t64 ripgrep procps bubblewrap docker.io elan tzdata && rm -rf /var/lib/apt/lists/*
COPY --from=sdk /opt/lean /opt/lean
COPY --from=sdk /opt/beam-source/skills/lean-beam /opt/eureka/lean-beam/skills/lean-beam
COPY --from=rust-build /source/harness/target/release/harness /opt/eureka/harness/target/debug/harness
COPY harness/deploy/verifier-seccomp.json /opt/eureka/verifier-seccomp.json
COPY harness/deploy/SECCOMP-LICENSE /opt/eureka/licenses/SECCOMP-LICENSE
COPY third_party /opt/eureka/licenses/third_party
COPY harness/deploy/controller.py /opt/eureka/controller.py
COPY harness/deploy/preflight.py /opt/eureka/preflight.py
COPY examples/core /opt/eureka/selftest
ENV PATH=/opt/lean/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin ELAN_HOME=/opt/elan HOME=/tmp
RUN mkdir -p /run/user /opt/elan/toolchains /opt/eureka/packages && ln -s /opt/lean "/opt/elan/toolchains/leanprover--lean4---v${LEAN_VERSION}" && \
    git config --system safe.directory '*'
WORKDIR /opt/eureka
ENTRYPOINT ["python3", "-I", "-u", "/opt/eureka/controller.py"]

FROM core AS mathlib
LABEL io.eureka.profile="mathlib"
COPY examples/simple /project
WORKDIR /project
RUN lake exe cache get && lake build Proofs && printf 'import Mathlib\n' > RuntimeImports.lean && \
    lake setup-file RuntimeImports.lean >/tmp/runtime-setup.json && rm RuntimeImports.lean /tmp/runtime-setup.json && \
    cp -a .lake/packages/. /opt/eureka/packages/
WORKDIR /opt/eureka
