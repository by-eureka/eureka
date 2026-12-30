# Runs the test suites inside the submission image. docs/first-proof.md has the commands.
FROM submitter-build AS build
RUN set -eu; mkdir /tests; cd /src; \
    for manifest in harness detector; do \
      /root/.cargo/bin/cargo test --locked --release --no-run --message-format=json \
        --manifest-path "$manifest/Cargo.toml" --target-dir harness/target > /tmp/built.json; \
      grep -oE '"executable":"[^"]+/deps/[^"]+"' /tmp/built.json | cut -d'"' -f4 | while read -r file; do \
        name=$(basename "$file" | sed 's/-[0-9a-f]*$//'); \
        # The library and the program of the harness have the same name.
        [ ! -e "/tests/$name" ] || name=$name-2; \
        cp "$file" "/tests/$name"; done; done; \
    rm -rf harness/target/release/deps harness/target/release/build harness/target/release/incremental

FROM submitter-run
# The tests know their sources and the harness by the paths they were built with.
COPY --from=build /src /src
COPY --from=build /tests /tests
RUN rm -rf /src/lean-beam && ln -s /opt/eureka/lean-beam /src/lean-beam
ENV EUREKA_DETECTOR=/usr/local/bin/eureka-detector HARNESS_PACKAGES=/project/.lake/packages HARNESS_IMAGE=local
WORKDIR /src/harness
CMD ["sh", "-exc", "python3 -I tests/first_proof_container.py; \
  for suite in harness harness-2 lake_verifier latex writeups eureka_detector; do /tests/$suite --ignored --skip research; done"]
