# Retrieval tools

An optional MCP server that gives Eureka's agents Lean search tools.
It needs the native Lean/Beam image from [runtime setup](../../harness/deploy/README.md). `scripts/setup-retrieval.sh` creates the internal `eureka-stable-agents` network.

From the repository root, build the agent image and start the shared service:

```sh
scripts/setup-retrieval.sh
```

Start a fresh run with the retrieval client and service network selected:

```sh
RETRIEVAL=1 scripts/run.sh examples/core runs/with-search
```

For local Docker attempts with the harness binary, pass `--image eureka-agent:stable --network eureka-stable-agents --mcp tools/retrieval/mcp.json`.

For [TACC pod attempts](../../harness/deploy/tapis/README.md#search-from-a-pod), keep `--image` set to the versioned pod image and `--network none`. Add `--mcp tools/retrieval/mcp.json --tools-image "$AGENT_IMAGE" --tools-network "$RETRIEVAL_NETWORK"` after sourcing `scripts/env.sh`. These options run all extra MCP servers on the controller. The harness checks that the client image exists locally and that the network is internal before provisioning a pod. Without these options, extra MCP servers still run in the attempt sandbox.

## Tools

- `mcp_retrieval_lean_local_search`: a heuristic text search over the attempt's own source and packages. It can't find generated declarations; use Beam's `lean_workspace_symbols` for those.
- `mcp_retrieval_lean_loogle`: Loogle, run by the service against a prebuilt index of the image's Mathlib. It refuses requests from a different Lean/Mathlib snapshot and never falls back to public Loogle.
- `mcp_retrieval_lean_leansearch` and `mcp_retrieval_lean_leanfinder`: the public LeanSearch and Lean Finder services.
- `mcp_retrieval_lean_hammer_premise`: a public premise-selection service. Pass one goal's text from Beam's `lean_goals` as `query`; it returns suggested lemma names.

The three hosted tools send the query or goal text to their providers.
Their indexes may not match the project's Mathlib, so check any lemma they suggest with Lean.
Outages and rate limits come back as tool errors rather than empty results, and the rate limits are shared by all attempts.

## Security

Only the service has internet access, and its API runs a fixed set of searches; it never fetches arbitrary URLs or runs commands.
It doesn't mount attempts, proof archives or the harness store, and it publishes no host port.
Keep it on a trusted internal Docker network.

## Resources and rebuilding

The service runs one Loogle process, so give it about 12 GB of RAM.
The first image build compiles Loogle and indexes Mathlib; later starts reuse that index.
If you change Beam or Mathlib, rebuild both images and extract matching packages again as described in the [runtime setup](../../harness/deploy/README.md).
Set `BEAM_IMAGE`, `AGENT_IMAGE`, `RETRIEVAL_IMAGE`, `RETRIEVAL_PROJECT`, and
`RETRIEVAL_NETWORK` to use another isolated deployment. Use the same settings
for setup, runs and shutdown. Defaults are `eureka-lean:stable`, `eureka-agent:stable`,
`eureka-retrieval:stable`, `eureka-retrieval-stable`, and `eureka-stable-agents`.

To stop just the stable retrieval service, run `scripts/stop-services.sh`.
This does not target the stable checkout's `eureka-retrieval` project.

## Tests

The offline tests need Python 3.12 or later:

```sh
python3 -m venv tools/retrieval/.venv
tools/retrieval/.venv/bin/pip install -r tools/retrieval/requirements.txt
tools/retrieval/.venv/bin/python -m unittest discover -s tools/retrieval/tests -v
```

The offline suite drives the shipped MCP client over stdio and the HTTP service on loopback. A scripted Loogle process supplies the index responses. CI measures statements and branches across the four retrieval Python modules.

To test against the prepared Mathlib index, run the full sandbox lifecycle. With the runtime image built and retrieval running, set `HARNESS_PACKAGES` and `HARNESS_IMAGE` and run:

```sh
HARNESS_RETRIEVAL_IMAGE=eureka-agent:stable python3 harness/tests/lifecycle.py Lifecycle.test_retrieval_in_sandbox -v
```

It uses scripted model responses and only the local searches, so it costs nothing.

Upstream code and provider attribution are in [NOTICE](NOTICE).

[Prepared Mathlib CI](../../.github/workflows/retrieval-lifecycle.yml) runs the same case on changes to the harness or retrieval service. It checks the published image's Mathlib revision, builds the index, and runs both searches from the sandbox.
