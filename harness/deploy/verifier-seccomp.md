Based on moby/profiles seccomp/default.json at a0fa70805f742f7da15b367770d802ea2a86c68b (Apache-2.0; see SECCOMP-LICENSE).

Only the namespace and mount calls needed by Lake/Bubblewrap are added: clone, unshare, setns, mount, umount2, pivot_root, chroot, sethostname, setdomainname.
The container still drops every capability, uses no-new-privileges, a read-only image, no network,
separate PID namespace, memory/CPU/PID limits, and receives no credentials or Docker socket.
Namespace privilege is confined to new unprivileged user namespaces. AppArmor's default Docker
mount restriction is disabled for verifier containers only; the seccomp allowlist remains enabled.
The verifier also uses `systempaths=unconfined`: masked procfs submounts prevent
unprivileged nested PID namespaces from mounting their own procfs. Verification
rejects UID 0, and all capabilities are dropped. The unprivileged UID cannot write
root-owned kernel control files. Lake creates a separate PID namespace and /proc.
The controller and agent attempts retain Docker's default seccomp and system paths.
