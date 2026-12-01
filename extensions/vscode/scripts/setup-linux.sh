#!/usr/bin/env bash
# User-invoked bootstrap. Never run automatically on extension activation.
# The VS Code task supplies controller-owned paths and the bundled revision lock.
set -euo pipefail
umask 077
install_root= revision= rust_toolchain= lean_toolchain= image= allow_system=false core=false
while [ "$#" -gt 0 ]; do
  case "$1" in
    --root) install_root=$2; shift 2 ;;
    --revision) revision=$2; shift 2 ;;
    --rust) rust_toolchain=$2; shift 2 ;;
    --lean) lean_toolchain=$2; shift 2 ;;
    --image) image=$2; shift 2 ;;
    --core) core=true; shift ;;
    --allow-system) allow_system=true; shift ;;
    *) echo "Unknown setup argument: $1" >&2; exit 1 ;;
  esac
done
[[ "$install_root" = /* && "$revision" =~ ^[0-9a-f]{40}$ && "$rust_toolchain" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && "$lean_toolchain" =~ ^leanprover/lean4:v4\.[0-9]+\.[0-9]+(-rc[0-9]+)?$ && ( "$image" = "eureka-vscode:${revision:0:12}" && "$core" = false || "$image" = "eureka-vscode:${revision:0:12}-core" && "$core" = true ) ]] || { echo 'Invalid managed runtime arguments.' >&2; exit 1; }
[ "$(uname -s)" = Linux ] || { echo 'Run VS Code and this installer directly on your Linux machine.' >&2; exit 1; }
[ "$(id -u)" != 0 ] || { echo 'Run setup as your normal user. Only package and permission steps use sudo.' >&2; exit 1; }
export PATH="${ELAN_HOME:-$HOME/.elan}/bin:${CARGO_HOME:-$HOME/.cargo}/bin:$HOME/.local/bin:$PATH"
if [ -e "$install_root" ] && [ ! -f "$install_root/.eureka-managed" ]; then
  echo 'Refusing to modify an existing unmanaged directory.' >&2; exit 1
fi
mkdir -p "$install_root"
touch "$install_root/.eureka-managed"
command -v flock >/dev/null || { echo 'Install util-linux (flock) before running managed setup.' >&2; exit 20; }
exec 9> "$install_root/.setup-lock"
flock -n 9 || { echo 'Another setup is running.' >&2; exit 1; }
setup_tmp=$(mktemp -d "$install_root/downloads.XXXXXX")
trap 'rm -rf -- "$setup_tmp"' EXIT
stage() { echo; echo "Eureka setup: $1"; }
fail() { echo "$1" >&2; exit "${2:-1}"; }

stage 'Checking system dependencies'
missing=()
for tool in git curl cc make cmake pkg-config python3 zstd bwrap systemd-run; do
  command -v "$tool" >/dev/null || missing+=("$tool")
done
if [ "${#missing[@]}" -gt 0 ]; then
  if [ "$allow_system" != true ]; then fail "Missing system tools: ${missing[*]}. Resume setup with the system-package option, or ask your administrator to install them." 20; fi
  [ -f /etc/os-release ] || fail 'Automatic system-package setup targets Ubuntu 24.04.'
  . /etc/os-release
  [[ "$ID" = ubuntu && "${VERSION_ID:-}" = 24.04 ]] || fail 'Automatic package installation targets Ubuntu 24.04. Install prerequisites with your distribution tools, then resume user-only setup.'
  stage 'Installing missing build and verifier prerequisites (sudo)'
  sudo apt-get update
  sudo apt-get install -y --no-install-recommends build-essential cmake pkg-config git ca-certificates curl python3 zstd bubblewrap dbus-user-session libgmp-dev
fi
systemd-run --user --wait --pipe --quiet true || fail 'A working systemd user session is required. Ask your Linux administrator to enable it, sign in again, then resume setup.' 21
if ! bwrap --unshare-all --ro-bind / / -- true; then
  # Ubuntu 24.04 can restrict unprivileged namespaces through AppArmor. Install
  # a profile for this executable only, never change the global sysctl policy.
  if [ "$allow_system" = true ] && [ -f /etc/os-release ]; then
    . /etc/os-release
    if [[ "$ID" = ubuntu && "${VERSION_ID:-}" = 24.04 ]] && [ "$(command -v bwrap)" = /usr/bin/bwrap ] && [ -x /usr/sbin/apparmor_parser ] && [ ! -e /etc/apparmor.d/bwrap ]; then
      stage 'Installing an executable-scoped Bubblewrap AppArmor policy (sudo)'
      cat > "$setup_tmp/bwrap.apparmor" <<'POLICY'
abi <abi/4.0>,
include <tunables/global>
profile bwrap /usr/bin/bwrap flags=(unconfined) {
  userns,
  include if exists <local/bwrap>
}
POLICY
      sudo install -m 0644 "$setup_tmp/bwrap.apparmor" /etc/apparmor.d/bwrap
      sudo /usr/sbin/apparmor_parser -r /etc/apparmor.d/bwrap
    fi
  fi
  bwrap --unshare-all --ro-bind / / -- true || fail 'Bubblewrap user namespaces are still blocked. Ask your administrator to review the scoped Bubblewrap/AppArmor policy, then resume. Setup will not disable global kernel protections or replace an existing profile.' 22
fi

stage 'Checking Docker and bind-mount permissions'
if ! command -v docker >/dev/null; then
  [ "$allow_system" = true ] || fail 'Docker is missing. Resume with system-package installation enabled, or install Docker using its official instructions.' 20
  . /etc/os-release
  [[ "$ID" = ubuntu && "${VERSION_ID:-}" = 24.04 ]] || fail 'Automatic Docker installation targets Ubuntu 24.04.'
  # Do not replace an existing container runtime or conflicting distribution package.
  for package in docker.io podman-docker containerd runc; do
    if dpkg-query -W -f='${Status}' "$package" 2>/dev/null | grep -q 'install ok installed'; then
      fail "Existing $package installation needs administrator review; setup will not remove it."
    fi
  done
  codename=${UBUNTU_CODENAME:-${VERSION_CODENAME:-}}
  [[ "$codename" =~ ^[a-z0-9]+$ ]] || fail 'Cannot identify the Docker package repository for this distribution.'
  architecture=$(dpkg --print-architecture)
  stage 'Installing Docker from its official apt repository (sudo)'
  curl --proto '=https' --tlsv1.2 --fail --location "https://download.docker.com/linux/$ID/gpg" -o "$setup_tmp/docker.asc"
  sudo install -m 0755 -d /etc/apt/keyrings
  sudo install -m 0644 "$setup_tmp/docker.asc" /etc/apt/keyrings/eureka-docker.asc
  printf 'Types: deb\nURIs: https://download.docker.com/linux/%s\nSuites: %s\nComponents: stable\nArchitectures: %s\nSigned-By: /etc/apt/keyrings/eureka-docker.asc\n' "$ID" "$codename" "$architecture" > "$setup_tmp/eureka-docker.sources"
  sudo install -m 0644 "$setup_tmp/eureka-docker.sources" /etc/apt/sources.list.d/eureka-docker.sources
  sudo apt-get update
  sudo apt-get install -y docker-ce docker-ce-cli containerd.io docker-buildx-plugin
  sudo systemctl start docker
fi
if ! docker info >/dev/null 2>&1; then
  if [ "$allow_system" = true ] && [ -S /var/run/docker.sock ] && [ ! -w /var/run/docker.sock ]; then
    stage 'Granting this user Docker daemon access (sudo)'
    sudo usermod -aG docker "$(id -un)"
    fail 'Docker access is configured. Sign out of Linux, sign back in and reopen VS Code so its process inherits the new group, then run Eureka setup again.' 23
  fi
  fail 'Docker is installed but unavailable to this session. Start it or fix Docker access, reconnect if needed, then resume setup.' 23
fi
# The current harness uses host numeric UIDs with bind mounts. Test that contract
# rather than claiming every rootless/userns-remapped daemon is compatible.
probe="$install_root/permission-probe"
mkdir -p "$probe"
printf 'permission probe\n' > "$probe/input"
docker run --rm --network none --read-only --cap-drop ALL --security-opt no-new-privileges --user "$(id -u):$(id -g)" -v "$probe:/probe:rw" --entrypoint /bin/sh ubuntu:24.04 -c 'cat /probe/input >/dev/null && printf ok > /probe/output' || fail 'Docker cannot access a bind mount using the harness user IDs. Check daemon user namespaces and permissions; setup will not weaken the sandbox.' 24
rm -rf -- "$probe"

source_dir="$install_root/source"
if [ ! -d "$source_dir/.git" ]; then
  [ ! -e "$source_dir" ] || fail 'An incomplete source directory exists. Inspect it before retrying.'
  stage 'Fetching the pinned Eureka harness'
  git init "$setup_tmp/source"
  git -C "$setup_tmp/source" remote add origin https://github.com/by-eureka/eureka.git
  git -C "$setup_tmp/source" fetch --depth=1 origin "$revision"
  git -C "$setup_tmp/source" checkout --detach FETCH_HEAD
  mv "$setup_tmp/source" "$source_dir"
fi
[ "$(git -C "$source_dir" rev-parse HEAD)" = "$revision" ] || fail 'Managed checkout revision changed; refusing to overwrite it.'
[ -z "$(git -C "$source_dir" status --porcelain --untracked-files=no)" ] || fail 'Managed checkout has local edits; refusing to overwrite it.'
git -C "$source_dir" submodule update --init --recursive
[ "$(cat "$source_dir/examples/simple/lean-toolchain")" = "$lean_toolchain" ] || fail 'Bundled Lean lock differs from the fetched harness.'

stage 'Installing user-scoped Rust and the project Lean toolchain'
if ! command -v rustup >/dev/null; then
  curl --proto '=https' --tlsv1.2 --fail --location https://sh.rustup.rs -o "$setup_tmp/rustup-init.sh"
  sh "$setup_tmp/rustup-init.sh" -y --profile minimal --default-toolchain none --no-modify-path
fi
rustup toolchain install "$rust_toolchain" --profile minimal
if ! command -v elan >/dev/null; then
  curl --proto '=https' --tlsv1.2 --fail --location https://raw.githubusercontent.com/leanprover/elan/master/elan-init.sh -o "$setup_tmp/elan-init.sh"
  sh "$setup_tmp/elan-init.sh" -y --default-toolchain none --no-modify-path
fi
elan toolchain install "$lean_toolchain"
stage 'Building the harness'
RUSTUP_TOOLCHAIN="$rust_toolchain" bash "$source_dir/scripts/build.sh"

stage 'Preparing the matching Docker image and dependency snapshot'
if [ -d "$install_root/packages" ]; then
  docker image inspect "$image" >/dev/null || fail 'Prepared packages exist but their image is missing. Preserve this installation and choose a new runtime directory.'
elif [ "$core" = true ]; then
  # Use the installed SDK once as the build context. Beam builds inside the image.
  sdk=$(dirname "$(dirname "$(ELAN_TOOLCHAIN="$lean_toolchain" elan which lean)")")
  git clone --quiet --no-hardlinks "$source_dir/lean-beam" "$setup_tmp/beam"
  git -C "$setup_tmp/beam" checkout --quiet --detach "$(git -C "$source_dir/lean-beam" rev-parse HEAD)"
  docker build --build-context "beam=$setup_tmp/beam" -t "$image" -f - "$sdk" <<'DOCKERFILE'
FROM ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends \
    git cmake make gcc libc6-dev libgmp-dev libuv1t64 python3 ripgrep procps tzdata && rm -rf /var/lib/apt/lists/*
COPY . /opt/lean/
COPY --from=beam . /opt/beam-source/
RUN cmake -DLEAN_PREFIX=/opt/lean -P /opt/beam-source/scripts/build-toolchain.cmake && \
    cmake -DLEAN_PREFIX=/opt/lean -DPREFIX=/opt/lean -P /opt/beam-source/scripts/install-toolchain.cmake && \
    mkdir -p /opt/elan/toolchains && ln -s /opt/lean "/opt/elan/toolchains/leanprover--lean4---v$(/opt/lean/bin/lean --version | sed -E 's/.*version ([^, ]+).*/\1/')"
DOCKERFILE
  mkdir "$install_root/packages"
else
  IMAGE="$image" PACKAGES="$install_root/packages" bash "$source_dir/scripts/setup-runtime.sh"
fi
stage 'Checking the independent verifier without a model API call'
mkdir -p "$install_root/verification-store"
cat > "$install_root/setup-candidate.lean" <<'LEAN'
theorem add_comm_nat (a b : Nat) : a + b = b + a := Nat.add_comm a b

theorem two_mul_eq (n : Nat) : 2 * n = n + n := Nat.two_mul n
LEAN
"$source_dir/harness/target/debug/harness" --template "$source_dir/examples/core" \
  --store "$install_root/verification-store" --packages "$install_root/packages" \
  --verify-only "$install_root/setup-candidate.lean"
# Also compare the runtime compiler with the host verifier before declaring ready.
elan run "$lean_toolchain" lean --githash > "$setup_tmp/host-compiler"
docker run --rm --network none --read-only --cap-drop ALL --security-opt no-new-privileges \
  --entrypoint /opt/lean/bin/lean "$image" --githash > "$setup_tmp/runtime-compiler"
cmp "$setup_tmp/host-compiler" "$setup_tmp/runtime-compiler" || fail 'Runtime and verifier compiler identities differ.'
python3 - "$install_root" "$source_dir" "$image" "$revision" <<'PY'
import json, pathlib, sys
root, source, image, revision = sys.argv[1:]
pathlib.Path(root, 'ready.json').write_text(json.dumps(dict(source=source, packages=str(pathlib.Path(root, 'packages')), image=image, revision=revision)))
PY
stage 'Ready. Return to VS Code and configure your model.'
