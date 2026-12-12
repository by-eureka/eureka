# Run proof attempts on TACC pods

The Rust controller and independent verifier run on the operator's machine. Each lead and each helper gets its own TACC pod. The pod runs the upstream Beam MCP server, shell commands and a private Lean workspace. The controller opens an SSH command channel for each MCP server and keeps it open across tool calls. Tapis routes this SSH transport using a TLS hostname on port 443. The controller learns the fresh SSH host key through the authenticated Tapis control API. Only its per-attempt public key is mounted in the pod.

## Build the worker image

From the repository root, build a new x86 image using the stable checkout and its pinned submodule. Choose an unused release tag in the allowlisted Docker Hub repository.

```bash
export BEAM_REV="$(git -C lean-beam rev-parse HEAD)"
export IMAGE=debganguly/infinilean:YOUR_NEW_TAG
docker buildx bake -f harness/deploy/tapis/bake.hcl pod --load
docker push "$IMAGE"
```

The build contexts admit only the checkout's template, the SDK Dockerfile and the pod entrypoint. The worker runs as an unprivileged user and its prepared Lean and Mathlib files are owned by root. Proof commands inherit a syscall filter that prevents opening internet sockets. The controller can provide [search tools](#search-from-a-pod) without connecting the pod to a network.

## Start a remote attempt

On the controller, prepare the [matching host packages and verifier](../README.md#setup). Run the commands from the repository root. The transport also requires Python 3, OpenSSH client tools, OpenSSL, tar, and API access to the TACC Pods service. The two credential files should be private to the controller account.

```bash
export TAPIS_TOKEN_FILE=/private/path/tacc-access.token
export API_KEY_FILE=/private/path/deepseek.key
# Keep IMAGE set to the worker tag you just pushed.
export LOGPROBS=false  # DeepSeek can omit probabilities for tool calls
export TAPIS_SCRATCH_MIB=4096
scripts/run.sh examples/simple runs/tapis-example \
  --tapis-backend "$PWD/scripts/tapis-pod.py" --cpus 1 --memory-mib 8192
```

## Search from a pod

Keep `IMAGE` set to the versioned pod image from the previous example. Start [retrieval](../../../tools/retrieval/README.md) on the controller, then enable it for a fresh run.

```bash
scripts/setup-retrieval.sh
RETRIEVAL=1 scripts/run.sh examples/simple runs/tapis-search \
  --tapis-backend "$PWD/scripts/tapis-pod.py" --cpus 1 --memory-mib 8192
```

Each lead and helper runs Lean and Beam in its own pod. The controller runs the search client in a temporary container on the internal retrieval network. Local search reads the starting project and its prepared packages through read-only mounts. Use Beam's workspace tools to find edits made inside the pod. Loogle uses the local Mathlib index. The other search providers receive the queries sent to them.

For an end-to-end check with a scripted model, use the test environment from [Test a pod deployment](#test-a-pod-deployment) and run the following from the repository root. This allocates one real pod, checks local declaration search and Loogle, then verifies pod cleanup.

```bash
source scripts/env.sh
HARNESS_PACKAGES="$PACKAGES" HARNESS_IMAGE="$IMAGE" \
  HARNESS_RETRIEVAL_IMAGE="$AGENT_IMAGE" HARNESS_RETRIEVAL_NETWORK="$RETRIEVAL_NETWORK" \
  HARNESS_TAPIS_TEST_BACKEND="$PWD/scripts/tapis-pod.py" \
  python3 harness/tests/lifecycle.py -v Lifecycle.test_retrieval_for_tapis_pod
```

## Size a run

| Resource | How to choose it |
| --- | --- |
| Attempts | Use one run directory per independent problem. For two leads on the same problem, pass `--agents 2`. Each lead or helper keeps one pod for its attempt. |
| CPU and memory | Set `--cpus` and `--memory-mib` per pod within your allocation. |
| Disk | `TAPIS_SCRATCH_MIB` limits writable storage per pod. Allow space on the node to pull and unpack the image too. |
| Concurrent starts | The default is three starts across controllers with the same user cache directory. Set `TAPIS_MAX_STARTING` consistently to change it. Ready pods release their startup slots. |

For a golf run on an imported project, reverify the original solution locally with matching packages before provisioning pods. [Verify a saved candidate](../../../docs/runs.md#verify-a-saved-candidate)

## Test a pod deployment

To test multi-file edits and helper isolation on two real TACC pods, set `TAPIS_TOKEN_FILE`, `IMAGE` and `TAPIS_SCRATCH_MIB` as above. The test uses a scripted model on the controller and saves the pod IDs, verification results and cleanup records under `runs/tapis-lifecycle-*`.

```bash
cargo build --locked --manifest-path harness/Cargo.toml
python3 -m venv .venv
.venv/bin/pip install -r harness/tests/requirements.txt
HARNESS_PACKAGES="$PWD/lean-packages-stable" HARNESS_IMAGE="$IMAGE" \
  HARNESS_TAPIS_TEST_BACKEND="$PWD/scripts/tapis-pod.py" \
  .venv/bin/python harness/tests/lifecycle.py Lifecycle.test_tapis_multi_file_patch_and_helper_handoff -v
```

## Recover an interrupted attempt

Find the pod ID and runtime identity in the attempt’s `tapis/` directory. The controller captures the candidate before deleting the pod, then verifies the host copy against the trusted template. Helpers send their candidate and notes back to their lead through the controller.

| What you see | What to do |
| --- | --- |
| `tapis-unrouted/` | Inspect the first receipt. For a persistent default ingress certificate, Eureka confirms deletion and tries another previously certified pod name within the original startup deadline. A reused name gets fresh SSH keys and a new workspace. |
| `pod_cleanup_deferred` | The candidate was captured. The controller can verify it and retry pod cleanup before exit. A `deleted` marker confirms the pod is gone. |
| Final cleanup error | Use the recorded attempt directory with `scripts/tapis-pod.py delete /path/to/attempt/tapis`. Refresh an expired TACC token before retrying. |
| Controller lost | `TAPIS_TIME_TO_STOP` bounds pod lifetime from startup (default 3600 seconds). Edits still only on the pod can be lost when its ephemeral storage expires. |
