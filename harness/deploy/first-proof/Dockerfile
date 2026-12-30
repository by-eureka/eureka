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

# The template's Mathlib, built once. Attempts link it read-only.
FROM ubuntu:24.04 AS mathlib
ARG TARGETARCH
ARG ELAN_VERSION=4.5.0
ARG ELAN_SHA256_AMD64=797beeb1244d07a6887942f85b32b5c03339c5a69adbb24ffa6ca747eb6bd5e4
ARG ELAN_SHA256_ARM64=bcbd317af7c5b6a14c55cbaa601045f4bd2513ec36ae38cc0764bd894e270695
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates git curl libc6-dev libgmp10 libuv1t64 \
    && rm -rf /var/lib/apt/lists/*
COPY --from=lean /opt/lean /opt/lean
ENV PATH=/opt/lean/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
COPY --chown=1000:1000 src/examples/simple /project
ENV ELAN_HOME=/opt/elan
# The harness resolves the template's toolchain with elan, which finds the image's Lean.
RUN set -eu; \
    arch=${TARGETARCH:-$(dpkg --print-architecture)}; \
    case "$arch" in amd64) triple=x86_64; checksum=$ELAN_SHA256_AMD64 ;; \
      arm64) triple=aarch64; checksum=$ELAN_SHA256_ARM64 ;; *) exit 1 ;; esac; \
    curl --fail --location --retry 3 -o /tmp/elan.tar.gz \
      "https://github.com/leanprover/elan/releases/download/v${ELAN_VERSION}/elan-${triple}-unknown-linux-gnu.tar.gz"; \
    echo "$checksum  /tmp/elan.tar.gz" | sha256sum --check --strict; \
    tar -xzf /tmp/elan.tar.gz -C /tmp && /tmp/elan-init -y --no-modify-path --default-toolchain none; \
    rm /tmp/elan.tar.gz /tmp/elan-init
RUN mkdir -p /opt/elan/toolchains && \
    ln -s /opt/lean "/opt/elan/toolchains/$(sed -e 's|/|--|g' -e 's|:|---|g' /project/lean-toolchain)"
WORKDIR /project
ENV HOME=/tmp
USER 1000:1000
# setup-file touches server artifacts that a batch build may skip, so it runs
# before the packages become read-only. Cache archives contain mode-0600 oleans
# and attempts run as another user, so the same step makes every package file
# readable. A later step would copy each file into a new layer.
RUN lake exe cache get && lake build Proofs && \
    printf 'import Mathlib\n' > RuntimeImports.lean && \
    lake setup-file RuntimeImports.lean > /tmp/runtime-setup.json && \
    rm RuntimeImports.lean /tmp/runtime-setup.json && \
    chmod -R u=rwX,go=rX /project/.lake/packages

# Restore TauCeti at the revision agreed on by the planner and the verifier.
# Its lock file pins the same Mathlib, but the remote has no .git suffix.
FROM mathlib AS libraries
COPY --chown=1000:1000 src/examples/tauceti /project
RUN set -eu; \
    tau=/project/.lake/packages/TauCeti; \
    git init -q "$tau"; \
    git -C "$tau" remote add origin https://github.com/TauCetiProject/TauCeti.git; \
    rev=$(sed -n 's/^rev = "\(.*\)"/\1/p' lakefile.toml); \
    git -C "$tau" fetch --depth=1 origin "$rev"; git -C "$tau" checkout --detach FETCH_HEAD; \
    test "$(git -C "$tau" rev-parse HEAD)" = "$rev"; cmp "$tau/lean-toolchain" lean-toolchain; \
    git -C .lake/packages/mathlib remote set-url origin https://github.com/leanprover-community/mathlib4; \
    cd "$tau"; mkdir -p .lake; ln -s /project/.lake/packages .lake/packages; \
    export LAKE_CACHE_DIR=/tmp/tau-cache; \
    GITHUB_ENV=/dev/null LAKE_CACHE_MAX_REVS=1 bash scripts/lake-cache-get.sh .; \
    LAKE_ARTIFACT_CACHE=true LAKE_RESTORE_ARTIFACTS=true lake build TauCeti --no-build --fail-fast; \
    unlink .lake/packages; chmod -R u=rwX,go=rX "$tau"; \
    cd /project; printf 'import Mathlib\nimport TauCeti.Algebra.AddCircle\n#check AddCircle.zsmul_coe_eq_zero\n' | lake env lean --stdin


# Build both controllers and the local launcher with their committed lockfiles.
FROM rust:1.98.1-slim-bookworm@sha256:dacc9e51f252243eb59d2fb4cb4ad8b0d3f607b6a82c398cf8a321e59ff778a7 AS harness
WORKDIR /src
COPY src/ .
RUN cargo build --release --locked --bins --manifest-path harness/Cargo.toml && \
    cargo build --release --locked --manifest-path detector/Cargo.toml --target-dir harness/target

# The strategist and the Lean workers search exactly the libraries that they import.
FROM libraries AS index
COPY --from=harness /src/harness/target/release/harness /usr/local/bin/harness
RUN harness swarm index --source /project/.lake/packages/mathlib/Mathlib \
    --source /project/.lake/packages/TauCeti/TauCeti \
    --exclude FirstProof --exclude 1stProof --output /tmp/catalog.db

# Keep Lean and the compiled packages in their original layers. Copying the
# libraries into another stage would unpack and store them twice on the runner.
FROM libraries
USER 0:0
ENV HOME=/root
ARG TECTONIC_VERSION=0.17.0
ARG TECTONIC_SHA256=8533d07f9ccbd7a65824b9e0459041bca34af1eb33daba48f59215593753a3b7
RUN apt-get update && apt-get install -y --no-install-recommends \
    poppler-utils procps python3 ripgrep tini fontconfig fonts-dejavu-core \
    && rm -rf /var/lib/apt/lists/*
RUN curl --fail --location --retry 3 -o /tmp/tectonic.tar.gz \
      "https://github.com/tectonic-typesetting/tectonic/releases/download/tectonic%40${TECTONIC_VERSION}/tectonic-${TECTONIC_VERSION}-x86_64-unknown-linux-musl.tar.gz" && \
    echo "$TECTONIC_SHA256  /tmp/tectonic.tar.gz" | sha256sum --check --strict && \
    tar -xzf /tmp/tectonic.tar.gz -C /usr/local/bin && rm /tmp/tectonic.tar.gz
WORKDIR /opt/eureka
ENV PATH=/opt/lean/bin:/opt/elan/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    XDG_CACHE_HOME=/opt/tex-cache
COPY src/examples /opt/eureka/examples
RUN mkdir -p "$XDG_CACHE_HOME" /tmp/tex && cd /opt/eureka/examples/firstproof && \
    for only_cached in '' --only-cached; do for document in warmup blank; do \
      tectonic --untrusted $only_cached -o /tmp/tex "$document.tex" || exit 1; done; done && \
    rm -rf /tmp/tex && chmod -R a+rX "$XDG_CACHE_HOME"

COPY --from=lean /opt/beam-source/skills/lean-beam /opt/eureka/lean-beam/skills/lean-beam
# The controller checks origins without system Git configuration. Give it
# ownership of the two directories Git checks. Workers use the explicit list.
RUN set -eu; for repo in /project/.lake/packages/*; do \
      chown 0:0 "$repo" "$repo/.git"; git config --system --add safe.directory "$repo"; \
    done; install -d -m 0755 /data/input /data/output
COPY --from=harness /src/harness/target/release/harness /src/harness/target/release/eureka-detector /usr/local/bin/
# Lake's comparator calls bwrap. Eureka calls both bwrap and systemd-run.
COPY --from=harness /src/harness/target/release/confine /usr/bin/bwrap
RUN ln /usr/bin/bwrap /usr/bin/systemd-run
COPY --from=index --chown=0:0 /tmp/catalog.db /opt/eureka/catalog.db
COPY entrypoint.sh /usr/local/bin/first-proof
ENTRYPOINT ["/usr/bin/tini", "--"]
CMD ["/bin/sh", "/usr/local/bin/first-proof"]
