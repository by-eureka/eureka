#!/usr/bin/env python3
"""TACC Pods lifecycle for the Eureka controller. The model never sees these credentials."""
import argparse
import base64
from contextlib import contextmanager
import fcntl
import http.client
import json
import os
from pathlib import Path
import random
import re
import secrets
import subprocess
import ssl
import sys
import tempfile
import time
import urllib.error
import urllib.request

API = "https://tacc.tapis.io/v3/pods"


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


class TransientError(RuntimeError):
    pass


class ConflictError(RuntimeError):
    pass


class IngressCertificateUnavailable(RuntimeError):
    def __init__(self, ident, replacement):
        super().__init__(f"{ident}: public ingress still presents the default certificate")
        self.replacement = replacement


def seconds_left(deadline):
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        raise TimeoutError("Tapis lifecycle deadline exceeded")
    return remaining


def backoff(deadline, delay):
    time.sleep(min(seconds_left(deadline), random.uniform(delay * 0.8, delay * 1.2)))


def certified_names():
    cache = Path(os.getenv("XDG_CACHE_HOME") or Path.home() / ".cache") / "eureka" / "tapis-certificates"
    cache.mkdir(mode=0o700, parents=True, exist_ok=True)
    return cache


def claim_certified_name():
    # Unlink is atomic across controllers sharing this cache. A crash can only lose a name.
    for name in certified_names().iterdir():
        if re.fullmatch(r"eur[0-9a-f]{16}", name.name):
            try:
                name.unlink()
            except FileNotFoundError:
                continue
            return name.name
    return None


@contextmanager
def startup_slot():
    # All harness processes on the controller share these locks. A process exit releases its slot.
    limit = int(os.getenv("TAPIS_MAX_STARTING", "3"))
    if limit < 1:
        raise ValueError("TAPIS_MAX_STARTING must be positive")
    cache = Path(os.getenv("XDG_CACHE_HOME") or Path.home() / ".cache") / "eureka" / "tapis-starts"
    cache.mkdir(mode=0o700, parents=True, exist_ok=True)
    while True:
        for index in range(limit):
            with (cache / str(index)).open("a") as slot:
                try:
                    fcntl.flock(slot, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    continue
                yield
                return
        time.sleep(random.uniform(1, 3))


def request(method, path, payload, timeout):
    token_file = os.getenv("TAPIS_TOKEN_FILE")
    if not token_file:
        raise ValueError("set TAPIS_TOKEN_FILE to a private TACC access token file")
    token = Path(token_file).read_text().strip()
    if not token:
        raise ValueError("empty Tapis token file")
    req = urllib.request.Request(API + path, method=method,
        data=None if payload is None else json.dumps(payload).encode(),
        headers={"X-Tapis-Token": token, "Content-Type": "application/json"})
    try:
        with urllib.request.build_opener(NoRedirect()).open(req, timeout=timeout) as response:
            result = json.load(response)
    except urllib.error.HTTPError as error:
        if error.code == 404 and method in {"GET", "DELETE"}:
            return None
        try:
            detail = str(json.load(error).get("message", "")).replace(token, "[redacted]")
            detail = re.sub(r"eyJ[\w.-]{20,}", "[redacted]", detail)[:450]
        except (ValueError, AttributeError):
            detail = ""
        message = f"Tapis {method} {path}: HTTP {error.code}: {detail}"
        if error.code in {408, 429, 500, 502, 503, 504}:
            raise TransientError(message) from None
        if error.code == 409:
            raise ConflictError(message) from None
        raise RuntimeError(message) from None
    except (urllib.error.URLError, ConnectionError, TimeoutError, http.client.IncompleteRead, json.JSONDecodeError) as error:
        if isinstance(getattr(error, "reason", None), ssl.SSLCertVerificationError):
            raise RuntimeError("Tapis TLS certificate verification failed") from None
        raise TransientError(f"Tapis {method} {path}: {type(error).__name__}") from None
    if result.get("status") != "success":
        raise RuntimeError(f"Tapis {method} {path} failed")
    return result["result"]


HOST_KEY = {"commands": [["cat", "/run/eureka/host.pub"]], "fail_on_non_success": False}


def api(method, path, payload=None, *, deadline):
    delay = 2
    while True:
        try:
            return request(method, path, payload, min(90, seconds_left(deadline)))
        except TransientError:
            if method != "GET" and not (path.endswith("/exec") and payload == HOST_KEY):
                raise
            backoff(deadline, delay)
            delay = min(20, delay * 2)


def owned(row, description):
    if row is not None and row.get("description") != description:
        raise RuntimeError("Tapis pod belongs to another attempt")
    return row


def submit(template, deadline):
    path = "/" + template["pod_id"]
    while True:
        try:
            api("POST", "", template, deadline=deadline)
            return
        except (ConflictError, TransientError):
            # The server can commit a create even when the caller receives a gateway error.
            # Every retry uses the original ID, public key and ownership marker.
            for delay in (2, 5, 12):
                backoff(deadline, delay)
                if owned(api("GET", path, deadline=deadline), template["description"]) is not None:
                    return


def ssh(state, args, *, diagnose_tls=False):
    meta = json.loads((state / "pod.json").read_text())
    host = meta["id"] + ".pods.tacc.tapis.io"
    encoded = base64.b64encode(json.dumps(args).encode()).decode()
    proxy = "openssl s_client -quiet -verify_return_error -verify_hostname %h -servername %h -connect %h:443"
    if not diagnose_tls:
        proxy += " 2>/dev/null"
    cmd = ["ssh", "-F", "/dev/null", "-T", "-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes",
           "-o", "IdentityAgent=none", "-o", "ClearAllForwardings=yes", "-o", "StrictHostKeyChecking=yes",
           "-o", "GlobalKnownHostsFile=/dev/null", "-o", "UserKnownHostsFile=" + str(state / "known_hosts"),
           "-o", "ConnectTimeout=12", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3",
           "-o", "ProxyCommand=" + proxy,
           "-i", str(state / "identity"), "prover@" + host, encoded]
    return cmd


def read_startup_probe(state, argv, timeout):
    # These reads run after staging and use the pinned SSH host key on every connection.
    command = ssh(state, ["exec", *argv])
    deadline = time.monotonic() + timeout
    for attempt in range(3):
        result = subprocess.run(command, capture_output=True, timeout=seconds_left(deadline))
        if result.returncode != 255 or attempt == 2:
            result.check_returncode()
            return result.stdout
        backoff(deadline, 2 ** attempt)


def delete(state):
    with (state / "cleanup.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if (state / "deleted").exists():
            return
        meta = json.loads((state / "pod.json").read_text())
        path = "/" + meta["id"]
        deadline = time.monotonic() + 360
        next_delete = 0
        while True:
            row = owned(api("GET", path, deadline=deadline), meta["description"])
            if row is None:
                # An interrupted create can appear after the first successful lookup.
                if (state / "create-pending").exists():
                    backoff(deadline, 15)
                    if owned(api("GET", path, deadline=deadline), meta["description"]) is not None:
                        continue
                break
            if time.monotonic() >= next_delete:
                try:
                    api("DELETE", path, deadline=deadline)
                except (TransientError, ConflictError):
                    pass  # Look up this same owned pod before retrying a mutation.
                next_delete = time.monotonic() + 30
                continue
            backoff(deadline, 4)
        (state / "identity").unlink(missing_ok=True)
        (state / "deleted").touch()
        if (state / "runtime.json").is_file() and re.fullmatch(r"eur[0-9a-f]{16}", meta["id"]):
            # A new attempt can reuse the public certificate for a deleted pod. It gets new keys.
            try:
                (certified_names() / meta["id"]).touch()
            except OSError as error:
                print(f"Could not cache the deleted pod name: {error}", file=sys.stderr)


def create(state, root, image, memory, cpus):
    deadline = time.monotonic() + int(os.getenv("TAPIS_START_TIMEOUT", "900"))
    if adopt_warm(state, root, image, memory, cpus):
        return
    ident = claim_certified_name() or "eur" + secrets.token_hex(8)
    try:
        create_once(state, root, image, memory, cpus, deadline, ident, allow_replacement=True)
    except IngressCertificateUnavailable as error:
        # Try a previously certified name only after the first pod is gone.
        if not (state / "deleted").is_file() or time.monotonic() >= deadline:
            raise
        state.rename(state.with_name(state.name + "-unrouted"))
        create_once(state, root, image, memory, cpus, deadline, error.replacement, allow_replacement=False)


def stage(state, root, ident, image, expected, started, *, warm):
    """Give a verified pod its attempt's template and record what it runs."""
    # The remote operands are encoded argv. No SSH shell sees model text.
    with tempfile.TemporaryFile() as archive:
        subprocess.run(["tar", "-C", str(root), "--exclude=.lake", "--exclude=.beam", "-cf", "-", "."],
                       stdout=archive, check=True)
        archive.seek(0)
        subprocess.run(ssh(state, ["stage"]), stdin=archive, check=True, timeout=120)
    manifest = read_startup_probe(state, ["cat", "/project/lake-manifest.json"], 20)
    if json.loads(manifest).get("packages") != json.loads((root/"lake-manifest.json").read_text()).get("packages"):
        raise RuntimeError("prepared pod dependencies differ from trusted manifest")
    runtime = read_startup_probe(state, ["/opt/lean/bin/lean-beam", "--version"], 25)
    architecture = read_startup_probe(state, ["uname", "-m"], 25)
    (state / "runtime.json").write_text(json.dumps({
        "pod_id": ident, "status": "AVAILABLE", "image": image, "ready_seconds": round(time.monotonic()-started, 2),
        "compiler": expected.decode(), "beam": runtime.decode().strip(),
        "architecture": architecture.decode().strip(), "warm": warm
    }, indent=2) + "\n")
    print(ident, flush=True)


# -- Warm pods -------------------------------------------------------------------------------
# A pod takes about a minute to schedule and start, and its first import of Mathlib reads
# several gigabytes from a cold disk. With EUREKA_WARM_PODS set to a pool directory kept by
# `tapis-pod.py pool`, an attempt adopts a pod that is already up and has loaded its
# libraries once. A warm pod has its own SSH key pair from the moment it is created, has run
# nothing but the compiler on a fixed input, is adopted by exactly one attempt (an atomic
# rename of its state directory) and is deleted with it, as any attempt's pod is. Without
# EUREKA_WARM_PODS nothing here runs.

WARM_UP = ["/bin/sh", "-c", "cd /project && printf 'import Mathlib\\n' > /tmp/warm.lean && lake env lean /tmp/warm.lean"]


def warm_up(state):
    """Load the prepared libraries once, so their files are in the node's cache."""
    try:
        subprocess.run(ssh(state, ["exec", *WARM_UP]), capture_output=True, timeout=600)
    except subprocess.TimeoutExpired:
        pass  # A pod that is slow to warm is still a pod that is up.


def adopt_warm(state, root, image, memory, cpus):
    """Adopt a matching pod from the warm pool for this attempt. False when there is none."""
    pool = os.getenv("EUREKA_WARM_PODS")
    if not pool:
        return False
    need = int(os.getenv("TAPIS_TIME_TO_STOP", "3600")) + 120
    selector = (root / "lean-toolchain").read_text().strip()
    started = time.monotonic()
    for candidate in sorted((Path(pool) / "ready").glob("*")):
        try:
            meta = json.loads((candidate / "warm.json").read_text())
        except (OSError, ValueError):
            continue
        if ((meta.get("image"), meta.get("memory"), meta.get("cpus"), meta.get("toolchain")) != (image, memory, cpus, selector)
                or meta.get("expires", 0) - time.time() < need):
            continue
        state.parent.mkdir(parents=True, exist_ok=True)
        try:
            os.rename(candidate, state)  # One attempt wins; the others see the directory gone.
        except OSError:
            continue
        try:
            # The pod may have been lost while it waited: look before trusting it.
            test = subprocess.run(ssh(state, ["exec", "/opt/lean/bin/lean", "--githash"]), capture_output=True, timeout=30)
            if test.returncode != 0 or test.stdout.strip().decode() != meta.get("compiler"):
                raise RuntimeError("warm pod no longer answers")
            stage(state, root, meta["pod_id"], image, meta["compiler"].encode(), started, warm=True)
            return True
        except BaseException as error:
            try:
                delete(state)
            except Exception as cleanup:
                print(f"Tapis cleanup pending for {state}: {cleanup}", file=sys.stderr)
            if not isinstance(error, (RuntimeError, subprocess.SubprocessError, OSError)):
                raise
            # Fall back to a fresh pod; keep the failed one's records beside the attempt.
            state.rename(state.with_name(state.name + "-warm-lost"))
    return False


def pool(directory, size, image, memory, cpus, toolchain, idle_seconds):
    """Keep `size` warm pods ready in `directory` while there has been activity (the mtime of
    directory/activity) within `idle_seconds`; none otherwise. Pods near the end of their
    lifetime are replaced. On exit every pod still in the pool is deleted."""
    import shutil
    import signal
    ready, starting = directory / "ready", directory / "starting"
    for folder in (ready, starting):
        folder.mkdir(parents=True, exist_ok=True)
    lifetime = int(os.getenv("TAPIS_WARM_LIFETIME", "21600"))
    keep_for = int(os.getenv("TAPIS_TIME_TO_STOP", "3600")) + 600   # useless to an attempt below this

    def remove(state):
        try:
            if (state / "pod.json").is_file():
                delete(state)
            shutil.rmtree(state, ignore_errors=True)
        except Exception as error:
            print(f"warm pool: could not remove {state.name}: {error}", file=sys.stderr, flush=True)

    def stop(*_):
        raise SystemExit(0)
    signal.signal(signal.SIGTERM, stop)
    for leftover in starting.glob("*"):   # a pool that died while provisioning
        remove(leftover)
    try:
        while True:
            usable = []
            for state in sorted(ready.glob("*")):
                try:
                    meta = json.loads((state / "warm.json").read_text())
                except (OSError, ValueError):
                    continue   # being adopted right now
                if meta.get("expires", 0) - time.time() < keep_for or (meta.get("image"), meta.get("memory"), meta.get("cpus")) != (image, memory, cpus):
                    remove(state)
                else:
                    usable.append(state)
            try:
                active = idle_seconds <= 0 or time.time() - (directory / "activity").stat().st_mtime < idle_seconds
            except OSError:
                active = idle_seconds <= 0
            target = size if active else 0
            for extra in usable[target:]:
                remove(extra)
            if len(usable) < target:
                state = starting / secrets.token_hex(6)
                try:
                    with startup_slot():
                        create_once(state, None, image, memory, cpus, time.monotonic() + int(os.getenv("TAPIS_START_TIMEOUT", "900")),
                                    "eur" + secrets.token_hex(8), allow_replacement=False, toolchain=toolchain, lifetime=lifetime)
                    os.rename(state, ready / state.name)
                    print(f"warm pool: {state.name} ready ({len(usable) + 1} of {target})", flush=True)
                    continue   # top up further without waiting
                except Exception as error:
                    print(f"warm pool: provisioning failed: {error}", file=sys.stderr, flush=True)
                    shutil.rmtree(state, ignore_errors=True)
                    time.sleep(30)
            time.sleep(10)
    finally:
        for state in list(ready.glob("*")) + list(starting.glob("*")):
            remove(state)


def default_ingress_certificate(test):
    return (test is not None and test.returncode == 255
            and b"TRAEFIK DEFAULT CERT" in test.stderr
            and b"self-signed certificate" in test.stderr)


def create_once(state, root, image, memory, cpus, deadline, ident, *, allow_replacement, toolchain=None, lifetime=None):
    # With `root` this is one attempt's pod, staged with its template. Without it (root is
    # None, `toolchain` given) the pod is provisioned for the warm pool: verified, its Lean
    # libraries loaded once, and left for an attempt to adopt.
    if not re.fullmatch(r"debganguly/infinilean:[A-Za-z0-9_.-]+", image) or image.endswith(":latest"):
        raise ValueError("expected a versioned debganguly/infinilean image tag")
    state.mkdir(mode=0o700)
    description = "Eureka attempt " + secrets.token_hex(16)
    (state / "pod.json").write_text(json.dumps({"id": ident, "description": description, "image": image}) + "\n")
    subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-C", "", "-N", "", "-f", str(state/"identity")], check=True)
    key = " ".join((state / "identity.pub").read_text().split()[:2])
    resources = {"cpu_request": cpus, "cpu_limit": cpus, "mem_request": memory, "mem_limit": memory}
    if scratch := os.getenv("TAPIS_SCRATCH_MIB"):
        resources["ephemeral_storage_request"] = int(scratch)
        resources["ephemeral_storage_limit"] = int(scratch)
    template = {"pod_id": ident, "description": description, "image": image,
                "volume_mounts": {"/etc/ssh/eureka_authorized_keys": {
                    "type": "ephemeral", "config_content": "restrict " + key + "\n",
                    "config_permissions": "0444", "config_update_mode": "once"}},
                "resources": resources,
                "networking": {"default": {"protocol": "tcp", "port": 2222}},
                "time_to_stop_default": lifetime or int(os.getenv("TAPIS_TIME_TO_STOP", "3600"))}
    path = "/" + ident
    started = time.monotonic()
    last_status = None
    try:
        seconds_left(deadline)
        pending = state / "create-pending"
        pending.touch()
        submit(template, deadline)
        pending.unlink()
        next_attestation = 0
        missing_since = None
        while time.monotonic() < deadline:
            row = owned(api("GET", path, deadline=deadline), description)
            status = (row or {}).get("status")
            container = (row or {}).get("status_container", {})
            progress = (status, container.get("phase"), container.get("message"))
            if progress != last_status:
                with (state / "startup.jsonl").open("a") as log:
                    log.write(json.dumps(dict(seconds=round(time.monotonic() - started, 2),
                                              status=status, phase=progress[1], message=progress[2])) + "\n")
                last_status = progress
            if status in {"STOPPED", "COMPLETE", "ERROR"}:
                raise RuntimeError(f"{ident} stopped during startup ({status}); see {state}/startup.jsonl")
            if status != "AVAILABLE":
                missing_since = None
            if status == "AVAILABLE":
                # Bootstrap the host key through the authenticated Tapis control plane.
                if time.monotonic() >= next_attestation:
                    result = api("POST", path + "/exec", HOST_KEY, deadline=deadline)
                    output = result.get("execution_results", []) if isinstance(result, dict) else result
                    if output and isinstance(output[0], dict):
                        public = output[0].get("stdout", "").strip().split()
                        if len(public) >= 2 and public[0] == "ssh-ed25519" and re.fullmatch(r"[A-Za-z0-9+/]+=*", public[1]):
                            (state / "known_hosts").write_text(f"{ident}.pods.tacc.tapis.io {public[0]} {public[1]}\n")
                            next_attestation = time.monotonic() + 60
                if (state / "known_hosts").is_file():
                    try:
                        test = subprocess.run(ssh(state, ["exec", "/opt/lean/bin/lean", "--githash"], diagnose_tls=True),
                                              capture_output=True, timeout=min(25, seconds_left(deadline)))
                    except subprocess.TimeoutExpired:
                        test = None
                    if test is not None and test.returncode == 0:
                        break
                    if default_ingress_certificate(test):
                        now = time.monotonic()
                        if missing_since is None:
                            missing_since = now
                        elif allow_replacement and now - missing_since >= 90:
                            replacement = claim_certified_name()
                            if replacement:
                                raise IngressCertificateUnavailable(ident, replacement)
                    else:
                        missing_since = None
            backoff(deadline, 5)
        else:
            raise RuntimeError(f"{ident} exceeded startup deadline; see {state}/startup.jsonl")
        selector = toolchain or (root/"lean-toolchain").read_text().strip()
        expected = subprocess.check_output(["elan", "run", selector, "lean", "--githash"]).strip()
        if not re.fullmatch(rb"[0-9a-f]{40}", expected) or test.stdout.strip() != expected:
            raise RuntimeError("pod and local verifier compiler revisions differ")
        if root is None:
            warm_up(state)
            (state / "warm.json").write_text(json.dumps({
                "pod_id": ident, "image": image, "memory": memory, "cpus": cpus, "toolchain": selector,
                "compiler": expected.decode(), "expires": time.time() + template["time_to_stop_default"] - (time.monotonic() - started),
                "provision_seconds": round(time.monotonic() - started, 2)}) + "\n")
            return
        stage(state, root, ident, image, expected, started, warm=False)
    except BaseException:
        try:
            delete(state)
        except Exception as cleanup:
            print(f"Tapis cleanup pending for {state}: {cleanup}", file=sys.stderr)
        raise


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("action", choices=["create", "exec", "read", "write", "delete", "pool"])
    p.add_argument("state", type=Path)
    p.add_argument("arguments", nargs=argparse.REMAINDER)
    a = p.parse_args()
    state = a.state.resolve()
    if a.action == "create":
        root, image, memory, cpus = a.arguments
        with startup_slot():
            create(state, Path(root), image, int(memory), int(cpus))
    elif a.action == "pool":
        # pool DIRECTORY SIZE IMAGE MEMORY_MIB MILLICPUS TOOLCHAIN [IDLE_SECONDS]
        size, image, memory, cpus, toolchain, *idle = a.arguments
        pool(state, int(size), image, int(memory), int(cpus), toolchain, int(idle[0]) if idle else 0)
    elif a.action == "delete":
        delete(state)
    else:
        args = ssh(state, [a.action, *a.arguments])
        # No provider credentials or SSH agent in the transport child environment.
        os.execvpe(args[0], args, {"PATH": "/usr/bin:/bin", "HOME": str(Path.home()), "LANG": "C.UTF-8"})


if __name__ == "__main__":
    os.umask(0o077)
    main()
