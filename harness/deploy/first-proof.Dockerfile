# First Proof Batch 4 submission: the swarm and the plain-language route in one container.
# First Proof builds this file with plain `docker build`, so it uses no BuildKit-only features.
# From this repository's root:
#
#   docker build -f harness/deploy/first-proof.Dockerfile -t submitter-run .
#   docker run --rm -v "$PWD/input.json:/data/input/input.json:ro" \
#     -v "$PWD/output:/data/output" --env-file secrets.env submitter-run
#
# See docs/first-proof.md for the settings and for what replaces Docker, Bubblewrap and
# systemd inside the container.
FROM ubuntu:24.04 AS lean
ARG TARGETARCH
# The lean-beam gitlink of this checkout.
ARG BEAM_REV=8bcac69d31e4738542a8278af524a816b99b5400
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl git zstd cmake make gcc libc6-dev libgmp-dev python3 \
    && rm -rf /var/lib/apt/lists/*
COPY examples/simple/lean-toolchain harness/deploy/lean-releases.json /tmp/release/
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
COPY --chown=1000:1000 examples/simple /project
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

FROM ubuntu:24.04 AS harness
ARG RUST_VERSION=1.98.1
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl gcc libc6-dev git \
    && rm -rf /var/lib/apt/lists/*
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | \
    sh -s -- -y --profile minimal --default-toolchain "$RUST_VERSION"
COPY . /src
RUN /root/.cargo/bin/cargo build --locked --release --manifest-path /src/harness/Cargo.toml && \
    /root/.cargo/bin/cargo build --locked --release --manifest-path /src/detector/Cargo.toml --target-dir /src/harness/target

# The search index of Mathlib that the planner reads.
FROM mathlib AS index
COPY --from=harness /src/harness/target/release/harness /usr/local/bin/harness
RUN harness swarm index --source /project/.lake/packages/mathlib/Mathlib \
    --exclude FirstProof --exclude 1stProof --output /tmp/catalog.db

# Titles, authors and abstracts of the mathematical papers on arXiv, for the search for published results.
FROM ubuntu:24.04 AS arxiv
ARG ARXIV_REV=4a6b099c27e55ae2bdf4e1bc92398412c5cde59d
ARG ARXIV_SHA256=a12eddb3f32a4785840825ab3303ca486ba9d37aa51ea0d74e320b0f8737b8ef
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl python3 && rm -rf /var/lib/apt/lists/*
COPY scripts/arxiv-index.py /tmp/
# Each update of the dump deletes the old revisions, so the newest one is the second choice. The run reads titles and
# abstracts from it and nothing else. Without any index it searches on arXiv itself, so a failed download does not fail the build.
RUN for pin in "$ARXIV_REV --sha256 $ARXIV_SHA256" main; do \
      set -- $pin; rev=$1; shift; \
      curl --fail --silent --show-error --location --retry 3 \
        "https://huggingface.co/datasets/labofsahil/arXiv-metadata-Dataset/resolve/$rev/arxiv-metadata.json" | \
      python3 -I /tmp/arxiv-index.py "$@" --output /tmp/arxiv.db && break; \
    done; [ -s /tmp/arxiv.db ] || { echo 'NO ARXIV INDEX'; : > /tmp/arxiv.db; }

FROM ubuntu:24.04
ARG TECTONIC_VERSION=0.17.0
ARG TECTONIC_SHA256=8533d07f9ccbd7a65824b9e0459041bca34af1eb33daba48f59215593753a3b7
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl git jq libc6-dev libgmp10 libuv1t64 poppler-utils procps python3 ripgrep tini \
    fontconfig fonts-dejavu-core \
    && rm -rf /var/lib/apt/lists/*
RUN curl --fail --location --retry 3 -o /tmp/tectonic.tar.gz \
      "https://github.com/tectonic-typesetting/tectonic/releases/download/tectonic%40${TECTONIC_VERSION}/tectonic-${TECTONIC_VERSION}-x86_64-unknown-linux-musl.tar.gz" && \
    echo "$TECTONIC_SHA256  /tmp/tectonic.tar.gz" | sha256sum --check --strict && \
    tar -xzf /tmp/tectonic.tar.gz -C /usr/local/bin && rm /tmp/tectonic.tar.gz
COPY --from=lean /opt/lean /opt/lean
COPY --from=lean /opt/beam-source/skills/lean-beam /opt/eureka/lean-beam/skills/lean-beam
COPY --from=mathlib /opt/elan /opt/elan
# Root owns every dependency, and attempts can only read them.
COPY --from=mathlib --chown=0:0 /project/.lake/packages /project/.lake/packages
COPY --from=index --chown=0:0 /tmp/catalog.db /opt/eureka/catalog.db
COPY --from=arxiv --chown=0:0 /tmp/arxiv.db /opt/eureka/arxiv.db
COPY --from=harness /src/harness/target/release/harness /src/harness/target/release/eureka-detector /usr/local/bin/
# The same program under both names, where our TeX step looks for it too. It refuses to run on a kernel without Landlock.
COPY --from=harness /src/harness/target/release/confine /usr/bin/bwrap
COPY --from=harness /src/harness/target/release/confine /usr/bin/systemd-run
COPY scripts /opt/eureka/scripts
COPY examples /opt/eureka/examples
WORKDIR /opt/eureka
ENV PATH=/opt/lean/bin:/opt/elan/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    ELAN_HOME=/opt/elan XDG_CACHE_HOME=/opt/tex-cache
# Fetch every font and package that an article can ask for, then prove that no download is left.
RUN mkdir -p "$XDG_CACHE_HOME" /tmp/tex && cd /opt/eureka/examples/firstproof && \
    for only_cached in '' --only-cached; do for document in warmup blank; do \
      tectonic --untrusted $only_cached -o /tmp/tex "$document.tex" || exit 1; done; done && \
    rm -rf /tmp/tex && chmod -R a+rX "$XDG_CACHE_HOME" /opt/eureka && \
    for repo in /project/.lake/packages/*; do git config --system --add safe.directory "$repo"; done && \
    install -d -m 0755 /data/input /data/output
# The layout that scripts/firstproof-env.sh expects. The model comes from a provider.
RUN mkdir -p state/target/debug && ln -s /usr/local/bin/harness /usr/local/bin/eureka-detector state/target/debug/ && \
    ln -s /opt/elan state/elan && ln -s /project/.lake/packages state/packages && ln -s "$XDG_CACHE_HOME" state/tex-cache && \
    mv catalog.db state/ && ln -s /opt/eureka/arxiv.db state/arxiv.db && echo '{"model": null}' > state/manifest.json
ENV STATE=/opt/eureka/state
ENTRYPOINT ["/usr/bin/tini", "--"]
CMD ["python3", "-I", "/opt/eureka/scripts/first-proof.py", "/data/input/input.json", "/data/output"]
