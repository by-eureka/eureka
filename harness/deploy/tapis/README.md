# Run proof attempts on TACC pods

The Rust controller and independent verifier run on the operator's machine. Each lead and each helper gets its own TACC pod. The pod runs the upstream Beam MCP server, shell commands and a private Lean workspace. The controller opens an SSH command channel for each MCP server and keeps it open across tool calls. Tapis routes this SSH transport using a TLS hostname on port 443. The controller learns the fresh SSH host key through the authenticated Tapis control API. Only its per-attempt public key is mounted in the pod.

## Build the worker image

Build a new x86 image from a dev checkout with its pinned submodule. Choose an unused release tag in the allowlisted Docker Hub repository.

```bash
export BEAM_REV="$(git -C lean-beam rev-parse HEAD)"
export IMAGE=debganguly/infinilean:YOUR_NEW_TAG
docker buildx bake -f harness/deploy/tapis/bake.hcl pod --load
docker push "$IMAGE"
```

The build contexts admit only the dev template, the SDK Dockerfile and the pod entrypoint. The worker runs as an unprivileged user and its prepared Lean and Mathlib files are owned by root. Proof commands inherit a syscall filter that prevents opening internet sockets. The optional Docker retrieval network is available with the Docker backend.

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

For independent problems, start one run per template with a distinct output directory. Pass `--agents 2` to give two leads the same problem. Each lead or helper creates a separate pod and uses one pod for its whole attempt, including every Beam call. A helper receives a copy of all its parent's declared proof files and returns its candidate and notes through the controller. Choose concurrency and per-pod `--cpus` and `--memory-mib` for your TACC allocation. Set `TAPIS_SCRATCH_MIB` to request and limit writable ephemeral storage per pod in MiB. TACC's nodes also need room to pull and unpack the image.

## Size a run

The controller admits up to three pod startups at a time across processes sharing the same user cache directory. Ready pods release their startup slots and keep proving concurrently. Set `TAPIS_MAX_STARTING` consistently across those processes to tune admission for your tenant.

TACC issues a public certificate per pod hostname. After deleting a ready pod the controller caches its name for a fresh pod with new SSH keys and workspace. If an available pod persistently presents the ingress controller’s default certificate, Eureka confirms deletion before trying one other previously certified name within the original startup deadline. The first receipt stays in `tapis-unrouted/`.

For a golf run on an imported project, first pass the original solution to `--verify-only` with the matching local image and packages. This catches toolchain and mathlib incompatibilities before provisioning a pod.

## Test a pod deployment

To test multi-file edits and helper isolation on two real TACC pods, set `TAPIS_TOKEN_FILE`, `IMAGE` and `TAPIS_SCRATCH_MIB` as above. The test uses a scripted model on the controller and saves the pod IDs, verification results and cleanup records under `runs/tapis-lifecycle-*`.

```bash
cargo build --locked --manifest-path harness/Cargo.toml
HARNESS_PACKAGES="$PWD/lean-packages-dev" HARNESS_IMAGE="$IMAGE" \
  HARNESS_TAPIS_TEST_BACKEND="$PWD/scripts/tapis-pod.py" \
  python3 harness/tests/lifecycle.py Lifecycle.test_tapis_multi_file_patch_and_helper_handoff -v
```

## Recover an interrupted attempt

Each attempt records its pod ID and runtime identity under its host artifact directory in `tapis/`. The controller captures the candidate, deletes the pod, and verifies the captured bytes against a fresh trusted template. Helpers return their candidate to the lead. If deletion fails after capture, the controller records `pod_cleanup_deferred`, verifies the private host copy, and retries cleanup before the run exits. A `deleted` marker records confirmed absence. A final cleanup failure makes the run exit with an error and leaves the attempt artifacts available for recovery. If the controller is lost, `TAPIS_TIME_TO_STOP` bounds the pod lifetime from startup (default 3600 seconds). Remove an orphan from its recorded attempt directory with `scripts/tapis-pod.py delete /path/to/attempt/tapis`. An expired TACC token must be refreshed for cleanup. A pod timeout or loss of its ephemeral storage can lose edits that have not yet been returned.
