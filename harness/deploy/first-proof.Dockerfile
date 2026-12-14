# First Proof submission image: the research pipeline of docs/first-proof.md with
# the model behind a public API. A submission repository has this file as its
# root Dockerfile, which First Proof builds with plain `docker build`, so it uses
# no BuildKit-only features. From this repository's root:
#
#   docker build -f harness/deploy/first-proof.Dockerfile -t submitter-run .
#
# and run it the way First Proof does:
#
#   docker run --rm -v "$PWD/input.json:/data/input/input.json:ro" \
#     -v "$PWD/output:/data/output" --env-file secrets.env submitter-run
#
# secrets.env holds the API key (DEEPSEEK_API_KEY or OPENAI_API_KEY) and may
# override the model settings below, for example BASE_URL and MODEL for another
# OpenAI-compatible gateway. The pipeline runs as root and every
# research or referee attempt runs as the unprivileged user 1001, which cannot
# read the controller's environment.
FROM ubuntu:24.04 AS lean
ARG TARGETARCH
# The lean-beam gitlink of this checkout; harness/tests/test_unit_first_proof.py checks it.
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
COPY harness/Cargo.toml harness/Cargo.lock /src/harness/
COPY harness/src /src/harness/src
COPY harness/workflows /src/harness/workflows
COPY harness/contracts /src/harness/contracts
COPY third_party /src/third_party
COPY worktrees /src/worktrees
RUN /root/.cargo/bin/cargo build --locked --release --manifest-path /src/harness/Cargo.toml

FROM ubuntu:24.04
# pdflatex checks that answers compile and fit the page limit. Problem preambles load many
# packages: with these collections all ten Batch 3 problems compile. tini forwards the stop
# signal to the driver and reaps orphaned processes. pdftotext lets attempts read papers.
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates git python3 curl libc6-dev libgmp10 libuv1t64 ripgrep procps tini poppler-utils \
    texlive-latex-base texlive-latex-recommended texlive-latex-extra texlive-fonts-recommended \
    texlive-fonts-extra texlive-science texlive-plain-generic texlive-publishers texlive-pictures \
    texlive-bibtex-extra lmodern \
    && rm -rf /var/lib/apt/lists/*
COPY --from=lean /opt/lean /opt/lean
COPY --from=mathlib /opt/elan /opt/elan
# Root owns every dependency, and attempts can only read them.
COPY --from=mathlib --chown=0:0 /project/.lake/packages /project/.lake/packages
COPY --from=harness /src/harness/target/release/harness /usr/local/bin/eureka-harness
COPY scripts/first-proof.py /opt/eureka/scripts/first-proof.py
COPY examples/simple/lakefile.toml examples/simple/lake-manifest.json examples/simple/lean-toolchain \
     examples/simple/Proofs.lean /opt/eureka/examples/simple/
COPY lean-beam/skills/lean-beam /opt/eureka/lean-beam/skills/lean-beam
COPY scripts/literature.py /usr/local/bin/literature
COPY harness/deploy/first-proof-entry.sh /usr/local/bin/first-proof
RUN chmod 0555 /usr/local/bin/first-proof /usr/local/bin/literature && useradd -M -u 1001 -d /nonexistent -s /usr/sbin/nologin prover \
    && for repo in /project/.lake/packages/*; do git config --system --add safe.directory "$repo"; done \
    && install -d -m 0755 /data/input /data/output
ENV PATH=/opt/lean/bin:/opt/elan/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    ELAN_HOME=/opt/elan \
    BASE_URL=https://api.deepseek.com \
    WIRE_API=chat \
    MODEL=deepseek-flash \
    LOGPROBS=false
ENTRYPOINT ["/usr/bin/tini", "--"]
CMD ["first-proof"]
