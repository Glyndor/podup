# Security model

Runtime privileges, trust boundaries and validation. The [threat model](threat-model.md) maps controls to threats and residual risks. The release trust chain lives in [self-update.md](self-update.md).

## Privilege posture

- podup runs as the invoking user with no capabilities of its own. Engine socket access grants that engine's privileges.
- Rootless operation is a prerequisite, not enforced: uid 0 auto-selects the rootful socket and explicit local paths are accepted. Requested privilege settings are forwarded with warnings.
- podup keeps no persistent state of its own outside the Podman objects it creates and a per-project advisory lock file. Unix locks use a checked absolute `XDG_RUNTIME_DIR/podup`, or `temp_dir()/podup-<euid>` if unset/relative; unsafe absolute paths fail. Windows uses `%TEMP%/podup` without an OS lock. `autostart install` and explicit Quadlet export write requested host files.

## Trust boundaries

| Boundary | Trusted? | Notes |
|----------|----------|-------|
| Podman socket (`PODMAN_SOCKET`/`DOCKER_HOST`) | Trusted, local-only | Whoever can reach it controls the engine; this is the primary boundary. Only `unix://`/`npipe://` are accepted from `--socket`, `PODMAN_SOCKET`, `DOCKER_HOST`, or auto-detection; remote schemes are rejected fail-closed. |
| Compose file and its referenced files | **Trusted input** | Treated like a Makefile (see below). |
| Release artifacts (`podup update`, installer) | Untrusted transport | Binary installs verify a signed manifest and the selected digest against an embedded Ed25519 key; release CI also checks per-asset `.sig` files. The apt bootstrap verifies the keyring package's signature; apt then verifies the signed archive metadata and package hashes. Provenance attestation in the shell installers is defence-in-depth and only runs when a `gh` capable of verifying is present. |
| Container filesystem (e.g. `cp` archives) | Untrusted | Tar extraction refuses path-traversal (zip-slip) entries; the host-side `cp` destination is also walked component by component and any symlink at any component of the path is refused. |
| Network/TLS to GitHub | Untrusted | Integrity comes from signatures, not transport. |

## The ingress policy

A service that declares `x-podup-ingress:` is placed behind a filter podup generates. The filter is the container that faces the network: it holds the published address, reads one policy text, and forwards what the policy allows to the service. It guards that published address and nothing else: a container that shares another network with the service reaches it there without passing the filter, so give the service only the networks its peers need. The networks `ingress-in-<service>` and `ingress-pub-<service>` belong to podup: only the filter and the service, with its own init steps, may join the first, only the filter the second; and a file where another container names one of them, takes the filter's network namespace or names its live network, is refused. A container that takes the network namespace of the service is, for the network, the service: it is behind the filter with it and reaches it without passing through the filter.

The filter does not terminate TLS. Whatever terminates TLS for the published address stands in front of the filter, and the filter stands behind it.

The Quadlet export refuses a project that has a declaration. `generate quadlet` stops with a message that says the service `declares x-podup-ingress, and the policy of its filter is inline content that the Quadlet export does not write yet`, because no unit writes that policy yet. Run the project with `podup up`, or remove the key.

What the filter fixes, and what the operator decides:

- Fixed: the framing rules. A policy cannot change them. A folded header line, a `CONNECT` or a malformed `Host` gets `400`, and an HTTP version the filter does not speak gets `505`.
- The operator's: the hosts the service answers to, the forwarded headers, the upgrades, the limits, the logging and the rules of the pack. Each one has a starting value, listed below, and the policy file can change it.
- The operator's too: every rule of a pack can be excepted by its id, with a reason. `except base.source-map the source map is public` lets that one rule go and leaves the rest in force. `podup config` prints the line with its reason. An `except` that names a rule the policy does not hold is refused.

The policy file starts with the line `podup-ingress 1` and holds at most 65,536 bytes. It has to be a regular file: a link, a pipe or a device is refused. A pack holds at most 65,536 bytes, and the text the filter reads, with its pack and the policy composed together, holds at most 196,608 bytes. A minimal policy that names its host and sets one limit:

```
podup-ingress 1
public-host app.example.com
trusted-proxy 10.0.0.0/8
limit rate 20/m
deny no-admin prefix=/admin
except base.source-map the source map is public
```

A policy must name at least one `public-host`, or write `unlisted-host pass`. Without either, podup refuses the policy with `public-host is missing; name the hosts or write: unlisted-host pass`.

The lines of a policy file are:

- The settings in the table below: `public-host`, `public-port`, `unlisted-host`, `trusted-proxy`, `forwarded`, `forwarded-proto`, `upgrade allow`, `limit`, `client-table-full`, `log`, `log-fields` and `log-failure`. Each one is written at most once, except `public-host`, `public-port`, `trusted-proxy` and `upgrade allow`, which may repeat (up to 256, 32, 64 and 32 lines), and `limit`, which takes each name once.
- `deny ID CLAUSE...` refuses a request when all its clauses match. A clause is `method=`, `path=`, `prefix=`, `suffix=`, `segment=`, `segment-prefix=`, `segment-suffix=` or `last=`, followed by a comma list of values; `header=NAME` or `header=NAME:VALUE`; `form=` with one of `double-slash`, `dot-segment`, `encoded-separator`, `double-encoding`, `encoded-control`, `trailing-dot-space` or `invalid-utf8`; or one of the words `chunked`, `repeated-query` and `upgrade`.
- `strip ID HEADER...` removes headers. `host`, `content-length`, `transfer-encoding` and `connection` cannot be stripped.
- `allow-method ID METHOD[,METHOD...]` refuses every method it does not list.
- `script ID .SUFFIX[,...] PATH...` refuses every script path it does not list.
- `set NAME VALUE...` gives a name a list of values, which a rule reads as `@NAME`.
- `except ID REASON` excepts a rule by its id, with a reason of up to 200 bytes.

The rules read the path of the request. A path that arrives in the query string is forwarded untouched: `GET /foo?/admin` reaches the service as `/foo?/admin`, and no rule sees the `/admin` in it. The only clause that reads the query is `repeated-query`, which refuses a query that names the same key twice. A rule matches when any of three readings of the query repeats a name, with `+` as a space: (a) split on `&`, the name is what stands before the first raw `=` of a pair, decoded; (b) split on `&` and `;`, the same name; (c) split on `&` and `;`, each pair decoded whole first and the name taken before its first `=`. A name with a `[` is a list key: a plain `a` repeats a bracketed name whose text before its first `[` is `a` (`a[]`, `a[0]`), but two bracketed names repeat only when their whole text is equal, because a form sends a list as `a[x]=1&a[y]=2`. So `a=1&a=2`, `a=1;a=2`, `a=1&a%3D2`, `a%3D1&a=2`, `a=1&a[]=2`, `a[]=1&a=2`, `a=1&a%5b%5d=2` and `a[]=1&a[]=2` are refused, while `a=1;b=2`, `note=a;b`, `a[x]=1&a[y]=2` and `a=1%3Ba=2` pass.

The clause has two limits the operator must know. It does not read a separator written as an escape: `%3B` and `%26` are part of a value, as the standard says, so `a=1%3Ba=2` is one pair. And it does not read the names a framework folds in its own way: PHP turns a dot or a space of a name into `_`, so `a.b` and `a_b` are one key there, and `a[]` and `a[0]` end in one slot. Here those are different names, so `a[]=1&a[0]=2` passes, and a service that folds them receives it.

Rule ids are lowercase words with dots and dashes. The prefixes `core.`, `limit.`, `host.`, `upgrade.`, `log.` and `upstream.` are reserved.

The settings and their starting values:

| Setting | Starting value | What switching it off costs |
|---|---|---|
| `public-host NAME` | none; the policy needs one, or `unlisted-host pass` | `unlisted-host pass` turns the host check off: every host is forwarded. Up to 256 hosts. |
| `public-port PORT` | none; up to 32 | A request whose `Host` names a declared port keeps the port upstream, except the default port of the scheme the service reads: under `forwarded rewrite` the one the filter announces, under `forwarded keep` the client's `X-Forwarded-Proto` when it is a single `http` or `https` value passed on as sent, the policy's `forwarded-proto` when the client sent no `X-Forwarded-Proto` line. When lines were sent and none is one such value, the scheme is unknown and a declared port stays in `Host`. Under `forwarded keep` only the hyphen spelling `X-Forwarded-Proto` decides the scheme; `X_Forwarded_Proto` is passed on and decides nothing. Under `unlisted-host pass` the host is not checked, and the port is kept all the same. A port that is not declared is dropped, so a client cannot choose the port of the links the service writes. podup writes a line for the port of the address the filter publishes. |
| `unlisted-host 400`, `403`, `404`, `421` or `pass` | `421` | `pass` forwards a request for a host that was not named. The other values set the status of that refusal. |
| `forwarded rewrite` or `keep` | `rewrite` | `keep` relays the client's forwarded headers unchanged and writes none, so the service reads what the client sent. |
| `forwarded-proto http` or `https` | `https` | Used only by `rewrite`: the scheme written to `X-Forwarded-Proto` for the service, unless a trusted peer sent one. The default writes `https`, so a service published on a clear-HTTP address is told every request was TLS: write `forwarded-proto http` for that case. |
| `trusted-proxy ADDRESS-OR-NETWORK` | none; up to 64 | Without a trusted proxy every client is the peer that opened the connection, so the per-client limits charge one bucket for the whole network. |
| `upgrade allow PROTOCOLS [PREFIX...]` | no line: every upgrade is refused with `403` | Naming a protocol lets that upgrade through, with its bytes relayed. `any` covers every protocol but `h2c`, which has to be named. |
| `limit head-bytes` | 16384 (1024 to 1048576) | `off` leaves the server its hard cap of 1 MiB. A head over the limit is refused with `431`. |
| `limit headers` | 100 (1 to 1024) | More header lines than this are refused with `431`. `off` stops counting them; the head is still held to `head-bytes`. |
| `limit body-bytes` | 1048576 (up to 1 TiB) | A body over the limit is refused with `413`. `off` sets no limit on a request body. |
| `limit response-head-bytes` | 65536 (1024 to 1048576) | The same bound for the answer of the service. `off` leaves the 1 MiB hard cap. |
| `limit connections` | 256 (1 to 65535) | A connection over the limit is refused with `503`. `off` admits every connection, and the filter holds one task for each. |
| `limit rate` | none; `N` requests a second, `N/m` a minute or `N/h` an hour (1 to 100000) | Absent: every request is admitted. A request over the rate is refused with `429`. `limit burst` needs it. |
| `limit client-connections`, `limit client-rate`, `limit client-burst` | none | The limits that name one client, by its address. They are off by default because on a rootless bridge the peer address may be one address for everyone (#1994). |
| `limit client-table` | 4096 (16 to 1048576) | How many clients the filter tracks. |
| `limit client-v6-prefix` | 64 (1 to 128) | How many bits of an IPv6 address name one client. |
| `client-table-full refuse` or `allow` | `refuse` | `refuse` answers a new client that finds no free entry with `503`. `allow` admits it without tracking it. |
| `limit connect-secs`, `head-secs`, `body-idle-secs`, `request-secs`, `response-secs`, `upstream-secs`, `response-idle-secs`, `upgrade-idle-secs`, `upgrade-max-secs` | 10, 10, 30, 300, 3600, 60, 60, 300 and 3600 seconds | Each one bounds one wait: connecting to the service, reading a request head, silence in a body, receiving a request, the whole response, the answer of the service, silence in a response, silence on an upgraded connection, and the life of an upgraded connection. `off` removes that bound. |
| `limit upgrade-hold-bytes` | 4096 (0 to 65536) | The most bytes a client may send ahead of the answer to its upgrade. It cannot be switched off. |
| `log off`, `refused` or `all` | `refused` | `off` writes nothing, so the refusals are invisible. `all` writes every request. |
| `log-fields client,method,host,path` | none | The fields named are added to each log line. `path` is written without the query. |
| `log-failure drop` or `stop` | `drop` | `drop` loses a log line that cannot be written and counts it. `stop` admits no request until a line can be written. |

The connection and rate limits count for the whole service: one filter holds one count of connections and one rate, whoever the visitor is. The per-client limits count per address.

The rules of the baseline pack refuse what a service should never see: a path with two slashes, a dot segment, an encoded separator, a double encoding, an encoded control byte, invalid UTF-8, a segment that ends in a dot or a space, a source map (`.map`), a repository directory (`.git`, `.svn`, `.hg`), a stream of such a directory or of a file (`.git:`, `:$DATA`), and an environment file (`.env`). The same pack strips the vendor headers that carry a client address. Each refusal costs a request that reaches nothing, and each rule can be excepted by its id. The pack claims no Windows reading. It refuses the `:$DATA` and `::$DATA` spellings of a stream (`index.php:$DATA`, `index.php::$DATA`, in any case) and the `.git:`, `.svn:` and `.hg:` ones; it does not cover the `::$$DATA` spelling, a trailing dot before the colon (`.git.:x`), the default stream written with the colon alone (`app.js.map:`), 8.3 short names (`.GIT~1`) or device names. A service that serves files from a Windows folder needs a rule of its own.

The pack is pinned by its digest: a service that names a pack says which version it wants and which digest of it, and podup refuses a pack whose rules do not hash to that digest. The digest of the baseline 1.0.0 is `sha256:6e85cb6fb30d8800f13ab8f13cfe6a82525002b968536cbe4ef797d4d0d3436e`, the sha256 of its rules file. A service that names no pack starts from the baseline podup ships, and `pack: none` starts from nothing. `podup config` prints the pack, the version and the digest in force.

## Compose files are trusted input

A compose file is treated like a Makefile: running podup on one is equivalent to trusting its author. Path-valued keys the spec resolves relative to the compose file (`extends.file`, `env_file`, `label_file`, `include`) may reference paths outside the project directory, including `../`. Do not run podup on a compose file from an untrusted source. `include` accepts an absolute path and uses it as given; there is no containment to rely on.

## Line breaks in a compose file

podup refuses a compose file that has U+0085, U+2028 or U+2029 outside a quoted string. The YAML reader treats them as line breaks, so text that looks like part of a comment or of a value would be read as new lines of the file. Inside single or double quotes they are accepted, and in double quotes they can be written as `\N`, `\L` and `\P`. One quoted case is refused as well: a double-quoted value that uses one of the characters as a line continuation and is converted to a typed value (for example `!!bool`). Write the character as an escape instead, or remove it.

## Container hardening (compose security keys)

The compose keys that constrain a container are translated onto Podman's `SpecGenerator` and take effect on the running container. Everything below remains bounded by the rootless ceiling: a key can only tighten, never widen, what the launching user already has.

A `podup audit` subcommand reads the project the same way `config` does and reports hardening gaps in services, jobs and their `pre_start` steps. See [commands-reference.md](commands-reference.md#audit) for checks and exit codes; `audit` never changes runtime behavior, so it can be added to a CI gate.

- `security_opt` is parsed into the matching SpecGenerator fields:
  - `no-new-privileges` → `no_new_privileges`
  - `seccomp=<profile.json>` (and `seccomp=unconfined`) → `seccomp_profile_path`
  - `apparmor=<profile>` → `apparmor_profile`
  - `label=<opt>` (SELinux user/role/type/level, or `label=disable`) → `selinux_opts`
  - `mask=<paths>` / `unmask=<paths>` → `mask` / `unmask`
- `device_cgroup_rules` entries are parsed and applied as the container's device cgroup rules (a malformed entry is warned about and skipped, not fatal).
- CDI devices (Container Device Interface, e.g. `nvidia.com/gpu=all`) requested under `devices:` are passed through to Podman, which resolves them by name.
- Per-mount hardening (`noexec`, `nosuid` and `nodev`) is carried onto a volume's mount options. The short form spells them as raw mount options (`cache:/app/cache:noexec`); the long form takes them as booleans under `volume:`. See [Per-mount hardening options](docker-migration.md#per-mount-hardening-options-noexec-nosuid-nodev).

A worked example that combines a read-only root, a private FastCGI listener and writable tmpfs and volume paths is in [php-deployment.md](php-deployment.md). It also shows what `noexec` does not stop.

### The hardened profile (`x-podup-profile: hardened`)

A service that declares `x-podup-profile: hardened` gets the keys it leaves out filled with the baseline below. The fill runs once, after every merge, so a value written in any file wins over the profile, and `config`, `up`, `audit` and the Quadlet export all read the same effective values.

| Key | Value | What it does | What it breaks | Override |
|---|---|---|---|---|
| `cap_drop` | `[ALL]` | the container starts with no capability | binding a port below 1024, `chown`, raw sockets | `cap_add:`, or write `cap_drop` yourself |
| `security_opt` | `no-new-privileges:true` appended | setuid binaries cannot regain privileges | a setuid helper that needs to elevate | write the key yourself; the profile does not add it twice |
| `read_only` | `true` | the root filesystem cannot be written | a service that writes to an undeclared path | `read_only: false` |
| `tmpfs` | `/tmp:size=64m,nosuid,nodev` | a writable, size-bounded `/tmp` under the read-only root | more than 64m in `/tmp`; executing from `/tmp` | write `tmpfs:` yourself |
| `pids_limit` | `256` | a runaway loop cannot exhaust the host's process table | a service that forks more than 256 processes | `pids_limit:`, or `deploy.resources.limits.pids` |
| `mem_limit` | `512m` | the service cannot exhaust the host's memory | a service that needs more | `mem_limit:`, or `deploy.resources.limits.memory` |
| `memswap_limit` | the memory limit | the service hits its memory limit instead of paging to disk | a service that needs swap | `memswap_limit:` |
| `cpus` | `1` | one service cannot take every core | a service that needs more than one core | `cpus:`, `cpu_quota:`, `cpuset:`, or `deploy.resources.limits.cpus` |
| `restart` | `on-failure:3` | a service that keeps failing stops after three restarts (four starts) | a service that must come back after more failures or after a clean exit | `restart:`, or `deploy.restart_policy` |
| `init` | `true` | PID 1 reaps orphans and forwards signals | — | `init: false` |

The profile fills only the keys the service leaves out: every explicit value wins, including `false`, an empty list and an unlimited value. `userns_mode` is not one of the keys it fills, so the audit still reports a profiled service under `no_userns` until the file sets it. The profile requires the service to name its networks and refuses the synthesized `default` one, because a service on `default` reaches the host as an unprofiled one does; `network_mode: none` is accepted, any other `network_mode` is refused. A service that mounts a volume of its own on `/tmp` gets no `tmpfs`, so the mount and the tmpfs do not fight over the same path. A job runs to completion and a `pre_start` step runs once, so neither is ever restarted and the profile gives a job no restart policy at all. `podup config` prints one line per key the profile filled, so the effective values can be read before the stack starts. The limits are a starting point, not a sizing: 512 MB of memory, one CPU and 256 processes fit a small service, and a database or a Java service needs to declare more. Two keys the profile leaves to the operator are `user:` and `healthcheck:`, whose values belong to the image; a profiled service that leaves either out is reported by the audit under `profile_no_user` and `profile_no_healthcheck` (see [the audit checks](commands-reference.md#audit)). A value that is blank (`mem_limit: ""`, `cpus: "  "`, `user: ""`) counts as absent: the profile fills `mem_limit` and `cpus`, and the swap follows the limit it filled. A declared `cpu_quota:` or `deploy.resources.limits.cpus:` is a CPU limit the profile does not add to, and a declared `deploy.restart_policy:` is a restart the profile does not add to. `healthcheck: {disable: true}` and `healthcheck: {test: ["NONE"]}` detect nothing, the engine disables both, so the audit reports them as no healthcheck. `no-new-privileges:false` (either separator) is a value the file wrote: the profile leaves it as written, does not record it as filled, and the audit reports it under `no_new_privileges_off`.

## Secret and config handling

- `secrets:`/`configs:` sourced from inline `content:` or `environment:`, and from a `file:` path, are created as Podman-native secrets over the libpod API (under a project-scoped name) and injected into the container; podup writes no secret material to a host directory. They persist until replaced on a later `up`, and are best-effort removed on `podup down`. A later `up` leaves a secret that already holds the same content in place. To replace one it reads the content it has (the inspect asks for it with `showsecret`), removes it, creates the new one and, if that fails, puts the previous content back; content the API cannot return byte for byte (it carries it as text, so bytes that are not UTF-8 are lost on the way, and so is a content that holds U+FFFD itself), and a secret in that case, or one whose Podman cannot be reached after the removal, has to be created by running `up` again.
- `external: true` secrets/configs are injected as Podman-native secrets (pre-flighted for existence), pointing at a pre-existing `podman secret`.
- A `file:` source is read at `up` time and its bytes become the secret. With no `mode:` given the secret is mounted with the host file's own permission bits.
- File bytes are copied at `up`. Editing the source does not update a running container; recreate it after rotation.
- Dangerous secret file modes (setuid/setgid/sticky/executable) are rejected.
- The `config` subcommand redacts inline `content:` secrets before printing.

## Logging and information disclosure

- Default logging omits secret values. `RUST_LOG=debug` may expose environment values and resolved paths; use a trusted log sink.
- podup writes no secret material to its own persistent state.

The ingress filter always removes the response headers that name the software and its version (`Server`, `X-Powered-By` and the other names listed in [the ingress guide](ingress.md)). This is not a setting. It hides the software name from outside readers; it does not make the software safer, so keeping it updated remains the real defence.

## Memory safety

The crate forbids `unsafe` by default (`#![deny(unsafe_code)]`). The few unavoidable FFI calls (rootless uid/gid lookups, `flock`, `stat`) are isolated, individually justified with safety comments, and unit-tested.

## Supply chain

- Dependencies are pinned in `Cargo.lock`; `cargo deny` enforces a license allowlist and bans yanked crates, and `cargo audit` runs daily in CI.
- No third-party CI actions are used, only GitHub-owned (SHA-pinned) actions.
- Releases are Ed25519-signed and carry GitHub build-provenance attestations; a CycloneDX SBOM and third-party license attribution are published with each release. Verification steps are in self-update.md.
- Release CI verifies Linux, Windows and macOS hardening before signing. Detailed gates live in threat-model.md; offline packaging stays in the Debian packaging and self-update guides.
- The Debian package can be built fully offline from a vendored crate tree, for air-gapped/classified environments.
- **Image signatures are the host's policy, and podup inherits it.** Every pull podup asks for is performed by libpod, which applies the host's image signature policy (system-wide in `/etc/containers/`, per user in `~/.config/containers/`) and the registry configuration under `registries.d`. The on-disk filename and the JSON shape are libpod configuration; podup does not read them directly. For services without `build:`, `x-podman-autoupdate: registry` pulls on `up` unless `--pull` overrides it. Host signature policy applies to those pulls. Measured on Podman 5.7.0 with a `reject` rule scoped to one repository, 2026-09-03: `up` fails at the pull with libpod's own message, `Source image rejected: Running image docker://... is rejected by policy.`, and creates no container. An example rule (replace placeholders with the host's real values):

```json
{
  "default": [{ "type": "reject" }],
  "transports": {
    "docker": {
      "registry.example.com": [{
        "type": "sigstoreSigned",
        "keyPath": "/etc/containers/keys/registry.example.com.pub",
        "signedIdentity": { "type": "matchRepository" }
      }]
    }
  }
}
```

## Self-update

Release verification, key rotation, installer errors and offline checks are in self-update.md.

## What podup validates before calling libpod

podup validates selected fields before calling libpod; other fields rely on libpod validation.

- Names: Podman object-name pattern; project names have stricter lowercase/length checks.
- URL segments: encoded before requests.
- Quadlet values: escaped, arguments quoted and output filenames checked. `environment:` values go to a private env file that the unit names, so they are not on the `podman run` command line; a value the file cannot carry stays in the unit and is reported.
- Signals: resolved to numeric libpod values.
- Pull policy: unknown values rejected.
- Shutdown timeout: nonnegative i32 seconds, otherwise rejected.

## What podup does not defend

podup is not a sandbox. The points below are documented limits an operator or auditor must know about.

- A compose file that asks for a privilege podup has no policy on. A `cap_add: [SYS_ADMIN]`, `pid: host`, `network_mode: host`, or `runtime: /path/to/binary` is forwarded to libpod as-is. podup emits a `tracing::warn!` per active host-binding / privilege-escalation mode (`network_mode: host`, `privileged: true`, `pid`/`ipc`/`uts`/`cgroup`/`userns_mode: host`, and the `container:<id>` namespace-sharing form). The `config` command surfaces the same modes at default log level. The actual gate is libpod's own validator.
- Compose-sourced paths are unconfined by design. `label_file`, `env_file`, `extends.file`, `include`, `secrets.file`, `build.context`, and the bind sources in `volumes:` accept `../` and absolute paths; the spec treats them as trusted operator input.
- Inline-secret `file:` sources have a point-in-time lifetime. The bytes are read at `up`, copied into a Podman-native secret, persist until replaced on a later `up` or removed on a `down`.
- Two `podup` invocations on Windows are not serialised. The per-project advisory lock is taken with `flock` on Unix; on Windows no OS lock is held.

## What the live integration lane validates

The `podman-lane` workflow runs the integration suite as a rootless user in two places. A pull request and the merge queue run it on the runner against the Podman that apt.glyndor.net serves, and skip it for changes that cannot affect runtime behaviour. The schedule and a manual dispatch boot a Fedora rawhide qemu VM in the runner with full systemd, which carries the newest Podman; the schedule also runs the runner leg once a day. The lane's `Supported Podman majors` check is **required**. The `.github/podman_lane/known-failures-<major>` file for the Podman major the VM booted classifies the failures the lane still sees; any test that fails without appearing on that list is reported as an unexpected regression.

Unit/mocked tests cannot establish every libpod behavior; live tests and fuzzing add evidence, not exhaustive coverage.

## Reporting

Report vulnerabilities privately via the repository's **Security tab → Report a vulnerability** (never a public issue). See the organization [security policy](https://github.com/Glyndor/.github/blob/main/SECURITY.md) for response targets.
