# Command reference, continued

[Lifecycle and container commands](commands.md).

## Images

### `pull [SERVICE...]`
Pull images for the named services, or all services if none are given.

| Flag | Description | Default |
|---|---|---|
| `-q, --quiet` | Suppress image-pull progress output. | off |
| `--ignore-pull-failures` | Continue pulling the remaining services after a failure. | off |
| `--include-deps` | Also pull images for the named services' `depends_on` services. | off |
| `--ignore-buildable` | Skip services that declare a `build:` section, even when they also set `image:`. | off |
| `--policy <POLICY>` | Pull policy, overriding per-service `pull_policy`: `always`, `missing`, `never`, `newer`, `build`. | per service; an unset or `missing` policy still asks the registry, except for a service that builds its own image |

Service `pull_policy` values `daily`, `weekly`, `every_<n>[wdhms]` and the podup extension `refresh` map to `newer`, including Quadlet `Pull=newer`. Podup checks the registry and keeps the local image when current, potentially using more network than the interval implies. It emits one warning per service: `pull_policy "<value>" is treated as "newer": podup does not track when an image was last pulled`.

Warnings name the effective policy after an engine override. Fixed overrides, and `x-podman-autoupdate: registry` on `pull` and `up`, suppress the time-policy warning; `config` and `generate quadlet` still emit it for such a service. Build services use or build their local image. In the `generate quadlet` export every service keeps its own policy (`Pull=newer` for `daily`) and a time-based one warns, a service with a `build:` included; `Pull=never` without that warning is what `autostart install --mode quadlet` writes for a service with a `build:`.

The podup extension `pull_refresh_after` is an optional string, validated and otherwise unused, with no extra warning for `refresh` and no warning under fixed policies. The accepted grammar is `([0-9]+[wdhms])+`, or `every_([0-9]+[wdhms])+` for a policy, using ASCII digits and lowercase units with a checked total of at most 4294967295 seconds. Empty numbers, malformed values, fractions, subsecond units, signs, whitespace and overflow are refused with the service, value and accepted values. `up`, `run`, `create`, `pull`, `build`, standalone `watch`, watch rebuilds and pod recreation validate before mutation; `config` and the Quadlet export gate validate too. `config --no-interpolate` validates `pull_refresh_after` strictly and refuses unresolved variables in it; a `pull_policy` that still holds a placeholder is accepted and printed as written. CLI policy options retain the fixed choices in the table above.


### `push [SERVICE...]`
Push each service's `image:` and each `build.tags` entry to its registry. A service without `image:` pushes its `build.tags` only, and each of those names must already be built: a missing one stops the push with an error that names `podup build SERVICE` as the step to run first, even with `--ignore-push-failures`. Credentials come from Podman's auth file (`podman login`).

| Flag | Description | Default |
|---|---|---|
| `-q, --quiet` | Suppress the push progress output. | off |
| `--ignore-push-failures` | Continue after a failure. | off |
| `--tls-verify <BOOL>` | Verify the registry TLS cert; `false` allows an insecure/HTTP registry. | Podman default |

### `commit <SERVICE> <IMAGE>`
Commit a service container's current state to a new image reference.

| Flag | Description | Default |
|---|---|---|
| `--index <N>` | Select a replica (1-based) of a scaled service. | 1 |
| `-m, --message <MSG>` | Commit message recorded on the image. The image is written in the docker format, the only one that records a message. An empty message counts as none. | none |
| `--format <FORMAT>` | Image format, `oci` or `docker`. With `--message` it defaults to `docker`; `--format oci` with `--message` is refused before Podman is called. | Podman's default (`oci`) |
| `-a, --author <AUTHOR>` | Author recorded on the image. | none |
| `-c, --change <INSTRUCTION>` | Apply a Dockerfile instruction to the created image. Repeatable. | none |
| `-p, --pause [<BOOL>]` | Pause the container during commit for a consistent snapshot. `--pause=false` snapshots it live. | **on** |

## Generate

### `generate quadlet`
Translate the compose file into Podman Quadlet unit files: one `.container` per service plus `.network` and `.volume` units. `gen` is an alias.

The values of `environment:` are not written into the `.container` unit, because Quadlet puts `Environment=KEY=VALUE` on the `podman run` command line, which other users of the host can read where process listings are open to them. They go to `<project>-<service>.podup.env`, which the unit names with `EnvironmentFile=` after the service's own `env_file:` entries, so `environment:` still wins. With `-o` the file is written like the units, readable by its owner alone, and has to be kept next to them. `podman --env-file` has no quoting, so a value with a line break or another control character (a tab is fine), a name that starts with `#` or a blank, and a line of 64 KiB or more stay in the unit as `Environment=`; the export names each such variable in a warning.

Exported build services use sibling `.build` units. Settings Quadlet has a key for are written as that key; the few it has none for (the CPU limits, `privileged`, a bare `environment:` key, which gets `--unsetenv`, the pod `--share`, and most `build:` flags) are written as equivalent `PodmanArgs=` flags.

The `.build` unit carries the compose `build:` fields. `context` and `dockerfile` become `SetWorkingDirectory=` and `File=`, `target` becomes `Target=`, `network` becomes `Network=`, `labels` become `Label=`, `args` become `BuildArg=`, `tags` become extra `ImageTag=` lines, `pull` becomes `Pull=`, `platforms` become `Arch=` and `Variant=` (the section carries one pair, so only the first platform is exported), and `secrets` become `Secret=` (a top-level secret with a `file:` source, which is what `podman build --secret` reads). The fields with no `[Build]` key of their own travel as `PodmanArgs=` flags: `cache_from` and `cache_to` (with `--layers`, which buildah requires before it honours them), `no_cache`, `shm_size`, `extra_hosts`, `additional_contexts`, `ssh`, `ulimits` and `isolation`. The remaining ones (`privileged`, `entitlements`, `provenance`, `sbom`) are reported, like every other field the export cannot carry. `podman build` has no flag for the first three, and its `--sbom` needs a scanner preset and an output destination that the compose file does not name.

The `.volume` unit writes `driver_opts` as the keys Quadlet has: `o` becomes `Options=`, and `device` and `type` become `Device=` and `Type=`. Under `driver: image` the option `image` becomes `Image=`, which the generator requires: a `Driver=image` unit with no `Image=` is dropped, so the export reports a volume that has the driver and no `driver_opts.image`.

A value the flag cannot take is reported instead of being passed through: an `additional_contexts` entry that names a service (`service:other`) instead of pointing at a path or a URL, a `ulimits` name outside the Linux rlimit set, an `isolation` that is not one of the buildah isolation types (`oci`, `rootless`, `chroot`), and a `secrets` entry whose id or path holds a comma (the `Secret=` value is a comma-separated option list).

The `.container` unit carries `ipc:`, `pid:`, `uts:` and `cgroup:` as `PodmanArgs=--ipc=`, `--pid=`, `--uts=` and `--cgroupns=`; a `service:` donor adds `Requires=`, and a `host:` or `container:` mode warns because it gives up isolation. `runtime`, `platform` and `gpus` are carried too, and `label_file` becomes `Label=` lines. Validation refuses what Quadlet cannot express: a `service:` namespace donor that is not in the project, or that is a job for `ipc:` or `pid:` (a job's container is not a namespace donor), a `hostname:` with a `uts:` other than `private` (Podman allows a custom hostname only in a private UTS namespace), an `image:` that ends in `.build` or `.image` and has no `build:` (Quadlet reads it as a reference to a unit, not a registry name), a secret whose name, `target`, `uid` or `gid` has a comma, an equals sign or a control character (`Secret=` would split in the wrong place), and a long-form mount whose `source:` or `target:` contains a colon, which `Volume=source:target` would split in the wrong place; `up` is not affected by the last one.

The per-network `interface_name`, `driver_opts` and `priority` of a service outside a pod are written on its `Network=` lines (see the notes under `networks` in the Docker migration guide); `link_local_ips` has no Quadlet form and is reported by `up` and by the export alike.

Secrets and configs. A container that mounts one gets `Secret=<project>_secret_<name>,target=<name>` (a config: `<project>_config_<name>,type=mount,target=/<name>`, with the `target`, `uid`, `gid` and `mode` the service gives it), the names `up` uses, so a secret is mounted under its compose name even when the Podman name differs. The units `autostart --mode quadlet` installs give a `file:` secret the same mode. Quadlet has no unit that creates a Podman secret, so the export writes one plain systemd unit for the project, `<project>-podup-secrets.service` (`Type=oneshot`, `RemainAfterExit=yes`), with one `podman secret create --replace` for each secret or config whose source is a `file:`. The unit holds the absolute path of the file, resolved when the units are generated, so moving the project means generating them again; Podman reads the file when the unit starts, so a rotated file is picked up on the next start. Each command is one fixed script run by `/bin/sh -c`, with the secret's name, the project and the path as arguments, and `podman` found through `/usr/bin/env`, so it depends on the `PATH` of the user manager as much as the units Quadlet writes do. Like `up`, it replaces a secret of that name only when the secret does not exist or carries `podup.project=<project>`; any other secret, or one with no label, makes the unit fail and is left as it was.

The mode a container sees is the one `up` gives it. `up` mounts a file with the permission bits the host file has (measured on Podman 6.2.0: a 0600 file is 0600, a 0640 file 0640, and `Secret=` with no `mode=` would give 0444), so the export reads the bits when it generates the units and writes them as `mode=`, unless the service gives a `mode:`. The mode is the one the file had then, and the command compares it with the file's mode when it starts: a file whose mode is any other, more open or more closed, makes the unit fail and creates nothing, because the container is given the recorded mode and `up` would give it the file's. Generating the units again takes the mode the file has at that moment. A file that cannot be read when the units are generated is mounted with 0400 and the export says so. A file with an execute, setuid, setgid or sticky bit is not exported: `up` mounts such a file without those bits (measured on Podman 6.2.0: 0700 is mounted as 0600, 0755 as 0644, and 4644, 2644 and 1644 as 0644), and the export refuses it instead of trimming it, a difference in favour of the safe side. The message names the file and the mode, and says to change it and generate the units again; it prints a `chmod` command only for a path made of letters, digits and `._/@+-`, and shows any other path without one. A mode of 0666 is exported as it is, as `up` mounts it. Every container that mounts one of them has `Requires=` and `After=` on the unit: if a file is missing or cannot be read the unit fails and those containers do not start. The file must be a regular file and not a link: `up` refuses a link, a directory, a pipe and a device at the path (links in the directories above it are followed), and the export refuses them when it generates the units, and the command when it starts. The command opens the file once, checks that the open file is a regular file and the one the path names, compares the mode on the open file, and makes the secret from that descriptor, so a file changed for another while the command runs is not read; the unit has `TimeoutStartSec=120`, because a path turned into a pipe after it was checked would make the open wait for a writer. `generate quadlet` fails before writing any unit for a `file:` source that `up` would refuse (a link, a directory, a pipe, a mode with an execute bit, a name Podman cannot carry, two sources); where the units are generated without that check, the unit holds a command for the name that fails, the container requires the unit and is given `mode=400`, so it does not start. A job with a schedule is written by the same code as a service, and what it mounts is created by the same unit. A definition that gives more than one of `file`, `environment` and `content` is refused, since the Compose Specification allows one and `up` would take `content` first, then `environment`, then `file`. A path is written as one quoted word with `%`, `$`, quotes and backslashes made literal, and a path with a control character is not exported. Like the timers of a job, the unit is not read by Quadlet: copy it to `~/.config/systemd/user` (or to the directory your units live in) and run `systemctl --user daemon-reload`. A secret or config whose source is `environment:` or inline `content:` is not exported, because its value would end up in a unit; the export says the exact `podman secret create` command to run, without the value, and the container still names the secret, so it does not start until the secret exists. An `external:` one is the operator's, as under `up`.

`links: [target:alias]` is carried the way `up` carries it: the unit of `target` gets `alias` as one more name on each network that `target` and the linking service (or job) both join, written on that network's `Network=` line (`Network=<project>-<network>.network:alias=target,alias=alias`). Every container on those networks resolves it, not only the linking one, and the export says so for each link. A link whose services share no network, or whose target is not a service of the file, adds nothing and is reported; inside a pod the per-network aliases are not written, and `links` is reported as skipped.

The export reports every compose field it cannot carry and skips it: `tty`, `stdin_open`, `blkio_config`, `device_cgroup_rules`, `storage_opt`, `external_links`, `domainname`, `cpu_rt_runtime`, `cpu_rt_period`, `cpu_count`, `cpu_percent`, `attach`, `develop`, `credential_spec`, `isolation`, `provider`, `use_api_socket`, `mac_address`, `cgroup_parent`, `configs`, `volumes_from`, `profiles`, `pre_start`, `post_start` and `pre_stop`. A `scale:` above one replica is ignored because Quadlet emits one container per service. A service scaled to zero (`scale: 0` or `deploy.replicas: 0`) gets no unit, no env file and no build unit, and the export warns naming it; a service that depends on it gets no ordering towards it, and the export warns naming both. A job is exported whatever its `scale:` is, since its timer starts it, so a job that depends on another job gets the ordering towards it and no warning, even when that job's service says `scale: 0`. A job whose `network_mode: service:<job>` names another job gets the `Network=` line for that job's unit and the ordering towards it, whatever that job's `scale:` is. An autostart install retires the units that an earlier install wrote for such a service.

Three more cases are reported and not carried: a `network_mode` other than `host`, `none`, `pasta`, `slirp4netns`, `service:<name>` and `container:<name>`; an `env_file` entry marked `required: false`, since `podman run --env-file` is fatal on a missing file; and a `depends_on` condition Quadlet cannot enforce, which is `service_healthy` on a service with no healthcheck and `service_completed_successfully`. Start ordering is still written for them.

In pod mode, most shared-field warnings use `x-podman-pod: <field>: <reason>; the value stays on each container`. Reasons include service disagreement, empty or blank DNS entries, and static pod addresses without exactly one declared network. `shm_size` is different: its warning uses `x-podman-pod: shm_size: services disagree; the pod uses <bytes> bytes (<services>)`, because the largest declared size still moves to the pod. See the [pod field mapping](docker-migration.md#pod-mode-x-podman-pod-true).

| Flag | Description | Default |
|---|---|---|
| `-o, --output <DIR>` | Directory to write the unit files into. Omit to print to stdout. | stdout |

```bash
podup generate quadlet -o ~/.config/containers/systemd
```

Quadlet units are consumed by systemd, so they only run on Linux.

#### Jobs in `generate quadlet`

A job with at least one exportable `schedule` entry gets `<project>-<job>.container` and one `<project>-<job>-<n>.timer` per entry (`n` counts from 1, in the order of the list). The container is written by the code that writes a service's unit, so `command`, `environment`, volumes and limits come out the same. It is `Type=oneshot`, has no `Restart=` (a set restart policy is reported) and no `[Install]` section: the timer starts it. A job with only `manual` writes nothing and is reported once. A `depends_on` towards a service or towards a job that is exported becomes `After=` and `Requires=`/`Wants=`; towards a job without a unit it is dropped with a warning only when the entry has `required: false`. A required dependency (the default) on a job that has no unit blocks the dependent: it is not exported and each of its entries is reported, because the timer could run it without the dependency having run. The block repeats up a chain of dependencies. `autostart` installs services only.

Quadlet only turns its own unit types into services and ignores `.timer` files. Copy the timers to the systemd unit directory (`~/.config/systemd/user`), run `systemctl --user daemon-reload` and `systemctl --user enable --now <name>.timer`. The `.container` stays with the other Quadlet units.

| Schedule key | Becomes |
|---|---|
| `cron` | `OnCalendar=`, for the subset in [Jobs and schedules](docker-migration.md#jobs-and-schedules) |
| `timezone` | a suffix of `OnCalendar=` when it is `UTC`, `GMT` or an `Area/Location` name (letters, digits and `_ + - /`, at most 64 bytes, no `..`); absent means the host zone |
| `missed_fires` | `Persistent=true` for `one` (the default), `Persistent=false` for `skip` |
| `concurrency` | `forbid` is how a systemd timer behaves; `queue` has no timer form and the entry is not exported |

Every timer sets `AccuracySec=1s`, because systemd otherwise spreads a timer by up to a minute. A job whose `container_name` is also used by another generated unit is not exported: the timer starts it with `--replace` and would remove that container. Around daylight saving changes systemd does not behave like cron (a run set for the skipped spring hour does not happen that day), so each job exported with the host zone or a zone with summer time gets one warning; see [Jobs and schedules](docker-migration.md#jobs-and-schedules).

Removing a `schedule` entry and generating again does not delete the old `<project>-<job>-<n>.timer`. If it was installed it keeps firing. With `-o`, `generate quadlet` warns about each timer in the directory that carries this project's marker and is not generated now; disable it with `systemctl --user disable --now <name>.timer` and delete the file.

Each entry that is not exported gets a warning that names the job, the position and the reason, and no unit. With `x-podman-pod: true` no job is exported, because a job is not part of the pod.

### `cp` names on Windows
A container-to-host `cp` on Windows refuses an archive entry it cannot write under its own name, names it in the error and writes nothing for it, so no data is hidden in another file. The copy then exits with an error. A name is refused when a part of its path:

- contains one of `: < > " | ? * \` or a control character, so `app.log:notes` and `C:x` are refused;
- ends in a dot or a space;
- is a reserved device name, `CON`, `PRN`, `AUX`, `NUL`, `COM0` to `COM9` or `LPT0` to `LPT9`, with or without an extension.

Two names that differ only in case are one file on Windows, so the second one is refused. Nothing is renamed. A single file copied to a name you choose (`podup cp app:/dir/a:b out.txt`) is not affected, because the name in the container is not used. Linux and macOS copy all of these names as before.

## Watch

### `watch`
Watch for file changes and react per each service's `develop.watch` rules. (`up --watch` does the same after starting the stack.) Actions: `sync`, `rebuild`, `restart`, `sync+restart`, `sync+exec`.

Every rule that watches a changed path runs, so two services watching the same directory each get their own copy of the change. The action runs once per container per batch of changes, so a scaled service gets it on every running replica that exists when the watch starts. A rebuild or restart takes the project lock for its own duration, so it waits for a `down` or `up` running in another terminal; a whole `up --watch` session holds that lock until it ends, so while one runs, a standalone watch handles no change, sync rules included. When the lock cannot be taken, for example because the runtime directory is not private, the action runs without it, with one warning. A restart uses the service's own `stop_grace_period`.

A rebuild recreates the container the way `up` does: the service's `pre_start` steps run before it exists and its `post_start` hooks run inside it once it is up. A rebuild takes the running replicas that exist when it runs, so a replica started after the watch began is rebuilt too. A stopped replica is not recreated: when every replica of the service is stopped, the rebuild recreates none of them and its warning names them as left with the old image.

Patterns use `.dockerignore` syntax. Context ignore files match paths relative to the build context. A context ignore file that is a link is followed when it resolves inside the context, as `build` follows it. A link that leaves the context, is broken or names a directory is an error for `build`; `watch` passes over that name and reads the next one (`.dockerignore` after a `.containerignore` of that kind), and reads no patterns when no name is left. Rule include/ignore patterns match relative to the rule's path, with last match winning. Legacy project-relative patterns may apply when no rule pattern matches, with a warning; fallback never overrides a re-include.

Sync copies paths that exist and removes deleted ones, a deleted directory with the entries under it; watching starts before initial sync. Copies into a writable bind of the watched path are skipped with a warning, while more-specific mounts and restart/exec actions still apply. Symlinks remain links, and the watch does not follow them: a change made through a symlinked directory inside the watched tree is not seen. A path reached through a link in one of its parent directories is not synced, with one warning per rule. A single-file rule watches the directory that holds the file, so an editor that saves by renaming a new file over it keeps the rule working. After a queue overflow, the files the rule uploaded and that are gone from the host are removed from the container; the record of uploads is bounded, and a rule whose record is full is named in the warning. A recursive removal is refused when a `volumes_from` reference does not resolve to a service of the file, since that service may bring a bind mount under the directory. File-to-directory replacements remain directories.

On queue overflow, watch resyncs `initial_sync` rules and warns about work it could not replay. Save those files again to retry.

## Maintenance

### `config`
Print the resolved compose file (after substitution, extends, include, and `env_file`). `convert` is an alias.

`config` folds `env_file` into `environment`. Later files win; `environment` overrides them. Bare keys remain valueless for host inheritance.

| Flag | Description | Default |
|---|---|---|
| `--format <FMT>` | `yaml` or `json`. | `yaml` |
| `--services` | List service names, one per line. | off |
| `--volumes` | List the named volumes a service mounts, one per line; a declared volume no service uses is not listed. | off |
| `--networks` | List the networks a service attaches to, one per line; `default` appears when a service uses the implicit network, and a declared network no service uses is not listed. | off |
| `--images` | List the images services use, one per line. A service with `build:` and no `image:` lists the `<project>-<service>:latest` its build produces, not its `build.tags`. | off |
| `--profiles` | List the profiles the file declares, one per line. | off |
| `--hash <SERVICES>` | Print a stable per-service config hash for the given comma-separated services, or `'*'` for all. | none |
| `--no-normalize` | Accepted for compatibility; `config` always emits the normalized form. | off |
| `-q, --quiet` | Only validate; print nothing. | off |
| `--no-interpolate` | Leave `${VAR}` placeholders literal. A `networks:` or `volumes:` value that still holds a placeholder is not checked against the declared names; a `ports:` entry that holds one is checked only in the port numbers it writes out. A `pull_policy:` that still holds a placeholder is not checked, and `pull_refresh_after` still requires a valid value. | off |
| `--resolve-image-digests` | Rewrite each service `image:` to its registry digest. | off |

`config --resolve-image-digests` and `autostart uninstall --purge` also contact Podman.

### `audit`
Print one row per container listing every hardening gap the compose file leaves open. Read-only; never contacts Podman or changes runtime behavior.

Services and jobs are audited, along with each `pre_start` step. An init step is reported under `<name>/pre_start[i]`, so a step that asks for `privileged: true` or mounts a host path is a finding about that step.

Default output is a table. Services without findings show `-`; a project with no findings prints `no findings`. `--format json` emits an object with a `findings` array (`{"findings":[]}` when empty). `--strict` exits 1 when findings are present, 0 otherwise. The exit status is decided by the report and not by the output, so it is the same when the reader of a pipe closes it early.

```sh
podup audit --list-checks --format json | jq -r '.checks[].id'
```

`--list-checks` lists this build's checks without loading Compose. It conflicts with `--strict`/`--wildcard-binds`/`--extended-hardening`. `port_published_on_wildcard` is opt-in.

Each check has a severity, shown in the table, in the `--list-checks` output and on every finding's `severity` field:
- `critical`: the container reaches the host kernel, devices or sensitive files (privileged mode, host namespaces, dangerous capabilities, sensitive mounts).
- `high`: a host-facing exposure or missing isolation that a single setting fixes (published ports, secrets in `environment:`, `no_new_privileges`, `cap_drop`).
- `medium`: a missing bound such as a read-only root, a PID, memory or swap limit, or an unpinned image.
- `low`: an operational gap such as restart, init, health action or CPU limit.

A finding in JSON looks like this:

```json
{"findings":[{"service":"web","check":"privileged","severity":"critical","reason":"privileged: true"}]}
```

| Check id | Severity | Fires when | Notes |
|---|---|---|---|
| `privileged` | critical | `privileged: true` | Grants extended host privileges; under rootless Podman reduced but never incidental. |
| `host_namespace` | critical | `network_mode: host`, or `pid`/`ipc`/`uts`/`cgroup`/`userns_mode: host`; also the `container:<id>` form of `network_mode` and `ipc` | One finding per active mode. |
| `dangerous_capability` | critical | `cap_add` carries a capability from the dangerous list | The list includes `SYS_ADMIN`, `ALL`, `SYS_MODULE`, `DAC_READ_SEARCH`, `SYS_RAWIO`, `SYS_PTRACE`, `NET_ADMIN`, `SYS_BOOT`, `MKNOD`, `SYSLOG`, `AUDIT_CONTROL`, `AUDIT_WRITE`, `SETFCAP`; names are matched case-insensitively with a `CAP_` prefix stripped. |
| `writable_root` | medium | `read_only` is not `true` | Compose's default is writable. |
| `no_cap_drop_all` | high | `cap_drop` does not contain `ALL` | Without it the runtime's default capability set stays. |
| `no_new_privileges_off` | high | `security_opt` lacks `no-new-privileges:true`, or switches it off with `no-new-privileges:false` (either separator) | Both spellings of `true` (`no-new-privileges:true` and `no-new-privileges` alone, the Podman form) are accepted. A switched-off entry is reported as written; the hardened profile leaves it alone. |
| `no_pids_limit` | medium | Effective PID cap is missing or unlimited (`-1`, any other negative number, or `0`: Podman reads all of them as no limit) | Reads `pids_limit`, then `deploy.resources.limits.pids` as a fallback. |
| `no_memory_limit` | medium | The effective memory limit is missing or negative (an unparseable amount never gets this far: loading the file refuses it) | A top-level `mem_limit` takes precedence over `deploy.resources.limits.memory`. |
| `oom_kill_disable` | medium | `oom_kill_disable: true` | Where the kernel honours it, a container over its memory limit hangs instead of being killed; on cgroups v2 the switch has no effect. |
| `no_userns` | high | `userns_mode` unset | Set `auto` explicitly for a private subordinate UID range; see the migration guide. |
| `secret_in_environment` | high | `environment:` key whose name contains a secret-bearing segment (`PASSWORD`, `SECRET`, `TOKEN`, `KEY`, case-insensitive) and a value is set | Every set value is flagged unless one of the four forms below applies, including resolved `${VAR}` interpolations and empty strings. Bare inherited keys (no value) are not. A name ending in `FILE` is exempt only when its value starts with `/`, `./`, or `../`. Under a secret-bearing name, a value with the shape of a private credential (an `sk_`, `ghp_` or similar known prefix, or a PEM `PRIVATE KEY` block) is always flagged, also when the name is one of the four forms below. Quotes, spaces or any other mark before it do not hide it; an AWS access key id and a JWT have no such shape. Under one of these four forms, a value with no known form of a credential is not reported. The verdict is judged on the resolved value, so `${VAR}` is judged by what it holds: unset, it is empty, which is a duration for a duration name and is not the name of a secret for the last form. A URL with a password in it is flagged under any name, for example `DATABASE_URL: postgres://u:pw@db/x` gives `environment: DATABASE_URL holds a password in its URL; move it to secrets:`; the value is never printed. A `${VAR}` placeholder as the password is flagged, as it is for a secret-named key, also when the variable is not set. A `_FILE` key name is exempt as above; a file path written as a URL password is not exempt. Values from `env_file:` files are read by this rule too. The exceptions are listed under the table. |
| `port_published_on_all_interfaces` | high | A port is published without a host IP, including `ports: ["9000"]`, `ports: [":9000"]` and long-form `{target: 9000}`, where the engine assigns the host port | The bind falls on every host interface. |
| `sensitive_bind_mount` | critical | A bind mount exposes a sensitive host path: a container runtime socket, or `/proc`, `/sys`, `/dev`, `/etc`, `/boot`, `/root`, or a runtime directory holding a socket | A `volumes:` entry with no `:` is an anonymous volume at that path, not a bind, and does not fire. |
| `unpinned_image` | medium | `image:` with no tag, with tag `latest`, or `latest` without a digest | An `@sha256:` digest counts as pinning regardless of the tag. A service with `build:` and `pull_policy: build` or `never` is skipped. |
| `port_published_on_wildcard` | high | A port is published with an explicit wildcard host IP (`0.0.0.0` or `::`) | Off by default; enable with `--wildcard-binds`. |
| `private_port_published` | high | A declared private service port is published on the host | Declarations come only from the top-level `x-podup-private-ports` extension. Fires for any host address, including loopback and engine-assigned host ports. A service that shares a network namespace (`network_mode: host`, `service:*`, `container:*`) is reported as an unresolved boundary, never as private. A `ports` entry with no host port (`9000`) publishes the container port on a host port the engine assigns, and the finding says so. A `ports` entry the port parser cannot read is reported as unknown (whether the private port is published cannot be decided), never as a publication and never skipped. |
| `dev_server_published` | high | A development server is published on the host | Detected from the service command, read as the words the engine runs. A runner's own options are skipped (`npx --yes next dev`, `npx -p vite vite`, `pnpm exec`, `bun x`, `yarn`, `exec`). `node` running a server script is matched by the script's name (`node ./node_modules/vite/bin/vite.js`). A server word inside the quotes of `sh -c` is not a server. A string `command:` is split as Compose splits it: an unquoted `;`, `&`, `|` or `<` ends the words, so the engine never runs what follows it. Long-form ports read `host_ip` like the short form; `[::]` and `0.0.0.0` are wildcards. A positional argument is not an option: `vite ./app` (the project root) is still a server. `build`, `preview` and `optimize` exclude vite only as the subcommand, so `vite --outDir build` is a server. A bare container port (`5173`), or an empty host port (`127.0.0.1::5173`), is published on a host port the engine assigns, and the finding says so. |
| `dev_server_on_loopback` | low | A development server is published on loopback | A local development file can publish on `127.0.0.1` to lower the finding. |
| `nextjs_without_ingress_filter` | low | A Next.js server is published on the host with no ingress filter of the `nextjs` pack. Informational, a low finding: it counts for `--strict` and `--fail-on low` like the other low checks | Silent when `x-podup-ingress` declares the `nextjs` pack. The finding names the lines to add; see `docs/ingress-nextjs.md`. |
| `telemetry_enabled` | low | A service runs an image, or builds with a tool, that is known to report usage to its maker, and nothing turns that off. Images: Grafana (`GF_ANALYTICS_REPORTING_ENABLED=false`), Meilisearch (`MEILI_NO_ANALYTICS=true`), Qdrant (`QDRANT__TELEMETRY_DISABLED=true`), n8n (`N8N_DIAGNOSTICS_ENABLED=false`). Builds: Next.js (`NEXT_TELEMETRY_DISABLED=1`), Astro (`ASTRO_TELEMETRY_DISABLED=1`), Gatsby (`GATSBY_TELEMETRY_DISABLED=1`), recognised by the `dependencies` of the `package.json` in the build context; and the .NET SDK (`DOTNET_CLI_TELEMETRY_OPTOUT=1`), recognised by a `FROM` line of the Containerfile | Informational, never a failure. Silent for an image when `environment` sets the variable, when the service declares `env_file` and `environment` does not set the variable (the file's values are not read; a value in `environment` wins over the file), when it declares `x-podup-egress` without the destination, or when it has no route out. Silent for a build when the Containerfile turns the report off: an `ENV` or `ARG` line that sets the variable to its off value, a bare `ARG` that `build.args` sets to it, or a `RUN` line that carries the assignment in front of its command, or the Containerfile cannot be read. The audit reads only the compose file and the build folder, runs nothing and connects nowhere. podup never sets the variable itself. The list is short on purpose: each product was read on its vendor's page (2026-12-28). A tool that asks for consent first (Nuxt) or is off unless turned on (Angular CLI) is not listed. |
| `framework_without_ingress_filter` | low | A service with a published port and no ingress filter is recognised as Django, Laravel, WordPress or PHP. For PHP, the filter must be the `php` pack | Informational, never a failure. Reads only the compose file and the build folder. Recognition: WordPress by the `wordpress` image or its files, Laravel by `artisan` and `laravel/framework`, Django by a `manage.py` that names `DJANGO_SETTINGS_MODULE`, PHP by `composer.json` or an `index.php`. See `docs/ingress-frameworks.md`. |
| `dev_script_unknown` | low | A package script named like a development server is published on the host, and its content is not visible | A wrapper script can hide the server. Silent when the command is a server the audit recognised. |
| `default_network` | low | A service joins the default network: it names no network, an empty list or map, or `default` | Opt-in: enable with `--default-network`. A `network_mode` (`none`, `host`, `container:*`, `service:*`) replaces compose networks and is not judged. |
| `network_not_internal` | medium | A service is attached to a network that is not internal: no `internal` setting, or `internal: false`; the default network counts unless the file declares it internal. A `network_mode` other than `none`, `host`, `service:*` or `container:*` (such as `bridge`) is reported as a route the file does not mark as internal | Opt-in: enable with `--network-not-internal`. Reported once per network name. External networks are left to `external_network_unknown`. |
| `external_network_unknown` | low | A service is attached to a network declared `external: true`, whose definition is not in the compose file | Opt-in: enable with `--external-network-unknown`. The internal setting of such a network cannot be read here. |
| `undeclared_outbound` | medium | A service that declares no `x-podup-egress` has a route beyond the project: a non-internal network, the host namespace, the default bridge, or a shared namespace that leads to one | Opt-in: enable with `--undeclared-outbound`. An external network, or a `service:`/`container:` link this file cannot resolve, is reported as `unknown`, never as safe. Generated egress proxies are not reported; their way out is the declaring service's. Not reported for `network_mode: none`. |
| `no_restart_policy` | low | Neither `restart:` nor `deploy.restart_policy:` is set | An explicit `restart: "no"` is a deliberate choice and stays silent. |
| `no_init` | low | `init:` is not `true` | PID 1 is the app; orphans become zombies. |
| `no_health_action` | low | A non-disabled `healthcheck:` has no `x-podman-on-failure` extension | An unhealthy container stays unhealthy. |
| `swap_unbounded` | medium | A memory limit is in effect but `memswap_limit` is absent, `-1`, or differs from the memory limit | The service can page to disk. |
| `no_cpu_limit` | low | No positive effective CPU quota and no nonblank `cpuset` | Quota comes from `cpus:`, `deploy.resources.limits.cpus:` or `cpu_quota:`. |
| `host_device` | critical | `devices:` has an entry | One finding per device. |
| `unconfined_security_opt` | critical | `security_opt` has `seccomp` or `apparmor` set to `unconfined`, or `label` set to `disable` | Both `=` and `:` spellings match. A profile path such as `seccomp=/path/profile.json` does not fire. An option podup does not pass on, such as `systempaths`, does not fire either. A space beside the separator, as in `seccomp = unconfined`, does not fire, because podup does not match that key. |
| `device_cgroup_rule` | critical | `device_cgroup_rules:` has an entry | One finding per rule. |
| `sensitive_host_source` | high | A secret or config `file:` the service uses, `env_file`, `build.context`, `build.dockerfile` or a local `build.additional_contexts` entry resolves to a sensitive host path | Sensitive means the `sensitive_bind_mount` paths, the home itself, `~/.ssh`, `~/.aws`, `~/.gnupg`, `~/.kube`, `~/.docker`, `~/.config/gcloud`, `/etc/shadow` and `/etc/sudoers`. Every path is judged as the engine reads it: `~` is expanded in a secret or config `file:` and left as written in the other fields. A path that lands on a sensitive place through a symbolic link fires too. |
| `bind_outside_project` | high | A relative or `~` bind source resolves outside the project directory, or reaches outside through a symbolic link inside it | Absolute sources do not fire. The link test reads the host filesystem: a link that points back inside the project does not fire. |
| `profile_no_user` | medium | The service or job is in the hardened profile and declares no `user:` (a blank value counts as none) | The process runs as the image's user, which is root in most images. |
| `profile_no_healthcheck` | low | The service is in the hardened profile and declares no `healthcheck:`, or one the engine disables: `healthcheck: {disable: true}` or `test: ["NONE"]` | Nothing detects a container that stopped serving. |

| `tmpfs_unbounded` | medium | A declared tmpfs has no positive size | Off by default; enable with `--extended-hardening`. A size is a percentage, or a byte count with the suffixes the engine reads (`b`, `k`, `m`, `g`, `t`, `p`, with the `i` and `b` spellings, in any case): `1024b`, `64MiB` and `1g` are sized, `0` is not. Long-form `tmpfs: {size: 0}` is unbounded. |
| `mount_missing_hardening` | low | A writable mount lacks `noexec`, `nosuid` or `nodev` | Off by default; enable with `--extended-hardening`. |
| `custom_confinement_profile` | low | `seccomp` or `apparmor` names a profile | Off by default; enable with `--extended-hardening`. |
| `custom_selinux_label` | medium | `label` sets `user`, `role`, `type`, `level` or `filetype`, the components Quadlet maps | Off by default; enable with `--extended-hardening`. |
| `unmasked_system_paths` | high | `unmask` shows a path the runtime hides | Off by default; enable with `--extended-hardening`. The key and the value are read as the engine reads them: `unmask =ALL`, with a space before the separator, is a key the engine ignores, and the check ignores it too. |
| `custom_dns` | low | The service sets `dns`, `dns_search` or `dns_opt` | Off by default; enable with `--extended-hardening`. |
| `sysctl_override` | low | A sysctl is set | One finding per sysctl; off by default; enable with `--extended-hardening`. |
| `ulimit_unbounded` | low | A ulimit is `-1` | Off by default; enable with `--extended-hardening`. |

Exceptions to `secret_in_environment`:

- Under a `TTL`, `EXPIRY` or `LIFETIME` last segment, a value is a duration when it is digits with at most one `.` between them (`.5` and `1.` are not durations), optionally followed by one unit `ms`, `s`, `m`, `h`, `d` or `w` in any case, or when it is empty. Spaces around the value are ignored.
- A name ending in `KEY_ID`, with no `PASSWORD`, `SECRET` or `TOKEN` segment.
- A public value: a name ending in `SITE_KEY`, or with `PUBLIC` or `PUBLISHABLE` as a segment, and with no `PASSWORD`, `SECRET`, `TOKEN`, `PRIVATE`, `ADMIN`, `ROOT`, `MASTER`, `SERVICE`, `ROLE`, `NON` or `NOT` segment, since such a name contradicts itself and is reported. `NEXT_PUBLIC_API_KEY` is silent; `NEXT_PUBLIC_WALLET_PRIVATE_KEY` is flagged.
- A value that is the source or target of this service's own `secrets:` entry, under a name with no `PASSWORD` segment.
- A URL with no userinfo, or with a user and no `:`, is not flagged; neither is a host with a port and a path or query that contains `@` (`http://host:8080/path@x`, `https://example.com:443/?q=a@b`), nor a `scheme://host:port,host:port` list (`redis://h1:6379,h2:6379`).
- A password may contain an unencoded `#`, `?`, `/`, `,` or space, except that digits followed by `/`, `?` or `#` are read as a port (`postgres://app:12/ss@db` is not flagged).
- A value is split into URLs only at a comma or space that is followed by `scheme://`. The scheme is matched in either case.


The command is read as written, so a wrapper script can hide a server; a file kept for local development can publish on `127.0.0.1` to lower the finding.

Podman adds `nosuid` and `nodev` to a mount unless the options say `suid` or `dev`, and never adds `noexec`, so most writable mounts are reported for `noexec` only; a database or an application that runs files from a volume may keep it. Named profiles, labels, resolver and sysctls are reported, not assessed: the audit does not read the host. A service that sets no ulimit is not reported.

Declare listener ports that must remain private with the top-level `x-podup-private-ports` extension. In this web-to-FPM example, the FPM listener is private and should be reachable only by its intended web service; publishing it on any host address triggers `private_port_published`:

```yaml
x-podup-private-ports:
  fpm: ["9000/tcp"]
services:
  web:
    image: nginx
    networks: [backend]
  fpm:
    image: php-fpm
    networks: [backend]
networks:
  backend:
    internal: true
```

This declaration is an audit policy: it does not configure a firewall, prove peer isolation, or establish whether a listener is active. Shared or host namespaces remain unresolved boundaries.

| Flag | Description | Default |
|---|---|---|
| `--format <FMT>` | `table` or `json`. | `table` |
| `--strict` | Exit 1 when any finding is present, 0 otherwise. Conflicts with `--list-checks` at parse time. | off |
| `--list-checks` | Enumerate the checks this build carries and exit. Takes no compose file. | off |
| `--wildcard-binds` | Enable the `port_published_on_wildcard` check. Conflicts with `--list-checks` at parse time. | off |
| `--default-network` | Enable the `default_network` check. Conflicts with `--list-checks` at parse time. | off |
| `--network-not-internal` | Enable the `network_not_internal` check. Conflicts with `--list-checks` at parse time. | off |
| `--external-network-unknown` | Enable the `external_network_unknown` check. Conflicts with `--list-checks` at parse time. | off |
| `--extended-hardening` | Enable the extended hardening checks. Conflicts with `--list-checks` at parse time. | off |
| `--undeclared-outbound` | Enable the `undeclared_outbound` check. Conflicts with `--list-checks` at parse time. | off |
| `--fail-on <LEVEL>` | Exit 1 when any finding is at or above `low`, `medium`, `high` or `critical`; the threshold is inclusive. Combines with `--strict`: either condition exits 1. Conflicts with `--list-checks` at parse time. | off |

### `completions <SHELL>`
Print a shell completion script to stdout for `bash`, `zsh`, `fish`, `powershell`, or `elvish`. The Debian package installs the bash/zsh/fish files automatically.

```bash
# bash: create the per-user completions directory on first use
mkdir -p ~/.local/share/bash-completion/completions
podup completions bash > ~/.local/share/bash-completion/completions/podup

# fish: fish looks under ~/.config/fish/completions by default
mkdir -p ~/.config/fish/completions
podup completions fish > ~/.config/fish/completions/podup.fish
```

Zsh example (note that this shell has a different convention):

```zsh
mkdir -p ~/.local/share/zsh/site-functions
podup completions zsh > ~/.local/share/zsh/site-functions/_podup
# add to .zshrc before compinit:
#   fpath=(~/.local/share/zsh/site-functions $fpath)
```

### `update`
Replace the running binary with the latest signed release. Available on direct-binary installs only: the subcommand is feature-gated and the Debian package is built without it, so `podup update` on an apt install is missing outright.

| Flag | Description | Default |
|---|---|---|
| `--check` | Report whether a newer release exists; install nothing. Queries GitHub release metadata but downloads no release assets. | off |
| `--force` | Reinstall even if the latest release is not newer. | off |

The signed manifest and selected digest are verified before replacement. The post-install version test attempts rollback on mismatch. See [self-update.md](self-update.md) for freshness limits and verification.

### `autostart` (alias `boot`)
Manage a boot-time autostart unit for this compose project: rootless, user-scope `systemctl --user` (enable lingering with `loginctl enable-linger`). The subcommand is `install`, `uninstall`, `status`, or `rebuild`; `--mode` and `--auto-update` belong to `install`. It needs systemd, so `install` and `rebuild` run on Linux only: on Windows, macOS, or a Linux host without `systemctl`, they exit 1 before writing anything. `install --dry-run` prints the units without systemd on a Linux host without `systemctl`; it is refused on Windows and macOS. `rebuild --dry-run` and `uninstall --dry-run` print the `systemctl` actions and file removals they would make and change nothing; `uninstall --purge --dry-run` names the `down -v` teardown without connecting to Podman. `status` reports that autostart is not supported there and lists the files an earlier version left; `uninstall` removes them. See the autostart guide for setup details.

| Subcommand | Description |
|---|---|
| `install` | Install (and, by default, enable + start) the autostart unit(s) for this project. Writes only under `${XDG_CONFIG_HOME:-~/.config}`. |
| `uninstall` | Remove whichever mode is installed (auto-detected). Legacy Quadlets without ownership markers are skipped. `--purge` also tears the stack down and drops its volumes. |
| `status` | Report this project's unit and session state. |
| `rebuild [service]` | Quadlet mode only: rebuild the built image(s) and restart the container(s). Omit the argument to rebuild every built service. |

| Flag (`install`) | Description | Default |
|---|---|---|
| `--mode <MODE>` | Backend: `service`, `quadlet` or `start`; see the autostart guide for prerequisites. | `service` |
| `--no-start` | Service/start: do not enable or start. Quadlet: still build and write boot wiring, but do not start containers. | off |
| `--auto-update <FREQ>` | Service-only timer running `podup up -d` hourly, daily or weekly. | none |
| `--dry-run` | Print what would be written and run; change nothing. Linux only, like `install`. | off |

`--dry-run` is also accepted by `rebuild` and `uninstall` (with or without `--purge`): it prints the actions and changes nothing. `--purge --dry-run` does not connect to Podman.

### `version`
Print version information. `podup --version` prints the same.

| Flag | Description | Default |
|---|---|---|
| `--short` | Print only the version number. | off |
| `--format <FMT>` | `pretty` or `json`. | `pretty` |

### Aliases

`remove` (`rm`), `volume` (`volumes`), `image` (`images`), `log` (`logs`), `resume` (`unpause`), `convert` (`config`), `gen` (`generate`, so `podup gen quadlet`) and `boot` (`autostart`) are accepted as aliases of the canonical names above.

### Override discovery

When neither `-f/--file` nor `COMPOSE_FILE` is set, podup also loads the first override file it finds next to the compose file: `compose.override.yaml`, `compose.override.yml`, `docker-compose.override.yaml` or `docker-compose.override.yml`.

## Progress output

Progress is on stderr. A stderr terminal gets an animated board; other sinks get append-only lines. `--ansi`/`NO_COLOR` affect color, not animation. Reused resources report `Exists`. A reused volume or network whose settings differ from the compose file also gets a warning that names each difference and the commands that apply the file, and it is kept as it is. Replacements report `Recreating`/`Recreated`. No-op transitions are suppressed; unfinished work is retained at command end. Empty operations say why no action occurred.

## Diagnostics

Warnings/errors go to stderr with a `podup:` prefix. A value taken from the compose file, such as the text of a `ports:` entry, is shown in an error clipped to 80 characters, control characters escaped, followed by the number of characters left out. Unsupported-field warnings are on by default; `RUST_LOG=debug` enables tracing. Internal errors request a bug report with secrets redacted. Invalid `umask` values name the service and advise quoting an octal string. Values containing `$` also report that the variable did not resolve. `config --no-interpolate` refuses an unresolved `umask` placeholder. `build.no_cache_filter` produces one warning per service: podup cannot filter the build cache per stage through the libpod build API, so the setting is ignored.

`up` and `config` warn about a port published on every host interface. A container-only short port such as `"9000"` (or `":9000"`, or a long-form entry with no `published`) now warns too: the engine picks a host port and publishes it on every interface, so the warning names the container port and suggests `"127.0.0.1::9000"`.

## Jobs

The top-level `jobs:` map declares containers that run to completion. A job takes every key a service takes, plus a required `triggers:` block. A `jobs:` that is empty or null declares nothing, the same as no key.

| Trigger | Meaning |
|---|---|
| `manual` | Boolean, `true` by default (the text `true` and `false` is read too, since `config` prints a boolean that way). `manual: false` makes `podup run` refuse the job, also when another job being run depends on it. |
| `schedule` | List of crontab strings, or objects with `cron` (required), `timezone`, `concurrency` (`forbid` by default, or `queue`) and `missed_fires` (`one` by default, or `skip`). |

`triggers` must declare at least one trigger once all `-f` files are merged, so an override file may leave it out. A missing or empty `triggers`, a trigger of the wrong type, an unknown key, a cron expression that is blank, longer than 256 bytes or has a character outside `0-9 A-Z a-z * / , - ? # @` and space, and an invalid `concurrency` or `missed_fires` are errors that name the job.

podup validates a schedule and does not fire it. `run`, `up` and `config` print one warning per job that has a schedule, whatever its number of entries, and `--no-warn` does not silence it. `generate quadlet` exports the schedules it can as systemd timers (see [Jobs in `generate quadlet`](#jobs-in-generate-quadlet)); the others run when you start the job with `podup run`, or from a scheduler you provide.

- `podup up` starts services only and never starts a job.
- `podup run NAME` looks for a service first and then a job. A job runs as a one-off container, with the flags of `run`, after the services and jobs it lists in `depends_on`. `run` waits for the `depends_on` conditions of the job before creating its container. A dependency that is a job with `manual: false` is an error naming both jobs.
- A job may depend on services and on other jobs. A service cannot depend on a job.
- Services and jobs share one namespace: the same name in both is an error.
- `extends` of a job points at another job, and `extends` of a service points at another service.
- `profiles` work as they do for services: the job is ignored unless one of its profiles is active. A job never activates a service: one that depends on a service behind an inactive profile is ignored with a warning, in `config`, `audit`, `generate quadlet` and `up` alike, and `podup run` starts that service with the job. `config` prints the jobs that remain, with their triggers, and `audit` checks them with the same checks as services.
- `down` removes the containers a job left (a `run` of it, or one started for a job that depends on it), and `down --rmi` removes the images of jobs.
- Variable interpolation, `include`, several `-f` files and `!override`/`!reset` treat a job like a service. Across `-f` files a later non-empty `schedule` replaces the earlier list; `schedule: !reset []` empties it, `schedule: !override [...]` and `triggers: !override {...}` replace the list or the whole block, and `triggers: !reset` clears it. A job left with no trigger is an error.

### `post_start` hooks

A container's `post_start` hooks run in order and share one budget: its effective stop grace (`stop_grace_period`, or the command's timeout override) plus 30 seconds, 40 seconds by default. A grace of `-1` leaves the sequence uncapped. The budget covers exec creation, output and inspection; later hooks do not receive a fresh budget. Expiration abandons the hook with a warning and fails startup through the existing required or optional service handling. Containers already created are retained. `--wait-timeout` starts after `up` and does not extend this hook budget.

### `pre_stop` hooks

A container's `pre_stop` hooks share one budget before it is stopped, restarted or torn down: the stop deadline (the effective stop grace plus 30 seconds) for `stop` and `down`, and the restart deadline (the same, but never less than `PODUP_SOCKET_TIMEOUT`) for `restart` and the cascade of `up`. Each hook receives the remaining budget; a hook reached after exhaustion is skipped with a warning. A running hook that exceeds the budget is abandoned with a warning. The following stop or restart request receives its own full deadline, and removal still proceeds after a failed teardown stop. A grace of `-1` leaves the hooks and request uncapped.

## Environment

Env files (`.env` and `--env-file`) must be UTF-8. A `.env` that is not, such as a UTF-16 file that Windows PowerShell 5.1 writes with `>`, stops the command with an error that names the file and the line of the first bad byte; a missing `.env` is not an error. Save the file as UTF-8. A UTF-16 compose file with a byte order mark is read as it is, and a compose file that is in another encoding is refused with the same advice. To write a resolved file that podup reads back from Windows PowerShell 5.1, use `podup config | Out-File -Encoding utf8 resolved.yaml`.

### Compose and connection

| Variable | Description |
|---|---|
| `COMPOSE_FILE` | Path-separator-delimited list of compose files (`--file`). Also read from the project's `.env`. |
| `COMPOSE_PATH_SEPARATOR` | Separator of the `COMPOSE_FILE` list: `:`, or `;` on Windows, when unset. Also read from the project's `.env`. |
| `COMPOSE_PROJECT_NAME` | Default project name (`--project`). Also read from the project's `.env`. |
| `COMPOSE_PROFILES` | Default active profiles (`--profile`). Also read from the project's `.env`. |
| `COMPOSE_ENV_FILES` | Comma-separated env files, as repeated `--env-file` flags. Read from the process environment only. |
| `PODMAN_SOCKET` | Podman socket path (`--socket`). |
| `DOCKER_HOST` | Docker-compatible fallback for the Podman socket, used only when `PODMAN_SOCKET` is unset. Must be a local `unix://` socket (or `npipe://` on Windows). |
| `PODUP_LIBPOD_POOL` | HTTP/1.1 connection-pool size for the libpod client (`--connection-pool-size`). Connection-pool size; see `--connection-pool-size`. `PODUP_LIBCOD_POOL` is read as a fallback when the new name is unset. |
| `PODUP_SOCKET_TIMEOUT` | Seconds the client waits for the Podman socket to answer, default 120, from 1 to 86400. It bounds the wait for the start of an answer and, separately, the read of an answer that is not a stream. The wait for a container to end is not bounded by it in `podup wait`, in a foreground `run` and for a `pre_start` step: those wait for the container on purpose, and a lost connection still ends the wait with an error. Raise it on a host where a busy daemon answers late. A value outside that range stops the command with a message that names the variable. A stream (logs, events, a pull or build in progress) is not cut by it once it has started. |
| `PODUP_MAX_REPLICAS` | Per-service replica cap (default 256). A positive integer overrides it; zero or invalid values use the default. |
| `PODUP_PULL_IDLE_TIMEOUT` | Maximum seconds without a response frame during an image pull (default 300). Each received frame renews the limit, including partial JSON records. Set a positive integer; invalid values reject the pull. Active downloads have no overall time limit. |

### Runtime, colour, config

| Variable | Description |
|---|---|
| `RUST_LOG` | Log verbosity filter. Unset: warnings and errors, except `watch`, which uses `info`, and the watch loop of `up --watch`, whose rule count and sync lines are `info` while the rest of `up` stays at the default; `RUST_LOG=warn` silences them. `RUST_LOG=podup=off` disables podup tracing. |
| `NO_COLOR` | Disables colour output under `--ansi auto`. `--ansi always` overrides it. |
| `TERM`, `COLORTERM` | Used to detect a colour-capable terminal; selects the wide palette on truecolor/256color terminals and Windows. |
| `XDG_RUNTIME_DIR` | Linux socket discovery tries `XDG_RUNTIME_DIR` only when it is an absolute directory you own that group and others cannot write to (otherwise podup warns and skips it), then `/run/user/<uid>`. Unix locks use `XDG_RUNTIME_DIR/podup` when the absolute runtime directory passes ownership/permission checks; unset or relative values use `temp_dir()/podup-<euid>`, and unsafe absolute values abort. Windows uses `%TEMP%/podup` without OS locking. |
| `XDG_CONFIG_HOME` | Base for the `~/.config` path used by `autostart install` when writing user units. Defaults to `$HOME/.config` when unset. |
| `HOME` | Resolves the macOS `podman machine` socket candidates and the default `XDG_CONFIG_HOME`. |
| `USER`, `LOGNAME` | The login user for `loginctl` session and linger queries. |
| `PATH` | Searched for `podman` when `autostart install --mode start` writes its unit. |
| `SCOOP` | On Windows, the Scoop root the `podup update` package-manager detection consults first. |

## Podman extensions

| Key | Where | What it does | Portable |
|---|---|---|---|
| `x-podman-on-failure` | under a service's `healthcheck:` | `none`, `kill`, `restart` or `stop`. Default `none`. | yes |
| `x-podman-pod` | top level | `true` puts every service of the project into one Podman pod named after the project. | yes |
| `x-podman-autoupdate` | under a service | `registry` or `local`; see [Auto-update](#auto-update). | yes |
| `x-podup-private-ports` | top level; a mapping from service names to lists of `PORT/PROTOCOL` strings, the protocol `tcp` or `udp` in any letter case (`9000/TCP`) | Declares service listener ports that must not be published on the host; audit reports `private_port_published` when they are. | no |
| `x-podup-egress` | under a service | The destinations the service may reach: a generated proxy is the only route out; see [Egress declarations](egress.md). | no |
| `x-podup-ingress` | under a service | The filter podup places in front of the service: it reads the policy the declaration names, and publishes on the address the declaration gives. Every declaration is enforced; only a null value is refused. See [Ingress filter](security-model.md#the-ingress-policy). | no |
| `noexec`, `nosuid`, `nodev` | under a long-form volume's `volume:` | mount-hardening flags; see [Per-mount hardening options](docker-migration.md#per-mount-hardening-options-noexec-nosuid-nodev). | no |
| `x-podup-profile` | under a service | `hardened` fills the keys the service leaves out with a documented baseline. | no |

The `Portable` column says whether the key keeps its meaning under docker compose. `x-podup-profile` is `no`: docker compose ignores an `x-` key, so the file still runs there, but the hardening does not, and the service runs with whatever the file declares. The values the profile fills, what each one does and what it breaks are listed in [the security model](security-model.md#the-hardened-profile-x-podup-profile-hardened).

### Auto-update

`x-podman-autoupdate` sets `io.containers.autoupdate`; Quadlet exports `AutoUpdate`. Registry pulls and local image changes follow the table below. Autostart scheduling is described in the [autostart guide](autostart.md#auto-update).

| Value | What it does |
|---|---|
| `registry` | The container carries `io.containers.autoupdate=registry`, and `podup up` pulls the image with policy `newer` so a moved tag recreates the container. For a service without `build:`, it does so even when the image is already on disk; a service with `build:` builds its image instead of pulling it. `--pull <policy>` wins over the extension. |
| `local` | The container carries `io.containers.autoupdate=local`: Podman's auto-update compares the container's image with the local image of the same name and restarts the unit when they differ. |

### Pods

`x-podman-pod: true` at the top level puts every service of the project into one Podman pod, named after the project, with a shared network namespace. The pod uses the project networks, or pasta/slirp4netns when every service declares the same such `network_mode`. The pod attaches each network once, so what a service sets for one is carried to the pod when the services that set it agree: `interface_name` and `driver_opts` of `networks.<name>` are applied (measured on Podman 6.2.0: a pod created with `interface_name=eth7` gives its members an `eth7`), and so are `ipv4_address`, `ipv6_address`, `mac_address` and `aliases`. A change to any of them recreates the pod. Services that give one network different addresses, a different MAC address or different aliases are refused before anything is created. Services that disagree about `interface_name` or `driver_opts` are refused like the addresses. A service that sets `priority`, which orders the networks of one container and has nothing to order in a pod, makes `up` warn that the option is not applied. The pod carries the aliases the services declare; a service's own name is not added to them.

The infra container stays running when the last service exits, in both API and Quadlet deployments. What changes inside the pod:

- Services reach each other on `localhost`. `up` adds one `<service>:127.0.0.1` host entry per service. They share one port space, so two services cannot listen on the same container port.
- `ports:` are published by the pod.
- Only the network namespace is shared. UTS and IPC stay per container.
- `up` records a hash of the pod's create-time settings: ports, networks (under the name the file gives them when that differs from the default), host entries, user namespace, network mode, shared-memory size, and the addresses, aliases and MAC address the pod's networks carry. When it changes, `up` recreates the pod and every member container, which discards their writable layers. A member's anonymous volumes are kept: each replacement gets back the volume its predecessor had at the same path. They are read before the pod is removed, and if one cannot be read nothing is removed.
- A pod is replaced only by a run that creates again every service that has a container in it, which a plain `up` does. `run`, `up` of some services, `scale`, and `up --no-recreate` refuse a changed pod before they change anything, with a message that names the change and the command that applies it: `podup up -d`, with `--profile` for a service behind a profile that is not active, and `--remove-orphans` for an orphan, a container of a service the file no longer defines. Such a service counts: a plain `up` without its profile refuses too.
- A pod that carries the project's `podup.project` label but no `podup.pod-config-hash` is not one podup made. `up` refuses it, naming the pod, and removes nothing with it: podup writes both labels on every pod it creates, so such a pod was made by hand or by another tool.
- Turning `x-podman-pod` on or off recreates each container that is not where the file now puts it, inside the pod or outside it, and keeps the others. Turning it off also removes the project's pod first, under the rule above, so the pod's port publications are released before the containers are created outside it. `--no-recreate` keeps every container where it is, pod included.

What is refused, before anything is created:

- `network_mode` other than identical `pasta` or `slirp4netns` (including options) on every service;
- service `networks:` combined with that shared `network_mode`, or differing nonempty service network sets;
- two services publishing the same host port with the same protocol;
- services that disagree on `userns_mode`;
- services that give one network different addresses, MAC addresses, aliases, interface names or driver options;
- a changed pod that `run`, a targeted `up`, `scale` or `up --no-recreate` would replace.

### The ingress filter

A service that declares `x-podup-ingress:` gets a filter in front of it, generated by podup and named `<service>-ingress`. The filter reads one policy text, which podup composes from the operator's policy file and the pack. It decides nothing on its own. A complete example, with each request in order, is in [the ingress filter page](ingress.md).

```yaml
services:
  app:
    image: example/app
    x-podup-ingress:
      policy: ./ingress.policy      # required, relative to the project directory
      port: 3000                    # required, the port the service listens on
      publish: "127.0.0.1:8080"     # required, IP:PORT ("[::1]:8080" for IPv6)
      pack:                         # absent: the baseline; "none": no pack
        name: baseline
        version: "1.0.0"
        digest: "sha256:6e85cb6fb30d8800f13ab8f13cfe6a82525002b968536cbe4ef797d4d0d3436e"
      mem_limit: 128m               # optional, default 128m
      cpus: "1.0"                   # optional, default 1.0
```

The policy file starts with the line `podup-ingress 1`. Its settings, rules and starting values are in [the security model](security-model.md#the-ingress-policy).

The filter is the only container with the published address: the service itself publishes nothing. A request for a host that is not listed is answered `421`, unless the policy says otherwise. The service waits for the filter (`depends_on`, `service_started`). The filter does not wait for the service, and it answers `503` while the service is down. The filter joins two networks of its own, `ingress-in-<service>` (internal, shared with the service) and `ingress-pub-<service>` (the one it is published on). It never joins the default network. It runs with a read-only root, every capability dropped, `no-new-privileges`, a pids limit of 64, and the memory and CPU of the declaration. When the declaration sets no `mem_limit`, the filter gets `128m` of memory, with swap capped at the same amount; when it sets no `cpus`, the filter gets `1.0` CPU.

`podup config` prints the effective policy: the header, the pack in force with its version and digest, the identity, the listener, the upstream, the rules of the pack and the rules of the operator.

Two things to know before the first request:

- In `forwarded rewrite`, the default, the filter writes its own `X-Forwarded-For`, `X-Real-IP` and `X-Forwarded-Host`. It drops the client's `Forwarded` and `X-Real-IP`, and it drops the client's `X-Forwarded-For`, `X-Forwarded-Host` and `X-Forwarded-Proto` unless the peer is a `trusted-proxy`. Vendor headers that carry a client address, such as `X-Client-IP` or `CF-Connecting-IP`, are removed by the baseline pack's `base.client-identity` rule. With `pack: none` they reach the service as the client sent them. A service that must trust the client's address needs `trusted-proxy` lines naming the proxies it trusts. Without them every client is the peer that opened the connection.
- On a rootless bridge the peer address may be one address for every client of the network (#1994). The per-client limits are therefore off by default: a service that turns them on may charge every client for the same bucket. The connection and rate limits are per filter, so they count for the whole service, not per visitor.

### Healthcheck timing on a `service_healthy` gate

When `up` waits on `depends_on: {condition: service_healthy}`, podup runs healthchecks itself so hosts without systemd timers can progress. It runs them every 2s, or at the compose file's interval when it sets one (minimum 100ms), reads status every 150ms, and waits `interval × retries + start_period`. Each of the three budget values is taken from the compose file where it sets one, otherwise from the image's healthcheck, otherwise Docker's default: 30s for the interval and three retries; no start period. So a file that sets `interval` and no `retries` gets three intervals of budget. `--wait-timeout` does not extend this dependency budget.

docker compose fails the moment the dependency reports `unhealthy`; podup keeps waiting for the whole budget above and then reports a health check timeout. The dependent is not started and the exit status is non-zero in both, so only the time and the message differ. This is deliberate and is not changed.

A container that ends while podup waits for it fails the wait instead of waiting out the budget. When Podman reports that the kernel killed it for running out of memory, the error says so and names `mem_limit`: raise it, or lower what the service uses. An exit code of 137 on its own only means SIGKILL, so it is reported as an exit code and nothing more is claimed. Podman keeps that fact only while the container exists and has not restarted since, so it is no history: a container that was removed and created again is no longer known to have been killed for memory.

For an unhealthy container that should recover, use `x-podman-on-failure: restart`. The reported Podman kill/unless-stopped combination leaves it exited; service-mode autostart does not supervise container exits. Invalid values error in `up`/`create`; Quadlet generation warns and omits them.

## Accepted for compatibility

These flags parse and are validated, so a script written against docker compose runs unchanged, but podup does not act on them.

| Flag | Why it does nothing |
|---|---|
| `build --progress <STYLE>` | podup renders build output one way. The value is still validated, so a typo is rejected rather than silently ignored. |
| `config --no-normalize` | `config` always emits the normalized form. |
| `cp -a, --archive` | Ownership/permission preservation is not meaningful for a rootless copy. |
| `attach --no-stdin`, `--sig-proxy`, `--detach-keys` | `attach` streams output only; stdin is never attached. Use `exec`/`run` for an interactive session. |

## Exit status

| Code | Meaning |
|---|---|
| `0` | Success. |
| `1` | A command failed (Podman error, runtime failure). |
| `2` | Command-line usage error (unknown flag, bad argument). |
| `3` | `update` failed to verify or install a release. |
| `126` | `run`/`exec`: the command exists but is not executable. |
| `127` | `run`/`exec`: the command was not found. |
| `141` | `exec`: the reader of its output (the pipe to `head`, for example) closed while the command was still running, and `exec` stopped at once, with nothing printed (128 + SIGPIPE). A reader that closes after the command ended does not change its status. |
| `130` | SIGINT (Ctrl-C) ended the command. An attached `up` returns it for SIGTERM too. |
| `143` | SIGTERM ended the command. |
| other | `run` and attached `exec` propagate the command's own exit code verbatim; `wait` waits concurrently and returns the code of the last container to finish, including zero (Docker Compose v2.40.3 policy). `up --abort-on-container-exit` does the same with the first container to exit, and `up --abort-on-container-failure` with the first one to exit non-zero; `up --exit-code-from SERVICE` does the same with the named service. |

Attached `up` with named services follows only those services unless `--attach-dependencies` is given; abort conditions apply to the followed services. Attached `up` returns 1 if logs end while a container still runs. Abort/exit-code-from returns 1 with the service name if the exit status cannot be read, after attempting to stop the project. Abort/exit-code-from/abort-on-container-failure stops other containers and leaves them available for later up/down. SIGINT and SIGTERM both return 130 after stopping the project. `up --watch` ended with Ctrl-C returns 0, as `watch` does: the watch loop handles the interrupt itself and leaves the project running. On Windows Ctrl-C and Ctrl-Break stop an attached `up` the same way, and so do closing the console window, logging off and shutting down: Windows gives podup only a few seconds after a close, logoff or shutdown event, so a container with a long grace period may not finish stopping before Windows ends the process.

`stats --format json` differs from docker on purpose. JSON uses numeric CPU fields and separate I/O counters; Docker-formatted string consumers need adapting.

A streaming command that loses its connection fails. `logs`, `stats`, an attached `up`, `run`, and `events` exit `1` if output ends while the container is still running, or status cannot be checked. `run` reports a transport failure when no exit result is available. Clean container completion and logs reader closure succeed. `events` returns 0 only at the clean end of a past window with both `--since`/`--until`; other feed endings or transport failures return 1.

`egress events` returns 0 when it prints its report, including when the report carries notices: gaps, skipped lines, proxy errors, a followed proxy that stopped, or records left out by `--tail`. It returns 1 when a proxy's log stream fails (`stream_ended`; the records printed before the failure stay printed), when a Podman request fails, and for each argument it refuses: `--tail` with `--follow`, an invalid `--tail` value such as `x` (a negative one is a usage error and exits 2), an invalid `--since` or `--until`, a negative `--since`, an unknown service, and a project in which no service declares `x-podup-egress`. It returns 2 only for a usage error the parser reports, such as an unknown flag or a `--format` value other than `table` or `json`.

`watch` warns and continues after action failures; it exits 0 unless startup fails. Its exit status does not certify every action succeeded.
