# Command reference

Commands, options and environment settings. Run `podup <command> --help` for terminal help.

```
podup [GLOBAL OPTIONS] <COMMAND> [COMMAND OPTIONS] [SERVICE...]
```

`-f/--file` and `-p/--project` come before the command. `--socket`, `--connection-pool-size`, `--profile`, `--project-directory`, `--env-file`, `--ansi`, `--no-warn` and `--dry-run` work either side of it.

## Global options

| Flag | Env | Description |
|---|---|---|
| `-f, --file <PATH>` | `COMPOSE_FILE` | Compose file. Repeatable; later files merge over earlier ones. When unset, the compose-spec precedence list is probed: `compose.yaml`, `compose.yml`, `docker-compose.yaml`, `docker-compose.yml`. Only the current directory is probed: unlike docker compose, podup does not look in the parent directories, so from a subdirectory of a project pass `-f` or `--project-directory`. When the file is found by probing, the first override next to it is merged over it, as docker compose does; the candidates, in order, are `compose.override.yaml`, `compose.override.yml`, `docker-compose.override.yaml` and `docker-compose.override.yml`, and only one is used. When several of the base names exist at once, podup warns `found several compose files with supported names` and uses the first. |
| `-p, --project <NAME>` (alias `--project-name`) | `COMPOSE_PROJECT_NAME` | Project name, prefixing container/network/volume names. When unset: the top-level `name:`, then the sanitized project-directory basename. The result is also available to the file as `${COMPOSE_PROJECT_NAME}`. |
| `--socket <PATH>` | `PODMAN_SOCKET` | Podman socket path; overrides auto-detection. |
| `--connection-pool-size <N>` | `PODUP_LIBPOD_POOL` | HTTP/1.1 connections the libpod client keeps open to the Podman socket. Streaming calls each take a dedicated connection outside this cap. Valid range: 0–1024. Default 0 disables pooling. `PODUP_LIBCOD_POOL` is read as a fallback when the new name is unset. |
| `--profile <NAMES>` | `COMPOSE_PROFILES` | Active profiles, comma-separated. |
| `--project-directory <PATH>` | | Base directory for relative paths (env_file, build context, bind mounts, config/secret sources). Defaults to the compose file's directory. |
| `--ansi <WHEN>` | | Colour output: `auto`, `always` or `never`. `--ansi always` forces colour even into a pipe or file and overrides `NO_COLOR`; `--ansi auto` honours `NO_COLOR` and TTY detection. |
| `--env-file <PATH>` | | Env file(s) for interpolation. External extends chains retain the root compose file's resolved env paths. Repeatable; later files win. A relative path is read from the working directory, not the compose file's. Replaces `.env` rather than adding to it. Process environment takes precedence. `COMPOSE_ENV_FILES` (comma-separated) is the same list. A value in an env file can refer to the process environment and to the keys before it (`B=${A} World`, `${X:-fallback}`); a single-quoted value stays literal. `COMPOSE_FILE`, `COMPOSE_PATH_SEPARATOR`, `COMPOSE_PROJECT_NAME` and `COMPOSE_PROFILES` can be set in these files too: a flag wins over the process environment, and that over the file. The variables it defines interpolate the compose file and the `env_file:` entries of the services, and a bare `environment:` key takes its value from them; they are not added to the environment of a `run` container. |
| `--no-warn` | | Suppress the advisory warnings: the client-address notice for published ports and the notes about what rootless Podman cannot honour. It does not silence the security warnings, which `up`, `create`, `run`, `exec`, `config`, `generate quadlet` and the rest print on every run: host namespaces and privilege (`network_mode: host`, `privileged: true`, `pid`/`ipc`/`uts`/`cgroup: host`, `userns_mode: host`, and a `container:` or `service:` namespace shared with another container) and a port published on every interface. `config` honours the switch like `up`. |
| `--dry-run` | | Show what a command would do and change nothing: no request that is not a read reaches Podman, and nothing is written on the host. The commands that only read (`ps`, `config`, `ls`, `images`, `volumes`, `audit`, `version`, `port`, `logs`, `events`, `egress events`, `stats`, `generate quadlet` to stdout, `autostart status`) run as usual, `autostart install` prints the unit and the actions it would run, on Linux only (elsewhere it refuses, as `autostart` describes); `autostart rebuild`, and `autostart uninstall` with or without `--purge`, print the actions they would take and change nothing (`rebuild` refuses on Windows and macOS, as `autostart` describes). Every other command refuses with an error that names it and exits 2, before it touches anything, rather than ignoring the flag. A `--dry-run` written after the command of `run` or `exec` belongs to that command, so podup refuses it instead of running; put the flag before the command name. |
| `-h, --help` | | Per-command help, including inherited global options. `help [COMMAND]` shows command-specific help without those global options. |
| `-V, --version` | | Print `podup version vX.Y.Z`. Same as `podup version`. |

**Profiles activate their dependencies.** A service left out by profile filtering still starts when a running service declares `depends_on` on it, transitively. docker compose rejects that file instead. See [docker-migration.md](docker-migration.md#a-depends_on-target-behind-an-inactive-profile).

**Identity colours.** Service names keep consistent colours across commands: 20 on truecolor/256color terminals or Windows, otherwise six ANSI colours. `--ansi` and `NO_COLOR` control colour output. Status colours distinguish created/healthy, removed/failed and stopped resources.

## Defaults

| Compose key | Default | Notes |
|---|---|---|
| `logging` | `driver: k8s-file` + `max-size: 10m` | Use journald to delegate rotation; `max-size: -1` removes this cap but host `log_size_max` may still apply. Positive `max-size` or a `path` without driver selects k8s-file; nonpositive/absent size keeps the host driver. Podman keeps no rotated history. Quadlet uses the same default. |

## Lifecycle

`pre_start` runs one ephemeral init container per step, in list order, before the service container is created by `up`, `run` or `create`, and before a `watch` rebuild recreates it. Unset fields inherit from the service; collections are completed and explicit scalars replace inherited values. Each step must exit zero before the next step or the service proceeds. Failure names the service and step number (for example, `service 'web': pre_start step 1: exited with code 7`), blocks dependents and removes the init container. Init containers are removed after success too, regardless of `run --no-rm`. Restart policies and service lifecycle lists do not repeat init work. Steps inherit neither ports/expose nor static IP/MAC addresses; explicit step values are kept. Steps without their own image or build reuse the service image. A step that declares its own image does not inherit the service's build, and a step that declares its own build does not inherit the service's image: the step is pulled or built on its own. The one-off settings of a `run` (its command, `--entrypoint`, terminal, ad-hoc mounts and ad-hoc labels) describe the throwaway container and never reach the init steps; the user, working directory and environment do. A failed init leaves the previous service running. An already-running service is left alone; `up` runs init steps before starting an existing stopped service.

`create` runs init steps to completion but leaves the service container stopped. Quadlet export warns that `pre_start` is not exported: `ExecStartPre=` cannot represent a separate container per step.

`podup audit` walks the init steps too: each step is a container of its own and is reported under `<service>/pre_start[i]`, so a step that asks for `privileged: true` or mounts a host path is a finding about that step.

### `up`
Create and start all services (or only the named ones, plus their transitive `depends_on`). Accepts a trailing service list. Jobs are never started by `up`.

A container that already exists is left in place when two facts both hold: its recorded config hash equals what the compose file renders now, and the image it is bound to is still the image its service resolves to. Either changing replaces it. A service that mounts a relative host path also needs its container to have been created from the same project directory, since the same file mounts other files from another one. `--no-recreate` keeps an existing container regardless; `--force-recreate` replaces it regardless.

A replacement is created under the name `<container>-podup-new` and takes the name once the old container is stopped and removed. If the create fails, the old container keeps running as it was. If the removal is refused, the old container is started again and the error is reported.

The first `up` after upgrading replaces, once, the containers of services that use an external secret or config whose `name:` differs from its key, since that name now counts toward the config hash. The containers of other services are kept.

When `up` replaces an existing container, the services that declare `depends_on.<service>.restart: true` on it are restarted once it is up again, as `restart` does; `--no-deps` turns that off.

During this cascade, an optional service's restart failure is reported as a warning naming the service and does not fail `up`. A service is optional when it has at least one enabled dependent and every enabled dependent declares it `required: false`. A required restart failure fails `up`; downstream services in the cascade are skipped and reported once each, while independent branches still finish. A failed optional restart does not block later cascade services.

Dependency restarts are not persisted across failed `up` runs. If `up` replaces a dependency and then fails while removing surplus replicas or listing containers for the restart cascade, its dependents may remain running without a restart. A failure while starting another service does not lose the cascade: the dependents of what was replaced still restart, and `up` returns the original error. A later `up` may keep the replacement unchanged and therefore does not recover the missed restart. After correcting the failure, run `podup restart DEPENDENCY` without `--no-deps` to restart that dependency and its dependents that declare `restart: true`.

| Flag | Description | Default |
|---|---|---|
| `-d, --detach` | Run containers in the background. | off |
| `--build` | Build images before starting. | off |
| `-w, --watch` | After starting, watch for changes per `develop.watch`, and report the rules and each sync as `watch` does. | off |
| `--remove-orphans` | Remove containers for services no longer in the file. | off |
| `--no-recreate` | Leave existing containers as they are: a stopped one is started without applying configuration changes. | off |
| `--force-recreate` | Recreate containers even if their config is unchanged. | off |
| `--no-deps` | Do not start the `depends_on` services of the named services. | off |
| `-t, --timeout <SECS>` | Seconds to wait for a container to stop when recreating; `-1` waits without limit. | Podman default |
| `--scale <SERVICE=N>` | Override a service's replica count for this run. Repeatable; N is a whole number of at least 1, so `0` and `+3` are refused (use `down` or `stop` to remove a service). | from file |
| `--pull <POLICY>` | Pull policy before starting: `always`, `missing`, `never`, `newer`, `build`. (`newer` is Podman's extension.) | per service; otherwise `missing` |
| `--no-build` | Do not build images, even for services with a `build:` section. | off |
| `--quiet-pull` | Suppress image-pull progress output. | off |
| `--wait` | Wait until services are running/healthy before returning. | off |
| `--wait-timeout <SECS>` | The whole budget, in seconds, of the wait of `--wait`: it extends a service's own health budget when longer and ends the wait when spent. | no additional overall cap |
| `--no-start` | Create the containers but do not start them. | off |
| `--timestamps` | Prefix attached log lines with a timestamp (ignored with `-d`). | off |
| `-V, --renew-anon-volumes` | Recreate anonymous volumes instead of keeping the previous ones. | off |
| `--abort-on-container-exit` | Stop every container as soon as any of them exits; the process exit status is that container's exit code. Cannot be combined with `-d`, `--wait`, or `--watch`. | off |
| `--exit-code-from SERVICE` | Return the named service's exit code as podup's own. Implies `--abort-on-container-exit`; a service that does not exist in the compose file is rejected before any container is created. | off |
| `--abort-on-container-failure` | Stop every container as soon as one exits with a non-zero status; the process exit status is that container's exit code. A container that exits cleanly does not end the run. Cannot be combined with `-d`, `--wait`, or `--watch`. | off |
| `--no-color` | Monochrome output: no colour in anything `up` prints, whatever `--ansi` says. | off |
| `--no-log-prefix` | Print attached log lines without the `service \|` prefix. | off |
| `--attach SERVICE` | Follow the logs of only this service, instead of the named services. Repeatable; a name that is not a service is rejected before anything starts. A service with `attach: false` stays unattached. Cannot be combined with `--attach-dependencies`. | named services |
| `--no-attach SERVICE` | Do not follow the logs of this service. Repeatable; wins over `--attach`. | none |
| `--attach-dependencies` | Also follow the logs of the dependencies of the named services. Without it only the named services are followed; with no service named every service is. Cannot be combined with `--attach`. | off |
| `--quiet-build` | Suppress the output of the builds `up` runs; a failed build still reports its error. | off |
| `--always-recreate-deps` | Recreate the containers of the services that were not named on the command line even when they are unchanged. With no service named there is nothing to single out. Cannot be combined with `--no-recreate`. | off |
| `-y, --yes` | Accepted for compatibility. `up` never asks for confirmation, so there is nothing to answer. | off |

An attached `up` keeps following a container whose restart policy starts it again (`always`, `unless-stopped`, or `on-failure` after a non-zero exit). The follow starts again from the moment the previous output ended, so a line written in that second can be printed twice. The project is stopped only once no followed container has run again within five seconds of its output ending. Under `--abort-on-container-exit`, `--abort-on-container-failure` or `--exit-code-from` the first stop ends the attach, and a restart does not count.

`--wait` implies `-d` and checks every replica of each selected service. Each service is polled for its own budget (interval × retries + start_period). `--wait-timeout` is the whole budget of the wait, as it is for `start --wait`: it extends a service's budget when it is longer and ends the wait when it is spent. The pull, build and create before the wait are not part of it, and a `service_healthy` wait that gates a dependent inside `up` keeps its own budget. `docker compose up --wait --wait-timeout` does not extend the budget: it fails as soon as the runtime marks the container unhealthy (1.8 s with two retries and a 30 s timeout, measured against the same Podman 6.2.0 socket) and caps the wait at the timeout while retries remain.

A container that ends while podup waits for it fails the wait instead of waiting out the budget. When Podman reports that the kernel killed it for running out of memory, the error says so and names `mem_limit`; raise it, or lower what the service uses. An exit code of 137 on its own only means SIGKILL, so it is reported as an exit code and nothing more is claimed. Podman keeps that fact only while the container exists and has not restarted since, so it is no history: a container that was removed and created again is no longer known to have been killed for memory.

A service with no healthcheck is ready when it is running. If its restart policy can start it again (`always`, `unless-stopped` or `on-failure`), podup keeps reading it for three seconds and fails the wait when the restart count rises or the container is between two runs, so a service in a crash loop does not pass; the error names the container, the restarts and the last exit code. A one-shot under `restart: "no"` that ends with status 0 passes and one that ends with another status fails. `docker compose up --wait` reads the state once: against the same Podman 6.2.0 socket it returns 0 for `sh -c 'sleep 1; exit 3'` under `restart: unless-stopped`, and it fails with `exited (N)` for any container that has ended when it looks, a status 0 included, which podup accepts.

With `missing`, an observed local image skips redundant pulls. `always`/`newer` and platform-pinned services still pull; build services use or build their local image.

```bash
podup up -d --build
```

### `down [SERVICE...]`
Stop and remove containers, networks, and (with `-v`) volumes. A container started by hand from an image that carries podup's labels, such as one an earlier podup built, is not a container of the project: `down` leaves it running, and `--remove-orphans` does not remove it either. With service names, only the containers of those services are stopped and removed: the networks, the pod and the volumes are shared with the services that stay, so they are left alone, `-v` is refused, and `--rmi` removes only the images of the named services. A name the file does not declare is an error raised before anything is removed, and naming services needs a compose file (`podup -p NAME down SERVICE`, with the project flag before the command, refuses it by label alone). With `-v`, podup removes the project's named volumes and the data in them; volumes declared `external: true` are left alone (measured on 2026-09-19).

| Flag | Description | Default |
|---|---|---|
| `-v, --volumes` | Also remove named volumes declared in the compose file. | off |
| `--remove-orphans` | Remove containers for services no longer in the file. | off |
| `--force` | Run `-v` or `--remove-orphans` even when the project was created from another directory (a second checkout, or `COMPOSE_PROJECT_NAME` in another `.env`); without it they are refused, because they would remove that directory's volumes or containers. | off |
| `--rmi <SCOPE>` | Also remove service images: `all`, or `local` (only the images built from a `build:` section that set no `image:` tag of their own). The image removed for a service with `build:` and no `image:` is the project-scoped `<project>-<service>:latest`; the names in its `build.tags` are kept. | keep images |
| `-t, --timeout <SECS>` | Seconds to wait for containers to stop before killing them; `-1` waits without limit for a container that ignores SIGTERM. | Podman default |

### `create`
Create the containers for services without starting them. Accepts a trailing service list.

| Flag | Description | Default |
|---|---|---|
| `--build` | Build images before creating containers. | off |
| `--force-recreate` | Recreate containers even if their config is unchanged. | off |
| `--no-recreate` | Leave existing containers in place. | off |
| `--no-deps` | Do not create the `depends_on` services of the named ones. | off |
| `--pull <POLICY>` | Pull policy before creating: `always`, `missing`, `never`, `newer`, `build`. | per service; otherwise `missing` |
| `--no-build` | Do not build images, even for services with a `build:` section. Cannot be combined with `--build`. | off |
| `--scale <SERVICE=N>` | Override a service's replica count for this run. Repeatable; N is a whole number of at least 1, and a service the file does not declare is rejected before anything is created. | from file |
| `--remove-orphans` | Remove containers for services no longer in the file. | off |
| `--quiet-pull` | Suppress image-pull progress output. | off |

### `start`
Start existing stopped containers. Accepts a trailing service list. `start --wait` extends the readiness wait by the timeout given; a `depends_on: {condition: service_healthy}` wait inside an `up` is not.

| Flag | Description | Default |
|---|---|---|
| `--wait` | Wait until services are running/healthy before returning. | off |
| `--wait-timeout <SECS>` | The whole budget, in seconds, of the wait of `--wait`: it extends a service's own health budget when longer and ends the wait when spent. | no additional overall cap |

### `stop`
Stop running containers without removing them. Accepts a trailing service list.

| Flag | Description | Default |
|---|---|---|
| `-t, --timeout <SECS>` | Seconds to wait for containers to stop before killing them; `-1` waits without limit for a container that ignores SIGTERM. | Podman default |

### `restart`
Restart service containers (default: all, or the named ones).
Restart reuses the existing containers and does not apply compose changes (ports, environment, image); use `up -d` for that.

| Flag | Description | Default |
|---|---|---|
| `-t, --timeout <SECS>` | Seconds to wait for containers to stop before killing them; `-1` waits without limit for a container that ignores SIGTERM. | Podman default |
| `--no-deps` | Do not cascade-restart dependents that declare a `depends_on` restart condition. | off |

### `build`
Build or rebuild service images (optionally only the named services).

| Flag | Description | Default |
|---|---|---|
| `--no-cache` | Do not use the build cache. | off |
| `--pull` | Always attempt to pull a newer base image. | off |
| `--build-arg <KEY=VAL>` | Set a build-time variable. Repeatable. | none |
| `--progress <STYLE>` | `auto`, `plain` or `tty`. Validated but inert; see [accepted for compatibility](#accepted-for-compatibility). | none |
| `--push` | Push each built image to its registry after a successful build. | off |
| `-q, --quiet` | Suppress the build output. | off |
| `--with-dependencies` | Also build the services the named ones depend on, transitively. | off |

Build progress goes to stderr. A terminal board shows each image's step and recent output; failure prints the full stream. `up --build` shares that board. Other stderr sinks receive stream lines prefixed by image tag. Image IDs go to non-terminal stdout only.

On Windows every file and folder of the build context is sent as executable (mode `0755`), because a Windows file has no executable bit to send; a script copied with `COPY` runs in the image without a `chmod`. `COPY --chmod=` sets an exact mode. On Linux and macOS the real mode is sent. A script saved with CRLF line endings still fails, with `not found`, because its first line ends in a carriage return: save it with LF line endings.

podup writes no label of its own on the images it builds: a container started from such an image would inherit the label and could be taken for a container of the project. Images built by an earlier podup keep the labels they were built with. The intermediate stage images of a multi-stage build are untagged and unlabelled, so they are reclaimed as dangling images by `podman image prune`, and `podman image prune --filter label=podup.project=<project>` no longer reclaims them.

In the reported no-user-systemd WSL case, failed builds may need `cgroup_manager = "cgroupfs"`; see the migration guide's Windows section. On failure podup adds this hint if the API reports systemd as the cgroup manager.

## Inspection

### `ps`
List project containers.

| Flag | Description | Default |
|---|---|---|
| `-a, --all` | Include stopped containers. | running only |
| `-q, --quiet` | Print container IDs only. Conflicts with `--format`, `--services` and `--all-services`. | off |
| `--format <FMT>` | `table`, `json` (a JSON array), or `ndjson` (one Compose-shaped object per container, sorted by Name). | `table` |
| `--status <STATE>` | Match container state/status by case-insensitive prefix. Repeatable; folded together with any `status=` from `--filter`. | all |
| `--filter <KEY=VAL>` | `name=<NAME>` or `status=<STATE>`. An unknown key is an error. | none |
| `--services` | Print distinct services of the selected containers, sorted, one per line. Applies the same container filters as the table. | off |
| `--all-services` | Print configured services in file order, one per line, restricted by positional SERVICE names. Needs no Podman socket and refuses an unknown service or `--filter` key like the table. Conflicts with `--quiet`, `--format` and `--services`. | off |
| `-s, --size` | Add a SIZE column with each container's on-disk footprint. | off |

An empty result prints `no containers` on stderr and leaves stdout empty in table output. Under `--format json` an empty result is `[]`; under `-q/--quiet` neither the note nor a row is printed.

A container started by hand from an image podup built carries that image's `podup.project` and `podup.service` labels but no `podup.config-hash`, which podup writes on the containers it creates and on those its generated Quadlet units start. `ps`, `stats` and `ls` still list such a container under the service and project of those labels, because they read the labels alone; `up`, `down`, `scale`, `start`, `stop` and `restart` leave it alone, and `--remove-orphans` does not remove it.

Positional `SERVICE` names restrict the selected services. Services without containers, and containers with no service label, are omitted by `--services`, and control characters in a label are escaped; use `--all-services` to include them. Empty NDJSON and service lists print nothing on stdout. NDJSON uses empty strings for unavailable command and network names and for an unrequested size, and `null` for Publishers when no ports exist.

### `ls`
List podup compose projects on the host. Needs no compose file.

| Flag | Description | Default |
|---|---|---|
| `-a, --all` | Include stopped projects. | running only |
| `-q, --quiet` | Print project names only. Conflicts with `--format`. | off |
| `--format <FMT>` | `table` or `json`. | `table` |
| `--filter <FILTER>` | Keep only projects matching a predicate: `name=<NAME>` or `status=<running\|exited>`. Repeatable. | none |

An empty result prints `no projects` on stderr and leaves stdout empty in table output. Under `--format json` an empty result is `[]`; under `-q/--quiet` neither the note nor a row is printed.

### `logs [SERVICE...]`
View container output for the named services (or all).

| Flag | Description | Default |
|---|---|---|
| `-f, --follow` | Stream new output. | off |
| `-n, --tail <N>` | Show the last N lines. `all` opts back into the full stream. | 100 |
| `--since <TIME>` | Show logs since a timestamp or relative time (e.g. `10m`). | start |
| `--until <TIME>` | Show logs before a timestamp or relative time. | end |
| `-t, --timestamps` | Prefix each line with an RFC3339 timestamp. | off |
| `--no-color` | Monochrome prefix even on a colour-capable stdout. | off |
| `--no-log-prefix` | Drop the `{service} \| ` tag entirely. | off |
| `--index <N>` | Show only replica N (1-based) of a scaled service, by its number. A number no replica holds fails the command. | all replicas |

With `-f`, a container that its restart policy starts again is followed again, and the lines it writes after the restart are printed. The follow resumes from the time of the last line printed, so no line is printed twice. A stream that ends while the container still runs, as at the `--until` bound, ends the follow. After a stop the follow waits up to five seconds for the policy to start the container again, so a stop made by hand ends the follow five seconds later. It ends when the container is removed, or when it stops and its policy does not start it again. A failure to read the container's state, or to open its log again while it may still run, is an error.

### `events [SERVICE...]`
Stream Podman events for this project's containers. The default output is one `TIME TYPE ACTION NAME` line per event; the timestamp is the engine event's time in the local zone (UTC marked `Z` if no zone is available; missing times are blank). `--format json` emits one object per line (NDJSON) with an added `Action` field (the original `status` stays), normalized image-remove/death verbs, and `exitCode` copied only for `died` events. `--json` is a hidden deprecated alias for `--format json`. With one or more service names the feed is narrowed client-side to events for those services; an unknown name fails with `service 'NAME' not found` before the stream is opened.

| Flag | Description | Default |
|---|---|---|
| `--format <FMT>` | `table` (a plain `TIME TYPE ACTION NAME` summary) or `json`. | `table` |
| `--filter <FILTER>` | Keep only events matching a predicate (`KEY=VALUE`). Repeatable. Forwarded to libpod; an unknown key is rejected by the engine. | none |
| `--since <TIME>` | Only stream events at or after this timestamp or relative time. | stream start |
| `--until <TIME>` | End of the window. Only closes the feed when paired with `--since` and already elapsed. | no end |

**Bounding a feed needs both flags.** A past window such as `--since 2h --until -1h` ends the feed (measured on Podman 6.2.0 on 2026-11-22 with `--since 30s --until -1s`); `--until` alone, `--since` alone, and any `--until` in the future leave it following indefinitely. podup warns when `--until` is given without `--since`. This also decides the exit code; see [Exit status](#exit-status).

### `egress`
Inspect the egress proxies of this project. Its one subcommand is `events`.

### `egress events [SERVICE...]`
Print the connections this project's egress proxies refused or could not make, read from the logs of their `<service>-egress` containers. Each refusal is one record; allowed connections are not printed. `SERVICE` names the services that declare `x-podup-egress`, not the proxy containers. With none given, every active service that declares it is read. A named service that declares no `x-podup-egress` is left out; when no named service declares it, the command logs a warning and prints nothing. A file in which no service declares `x-podup-egress` is an error. An unknown service name fails before any request.

The table format prints a header line before the first record; with no records it prints nothing. `--format json` prints one object per line and no header. A bounded read prints its records in time order. A followed read prints them as they arrive. Each record's fields, the notices the report can carry and what the report leaves out are in [docs/egress.md](egress.md#what-the-proxies-refused).

| Flag | Description | Default |
|---|---|---|
| `--format <FMT>` | `table` (aligned columns under a header) or `json` (one object per line). | `table` |
| `-f, --follow` | Print the records already logged, then each new one as it arrives. Cannot be combined with `--tail`. The read ends when every proxy it reads has ended; with no proxy running, it prints the logs already held and ends, without waiting for a proxy to start. | off |
| `-n, --tail <N>` | Keep the last N refusals: a non-negative integer, or `all`. Notices (gaps, skipped lines, proxy errors) are always kept and do not count toward N. | `all` |
| `--since <TIME>` | Only records from this timestamp or relative time on, by the time the engine gave each log line (e.g. `30m`, or `2026-01-01T00:00:00`). A relative time counts back from now. A negative value is refused. | start of the logs |
| `--until <TIME>` | Only records up to this timestamp or relative time, by the same clock as `--since`. | end of the logs |

The window reaches Podman as the log request's `since` and `until`, so it is applied to the time the engine gives each log line. A record's `time` field is the time the proxy wrote in its own line, which can differ. Exit status is described in [commands-reference.md](commands-reference.md#exit-status).

### `top [SERVICE...]`
Show the running processes of service containers.

| Flag | Description | Default |
|---|---|---|
| `--format <FMT>` | `table` or `json` (an array of `{Container, Titles, Processes}`). | `table` |

### `stats [SERVICE...]`
Live resource usage (CPU, memory, network, block I/O, PIDs) for service containers. On a terminal the table repaints in place; anywhere else each frame is appended. `--format json` never repaints.

| Flag | Description | Default |
|---|---|---|
| `--no-stream` | Print one snapshot and exit. | stream |
| `-a, --all` | Include non-running containers as zeroed rows. | running only |
| `--no-trunc` | Do not truncate long container names. | truncate at 32 |
| `--format <FMT>` | `table` or `json`. While streaming, `json` is NDJSON. | `table` |

### `port <SERVICE> <PRIVATE_PORT>`
Print the public binding for a port.

| Flag | Description | Default |
|---|---|---|
| `--proto <PROTO>` (alias `--protocol`) | `tcp` or `udp`. | `tcp` |
| `--index <N>` | Target this replica (1-based) of a scaled service. | 1 |

### `images`
List images used by services.

| Flag | Description | Default |
|---|---|---|
| `-q, --quiet` | Print image IDs only. Conflicts with `--format`. | off |
| `--format <FMT>` | `table` or `json`. | `table` |

An empty result (no services with `image:` or `build:`) prints `no images` on stderr and leaves stdout empty in table output. Under `--format json` an empty result is `[]`; under `-q/--quiet` neither the note nor a row is printed.

### `volumes [SERVICE...]`
List the project's named volumes. `EXTERNAL` is highlighted when it reads `yes`: podup neither creates nor deletes an external volume, so those are the ones a `down -v` leaves standing.

| Flag | Description | Default |
|---|---|---|
| `-q, --quiet` | Print volume names only. Conflicts with `--format`. | off |
| `-s, --size` | Add SIZE and RECLAIMABLE columns. | off |
| `--format <FMT>` | `table` or `json`. | `table` |

## Container operations

### `run <SERVICE> [COMMAND...]`
Run a one-off command in a new container for the service, or for a job of the same name (see [Jobs](commands-reference.md#jobs)).

| Flag | Description | Default |
|---|---|---|
| `--rm` | Remove the container after it exits. | on |
| `--no-rm` | Keep the one-off container after it exits. | off |
| `-d, --detach` | Run in the background. | off |
| `-e, --env <KEY=VAL>` | Set an environment variable. Repeatable. | none |
| `--env-from-file <FILE>` | Load environment variables from a `KEY=VALUE` file into the one-off container. Repeatable; later files win. A relative path is read from the working directory. Applied over the service's `environment:` and under `-e`. A missing or malformed file is an error that names it. | none |
| `--name <NAME>` | Override the container name. | generated |
| `-P, --service-ports` | Publish the service's declared ports. | off |
| `-l, --label <KEY=VAL>` | Add a label to the one-off container. Repeatable. | none |
| `-u, --user <NAME\|UID[:GID]>` | Run the command as this user. | service configuration, then image default |
| `-w, --workdir <PATH>` | Working directory inside the container. | service configuration, then image default |
| `--entrypoint <CMD>` | Override the image entrypoint. The value is split into words the way Compose splits a string `entrypoint:` (`sh -c` is two words, quotes group; see [Migrating](docker-migration.md)); an empty value clears the entrypoint. Given with no command, it also drops the `command:` of the service. | service configuration, then image default |
| `-v, --volume <SPEC>` | Bind-mount an extra volume. Repeatable. | none |
| `-p, --publish <SPEC>` | Publish an extra port. Repeatable. | none |
| `-i, --interactive` | Keep STDIN open and attach it to the command. With a terminal on both stdin and stdout the command gets a live terminal. Otherwise the standard input is forwarded to the command and closed when it ends, as `podman run -i` does. Without this flag the standard input is not sent to the command, and a pipe or file there is ignored (a debug line says so). With `-d` the input stays open and nothing is attached. | off |
| `-T, --no-TTY` (alias `--no-tty`) | Disable pseudo-TTY allocation. | off |
| `--no-deps` | Do not start the `depends_on` services before running. | off |
| `--remove-orphans` | Remove containers for services no longer in the file before running. A service name the file does not declare is refused before anything is removed. | off |

```bash
podup run --rm web sh -c 'echo hello'
```

> **Differs from docker on purpose.** `run` removes the container by default here; `docker compose run` keeps it unless `--rm` is passed.

A service with `build:` and `pull_policy: build` is rebuilt before a one-off runs, as `up` rebuilds it, so the container starts from the current source. `--no-build` skips that rebuild, and a `--pull` override replaces the `build` policy.

A one-off runs once: neither `restart:` nor `deploy.restart_policy` of the service applies to it, and it does not take the service name or the network aliases of the service, so a lookup of the service does not reach it (`docker compose run` needs `--use-aliases` for that, and podup has no such flag). Attached `run` removes its container by default; use `--no-rm` to keep it. Detached `run` keeps it. TTY allocation requires both stdin and stdout to be terminals; `-T` or `-d` disables it. A PTY merges stdout/stderr and uses CRLF, so redirects and pipes use ordinary streams. A SIGINT or SIGTERM sent to an attached `run` is passed on to the container, and `run` waits for the command to end, removes the container as usual and exits with the command's status; a command that ignores the signal keeps running. A signal that arrives when there is no running command to take it, such as during the cleanup or with `-d`, ends `run` with 130 (SIGINT) or 143 (SIGTERM) once that work is done.

### `exec <SERVICE> <COMMAND...>`
Execute a command in a running service container.

| Flag | Description | Default |
|---|---|---|
| `-e, --env <KEY=VAL>` | Set an environment variable. Repeatable. | none |
| `-u, --user <NAME\|UID[:GID]>` | Run the command as this user. | container default |
| `-w, --workdir <PATH>` | Working directory inside the container. | container default |
| `--privileged` | Give extended privileges to the command. | off |
| `-d, --detach` | Run the command in the background. | off |
| `-T, --no-tty` (alias `--no-TTY`) | Disable pseudo-TTY allocation. | off |
| `--index <N>` | Target this replica (1-based) of a scaled service. | 1 |

`podup exec db psql` is interactive when stdin and stdout are terminals. `-T` disables TTY allocation; there are no `-i`/`-t` flags. Pipes and redirects use ordinary streams. On Windows the end of a piped input is passed to the command as the end of its input, so `echo hello | podup exec -T app cat` ends when the input ends. This works when podup talks to `podman machine` through its named pipe in message mode, which is the default; on a pipe in byte mode podup logs at debug level that the end cannot be signalled, and a command that reads to the end then keeps waiting.

Standard input is a separate matter from the pseudo-terminal: a pipe or a redirected file is sent to the command, which then sees the end of that input when the file is exhausted. A terminal is not sent on a non-interactive session, so a command started that way reads an empty input rather than waiting for the operator.

A SIGTERM, SIGINT or SIGHUP sent to `podup exec` is passed on to the command in the container, and `podup exec` waits for the command to end and exits with its status, so a command that handles the signal and exits with its own code is reported with that code. A command that ignores the signal keeps running, and so does `podup exec`; send SIGKILL or SIGQUIT to end podup alone. In an interactive session Ctrl-C reaches the command as a keystroke. `docker compose exec` ends on the signal with status 130 and leaves the command running in the container (measured against the same Podman 6.2.0 socket).

```bash
podup exec -u root web sh
podup exec -T db psql < dump.sql
```

### `cp <SRC> <DST>`
Copy files between a container and the host. Use `SERVICE:PATH` for the container side.

| Flag | Description | Default |
|---|---|---|
| `--index <N>` | Target this replica (1-based) of a scaled service. | 1 |
| `-L, --follow-link` | Follow symlinks in the host source before copying into the container. | off |
| `-a, --archive` | Accepted for compatibility (no effect under rootless Podman). | off |

On Windows every file and folder copied into a container is sent as executable (mode `0755`), as in `build`. A container-to-host copy to Windows refuses names Windows cannot hold; see [`cp` names on Windows](commands-reference.md#cp-names-on-windows).

### `attach <SERVICE>`
Attach to a service container's output (stdout/stderr), streaming it until the container exits or you detach. Output only; stdin is never attached.

| Flag | Description | Default |
|---|---|---|
| `--index <N>` | Target this replica (1-based) of a scaled service. Without it, the lowest-numbered running replica. | 1 |
| `--no-stdin` | Accepted for compatibility; stdin is never attached anyway. | off |
| `--sig-proxy [<BOOL>]` | Accepted for compatibility; no effect. | off |
| `--detach-keys <KEYS>` | Accepted for compatibility; no effect. | none |

### `kill [SERVICE...]`
Send a signal to service containers.

| Flag | Description | Default |
|---|---|---|
| `-s, --signal <SIG>` | Signal to send. | `SIGKILL` |
| `--remove-orphans` | Then remove containers for services no longer in the file. | off |

### `rm [SERVICE...]`
Remove stopped service containers. A container that is running or paused is skipped with a warning and the command still exits 0, so one `rm` removes the stopped ones and leaves the others; `-f` removes it anyway, and `-s` stops it first.

| Flag | Description | Default |
|---|---|---|
| `-f, --force` | Remove even running containers (stop first). | off |
| `-v, --volumes` | Also remove anonymous volumes attached to them. | off |
| `-s, --stop` | Stop the containers (gracefully) before removing them. | off |

### `pause [SERVICE...]` / `unpause [SERVICE...]`
Pause running service containers, or resume paused ones. `resume` is an alias for `unpause`.

### `wait [SERVICE...]`
Block until the named service containers (default: all) stop, printing one line per container as it exits.

| Flag | Description | Default |
|---|---|---|
| `--format <FORMAT>` | `table` for the aligned columns, or `json` for NDJSON. | table |

A project with nothing to wait on prints nothing and exits 0.

### `scale <SERVICE=N>...`
Set the number of running containers for one or more services, creating missing replicas and removing surplus ones. A service that publishes a **fixed host port** cannot be scaled past one replica; the command fails fast and tells you to drop the host port (`- "80"`, so Podman assigns one per replica), front it with a reverse proxy, or stay at one replica.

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

### `export <SERVICE>`
Export a service container's filesystem as a tar archive.

| Flag | Description | Default |
|---|---|---|
| `-o, --output <FILE>` | Write to a file instead of stdout. | stdout |
| `--index <N>` | Select a replica (1-based) of a scaled service. | 1 |

## Images

<a id="pull-service"></a><a id="push-service"></a>[Open this section](commands-reference.md#images).

## Generate

<a id="generate-quadlet"></a>[Open this section](commands-reference.md#generate).

## Watch

<a id="watch"></a>[Open this section](commands-reference.md#watch).

## Maintenance

<a id="config"></a><a id="audit"></a><a id="completions-shell"></a><a id="update"></a><a id="autostart-alias-boot"></a><a id="version"></a><a id="aliases"></a><a id="override-discovery"></a>[Open this section](commands-reference.md#maintenance).

## Progress output

[Open this section](commands-reference.md#progress-output).

## Diagnostics

[Open this section](commands-reference.md#diagnostics).

## Environment

<a id="compose-and-connection"></a><a id="runtime-colour-config"></a>[Open this section](commands-reference.md#environment).

## Podman extensions

<a id="auto-update"></a><a id="pods"></a><a id="healthcheck-timing-on-a-service_healthy-gate"></a>[Open this section](commands-reference.md#podman-extensions).

## Accepted for compatibility

[Open this section](commands-reference.md#accepted-for-compatibility).

## Exit status

[Open this section](commands-reference.md#exit-status).
