# Export with scripts/first-proof-export.sh. Build the exported directory with plain docker build.
FROM ubuntu:24.04 AS lean
ARG TARGETARCH
# The lean-beam gitlink of this checkout.
ARG BEAM_REV=8bcac69d31e4738542a8278af524a816b99b5400
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl git zstd cmake make gcc libc6-dev libgmp-dev python3 \
    && rm -rf /var/lib/apt/lists/*
COPY src/examples/simple/lean-toolchain src/harness/deploy/lean-releases.json /tmp/release/
RUN set -eu; \
    arch=${TARGETARCH:-$(dpkg --print-architecture)}; \
    case "$arch" in amd64) archive=linux ;; arm64) archive=linux_aarch64 ;; *) exit 1 ;; esac; \
    version=$(sed -n 's|^leanprover/lean4:v||p' /tmp/release/lean-toolchain); \
    checksum=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))[sys.argv[2]][sys.argv[3]])' \
      /tmp/release/lean-releases.json "$version" "$arch"); \
    curl --fail --location --retry 3 \
      "https://github.com/leanprover/lean4/releases/download/v${version}/lean-${version}-${archive}.tar.zst" \
      -o /tmp/lean.tar.zst; \
    echo "$checksum  /tmp/lean.tar.zst" | sha256sum --check --strict; \
    mkdir /opt/lean && tar --zstd -xf /tmp/lean.tar.zst -C /opt/lean --strip-components=1 && rm /tmp/lean.tar.zst
ENV PATH=/opt/lean/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
RUN git init /opt/beam-source && cd /opt/beam-source && \
    git remote add origin https://github.com/leanprover/lean-beam.git && \
    git fetch --depth=1 origin "$BEAM_REV" && git checkout --detach FETCH_HEAD && \
    test "$(git rev-parse HEAD)" = "$BEAM_REV" && \
    cmake -DLEAN_PREFIX=/opt/lean -P scripts/build-toolchain.cmake && \
    cmake -DLEAN_PREFIX=/opt/lean -DPREFIX=/opt/lean -P scripts/install-toolchain.cmake

# Lake always resolves the template's pinned installation, even with no network.
ENV ELAN_HOME=/opt/elan
ARG ELAN_VERSION=4.5.0
ARG ELAN_SHA256=797beeb1244d07a6887942f85b32b5c03339c5a69adbb24ffa6ca747eb6bd5e4
RUN set -eu; \
    test "$(dpkg --print-architecture)" = amd64; \
    curl --fail --location --retry 3 -o /tmp/elan.tar.gz \
      "https://github.com/leanprover/elan/releases/download/v${ELAN_VERSION}/elan-x86_64-unknown-linux-gnu.tar.gz"; \
    echo "$ELAN_SHA256  /tmp/elan.tar.gz" | sha256sum --check --strict; \
    tar -xzf /tmp/elan.tar.gz -C /tmp; /tmp/elan-init -y --no-modify-path --default-toolchain none; \
    mkdir -p /opt/elan/toolchains; \
    ln -s /opt/lean "/opt/elan/toolchains/$(sed -e 's|/|--|g' -e 's|:|---|g' /tmp/release/lean-toolchain)"

# Build both controllers and the local launcher with their committed lockfiles.
FROM rust:1.98.1-slim-bookworm@sha256:dacc9e51f252243eb59d2fb4cb4ad8b0d3f607b6a82c398cf8a321e59ff778a7 AS harness
WORKDIR /src
COPY src/ .
RUN cargo build --release --locked --bins --manifest-path harness/Cargo.toml && \
    cargo build --release --locked --manifest-path detector/Cargo.toml --target-dir harness/target

# Load the exact library snapshot even if upstream drops its compiled cache.
# Only the package tree enters the runtime. The snapshot's launcher never runs.
FROM debganguly/infinilean@sha256:506c9bd457910e463756b461e5c392c1cd93eecccf16d63c10a0a53d8477a215 AS packages

FROM ubuntu:24.04 AS runtime
ARG TECTONIC_VERSION=0.17.0
ARG TECTONIC_SHA256=8533d07f9ccbd7a65824b9e0459041bca34af1eb33daba48f59215593753a3b7
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl git libc6-dev libgmp10 libuv1t64 poppler-utils procps python3 ripgrep tini \
    fontconfig fonts-dejavu-core && rm -rf /var/lib/apt/lists/*
RUN curl --fail --location --retry 3 -o /tmp/tectonic.tar.gz \
      "https://github.com/tectonic-typesetting/tectonic/releases/download/tectonic%40${TECTONIC_VERSION}/tectonic-${TECTONIC_VERSION}-x86_64-unknown-linux-musl.tar.gz" && \
    echo "$TECTONIC_SHA256  /tmp/tectonic.tar.gz" | sha256sum --check --strict && \
    tar -xzf /tmp/tectonic.tar.gz -C /usr/local/bin && rm /tmp/tectonic.tar.gz
WORKDIR /opt/eureka
ENV PATH=/opt/lean/bin:/opt/elan/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    ELAN_HOME=/opt/elan XDG_CACHE_HOME=/opt/tex-cache
COPY src/examples /opt/eureka/examples
RUN mkdir -p "$XDG_CACHE_HOME" /tmp/tex && cd /opt/eureka/examples/firstproof && \
    for only_cached in '' --only-cached; do for document in warmup blank; do \
      tectonic --untrusted $only_cached -o /tmp/tex "$document.tex" || exit 1; done; done && \
    rm -rf /tmp/tex && chmod -R a+rX "$XDG_CACHE_HOME"

COPY --from=lean /opt/lean /opt/lean
COPY --from=lean /opt/beam-source/skills/lean-beam /opt/eureka/lean-beam/skills/lean-beam
COPY --from=lean /opt/elan /opt/elan
COPY --from=packages /project/.lake/packages /project/.lake/packages
RUN set -eu; cd /project; \
    cp /opt/eureka/examples/core/lean-toolchain .; \
    cp /opt/eureka/examples/tauceti/lakefile.toml /opt/eureka/examples/tauceti/lake-manifest.json .; \
    for repo in .lake/packages/*; do git config --system --add safe.directory "$PWD/$repo"; done; \
    printf 'import Mathlib\nimport TauCeti.Algebra.AddCircle\n#check AddCircle.zsmul_coe_eq_zero\n' | lake env lean --stdin; \
    install -d -m 0755 /data/input /data/output
COPY --from=harness /src/harness/target/release/harness /src/harness/target/release/eureka-detector /usr/local/bin/
# Lake's comparator calls bwrap. Eureka calls both bwrap and systemd-run.
COPY --from=harness /src/harness/target/release/confine /usr/bin/bwrap
RUN ln /usr/bin/bwrap /usr/bin/systemd-run
RUN harness swarm index --source /project/.lake/packages/mathlib/Mathlib \
    --source /project/.lake/packages/TauCeti/TauCeti \
    --exclude FirstProof --exclude 1stProof --output /opt/eureka/catalog.db
COPY src/articles/ /opt/eureka/
RUN python3 -IB scripts/firstproof-ask.py --help >/dev/null
COPY entrypoint.sh /usr/local/bin/first-proof
ENTRYPOINT ["/usr/bin/tini", "--"]
CMD ["/bin/sh", "/usr/local/bin/first-proof"]
