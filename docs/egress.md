# Egress declarations: `x-podup-egress`

A service that declares `x-podup-egress:` may connect only to the destinations
its list names. Podup places it on internal networks only and generates one
proxy container for it, named `<service>-egress`. The proxy is the only
container with a route out; the service's own networks have none.

The networks `egress-in-<service>` and `egress-out-<service>` belong to podup:
only the proxy and the service, with its own init steps, may join the first,
only the proxy the second; and a file where another container names one of
them, takes the proxy's network namespace or names its live network, is refused. A container that takes the network namespace of the service is, for the network, the service: its way out is the same proxy, and it reaches the service without passing through the proxy.

Its `pre_start` steps run on the service's generated inbound network. A step
reaches the outside through the proxy only when it declares the same
`x-podup-egress:` list as its service. A step that declares nothing has no
route out, so a migration step that downloads something must declare the list.
A step that names its own networks is not attached to the proxy, so it has no route out even when it declares the list; leave its networks out to route it through the proxy.
A service that declares the list may name only networks declared `internal: true`
and not `external:`. A service with no `networks:`, one that names `default`, and
one on a network without `internal: true` are refused at load, naming the service
and the network; so a declaring service has no route out except its proxy.
The same holds for the service's `pre_start` steps: a step that names its own networks must name only networks declared `internal: true` and not `external:`, and one that names `default` or a routed network is refused at load.

## Entries

- `host:` with optional `ports:` (default `443`) allows a name, a `*.` wildcard
  or an address through the proxy. The proxy variables (`HTTPS_PROXY`,
  `HTTP_PROXY` and their lowercase forms) point the service at the proxy;
  `NO_PROXY` lists the services it shares a network with, then the names of its
  `tcp:` entries that are not left out as described below.
- `tcp: "HOST:PORT"` forwards one TCP destination. The service reaches it by
  the host name on its internal network, not through the proxy. When the list
  also has a `host:` entry, the name is listed in `NO_PROXY`, unless a `host:`
  entry allows that name or a name under it, or the name lies under a wildcard's
  domain. `NO_PROXY` matches a name and every name under it, so listing such a
  name would send the allowed names straight to the network, where the owner has
  no route. Such a name is left out. A client that honours the proxy variables
  then sends it to the proxy, which refuses it unless a `host:` entry allows it,
  so only a client that ignores those variables reaches it.

A `host:` or `tcp:` value that the proxy cannot read as one host (a line break,
a space, a `#`) is refused when the file is loaded.

## `tcp:` names are resolved when `up` runs

Each `tcp:` name is looked up once per `up`, with the resolver of the machine
podup runs on, as a fully qualified name, with a deadline of 5 seconds. Every
address returned is checked with the rule the proxy applies to its
destinations. That rule refuses: the unspecified address, loopback, private
ranges, carrier-grade NAT, link-local, multicast, reserved ranges, addresses
that carry another address inside them, and the cloud metadata addresses. A
`tcp:` entry marked `private: true` lifts private and shared ranges only; see
[Private destinations](#private-destinations).

If any address returned is refused, the rule is refused as a whole. If the name
resolves to nothing, the lookup fails, or it does not answer within 5 seconds,
the rule cannot be written. In each case `up` stops before it changes any
container, and the message names the service, the name, and the reason.

The proxy never resolves a `tcp:` name itself. Its rules file carries the name
and the addresses on a `fixed` line, and the proxy connects to those addresses
in order. A literal address (`tcp: "203.0.113.7:9000"`) is written as a
`forward` line and needs no lookup. A literal address that the proxy refuses,
such as a private one written without `private: true` (`tcp: "10.0.0.5:5432"`),
is refused when the file is read, with the reason. The file is read by every
command, so `down`, `ps` and `logs` also stop with this message until such an
entry is marked or removed. A stack that already declares a private literal
address without the mark must be edited before podup can stop or inspect it.

- `config` and `config --hash` do not look names up. They show the name; the
  addresses are a fact of a run.
- An unchanged answer changes nothing on a repeated `up`.
- When the addresses change, only the proxy is replaced. The service it serves
  is restarted in place, keeping its container.

Repeat `up` when a destination moves. A run that starts only the proxy, such as
`up SERVICE-egress`, resolves the names of the service it serves in the same way.

`podup up` waits up to 10 seconds for the proxy to be ready; if it exits or does not become ready, `up` ends with an error that shows its last log lines.

## Private destinations

A `host:` or `tcp:` entry with `private: true` lets the proxy reach private and
shared addresses (the private ranges and carrier-grade NAT, and their IPv6
forms) for that entry only, such as a database on the owner's own network. Nothing
else is lifted: loopback, link-local, the cloud metadata addresses, multicast,
the unspecified address and the reserved ranges stay refused, marked or not.

Without the mark a private address is refused, and the message says to set
`private: true` on the entry. Two `tcp:` entries that name the same destination
must carry the same mark; one marked and one not is refused. A `host:` entry
marked private is written in version 2; a `tcp:` entry marked private needs
version 3, which the pinned proxy does not read yet, so `up` refuses it (see
Rules file).

A marked name says nothing about the address: whoever controls the name, or its
DNS, chooses the private address the proxy reaches. A marked `host:` name is
resolved at every connection; a marked `tcp:` name once per `up`. Prefer an
address.

Entries add up: a `*.` wildcard with `private: true` covers every name under it,
also a name that another entry lists without the mark.

## Rules file

The proxy reads its rules from the `egress-<service>` config, which podup
writes in version 2 (`podup-egress 2`). Version 2 adds
`fixed LISTEN NAME PORT ADDRESS...`: the listener, the name it stands for, the
port, and the addresses it connects to. The proxy reads version 1 files too,
without `fixed`. A file with any other version is refused.

Version 3 (`podup-egress 3`) adds the optional last word `private` to `forward`
and to `fixed`, which lets that line reach private and shared addresses, as an
`allow` line marked `private` does; loopback, link-local, metadata, multicast
and unspecified addresses stay refused. podup writes version 3 only when a
`tcp:` entry is private, and the pinned proxy reads only up to version 2, so `up`
refuses that entry until the image is updated; versions 1 and 2 are still read.
`podup config` prints the effective rules of each proxy.

A rendered file that is loaded again keeps its generated values only where they still match what the declaration produces now: when a peer joins or leaves the owner's network, the owner's `NO_PROXY` keeps the old peer list until it is removed from the file.

## One-off containers (`podup run`)

`podup run SERVICE ...` runs a one-off container with the service's networks
and proxy variables, so it reaches the network only through the service's
proxy. Its dependencies start first, including the proxy, so the `tcp:` names
are resolved as they are for `up`.

`podup run --no-deps` on a service that declares `x-podup-egress` is refused:
it would start the one-off without its proxy. Run it without `--no-deps`.

## When the proxy stops

The service keeps running. Its connections to proxied destinations fail while
the proxy is stopped, because the proxy variables point at a name that no
longer resolves. A direct connection to any address fails in any case: the
service's networks are internal. Starting the proxy again restores the routes.

## What the proxies refused

`podup egress events` prints what each proxy wrote about the connections it
refused or could not make. It reads the logs of the `<service>-egress`
containers of the services that declare `x-podup-egress`. Allowed connections
are not written to the report.

Each record is one JSON object per line with `--format json`. The table prints
the same fields as columns: TIME, SERVICE, EVENT, HOST, PORT, REASON, LINES and
DETAIL. The keys, in the order they are written:

- `v`: the record format version, `1`. Always present.
- `event`: `egress_denied` (refused by a rule, or turned away before a request),
  `egress_failed` (a connection that could not be made), `egress_gap` (a place
  where the report is incomplete) or `egress_skipped` (lines that were passed
  over). Always present.
- `time`: seconds since the Unix epoch, as the proxy wrote it in its line.
  Present when that line carried a time, and on the gap `history_truncated`.
  Absent on skipped lines and on the notices the command writes itself.
- `project`: the Compose project name. Always present.
- `service`: the service the proxy serves. Empty on `older_records_not_shown`.
- `host`, `port`: the destination the service asked for. Present on refusals and
  failures that name one; absent on `refused` lines and on connections closed
  before their request.
- `reason`: why the proxy refused or failed, such as `rule`, `private`,
  `connect_timeout` or `busy`; on a notice, the notice's reason. Always present.
- `detail`: more text where there is some: the proxy's own error text, the
  message of `older_records_not_shown`, or what to do about a skipped line.
- `lines`: a count. On a gap or a skipped class, the lines it covers; on
  `older_records_not_shown`, the refusals left out.

Text fields are cut to 253 bytes. A line the proxy wrote longer than 64 KiB is
not read and is counted as `malformed_line`.

One example of each kind, as the tests of the command write them:

```
{"v":1,"event":"egress_denied","time":1766000000,"project":"demo","service":"web","host":"api.example.com","port":443,"reason":"rule"}
{"v":1,"event":"egress_failed","time":2,"project":"demo","service":"web","host":"db.example.org","port":5432,"reason":"connect_timeout"}
{"v":1,"event":"egress_denied","time":2,"project":"demo","service":"web","reason":"busy"}
{"v":1,"event":"egress_gap","time":3,"project":"demo","service":"web","reason":"lines_dropped","lines":7}
{"v":1,"event":"egress_gap","time":1766000000,"project":"demo","service":"web","reason":"history_truncated"}
{"v":1,"event":"egress_gap","project":"demo","service":"web","reason":"malformed_line","lines":1}
{"v":1,"event":"egress_skipped","project":"demo","service":"web","reason":"unknown_kind","lines":1}
```

The notices are:

| Reason | Event | Meaning |
|---|---|---|
| `proxy_missing` | `egress_gap` | The service has no proxy container, for example after `down`. Its refusals are not in the report. |
| `proxy_not_running` | `egress_gap` | The proxy container is stopped. Its log is still read. In a followed read, the container stopped while the command followed it, and that proxy's feed ends there. |
| `proxy_error` | `egress_gap` | Text the proxy wrote on its standard error. The last five lines are kept, and they print after the records of their proxy. |
| `history_truncated` | `egress_gap` | The log does not begin with the proxy's `listening` line, so older lines are gone. `time` is the first line that remains. A read with `--since` does not report it, and a read with only `--until` does. A first line of another format version, or with no usable version, is counted as skipped and does not raise this notice. |
| `lines_dropped` | `egress_gap` | The proxy reports that it dropped `lines` lines at `time`. |
| `malformed_line` | `egress_gap` | `lines` lines were not read: not a JSON object, a repeated key, a missing field of their kind, or longer than 64 KiB. A bounded read reports the total once, at the end. A followed read reports the first one at once. |
| `stream_ended` | `egress_gap` | The log stream failed with an error, or in a followed read it ended while the container was still running or its state could not be read. The report is cut and the command exits 1. |
| `older_records_not_shown` | `egress_gap` | `--tail` left out `lines` older refusals. This is the only notice that is a choice rather than a loss. |
| `unknown_kind` | `egress_skipped` | Lines of this format version with an event this podup does not list. |
| `unknown_verdict` | `egress_skipped` | Lines with a verdict this podup does not read. A newer proxy wrote them; update podup. |
| `line_version_N` | `egress_skipped` | Lines of another format version `N`, which this podup does not read; update podup. Up to three versions are named, and the lines of any further version are counted as `line_versions_more`. |
| `no_usable_version` | `egress_skipped` | Lines whose `v` is not a whole number from 1 to 9999. |

A bounded read prints its records sorted by time, then by service name, then by
proxy in the order the proxies are read, then by place in that proxy's log. A
record with no time takes the time of the last timed record of its service, and
among the records at that time it comes after the timed records of its own
proxy. A service with no timed record at all comes after every timed record. The
`older_records_not_shown` notice comes first of the sorted records when it is
printed. The `proxy_missing` and `proxy_not_running` notices are printed as they
are found, before the sorted records and before `older_records_not_shown`.

A followed read prints each record as it arrives, so its order is the order of
arrival. It ends when every proxy it reads has ended. When no proxy container is
running, it prints the logs already held and ends; it does not wait for a proxy
to start.

The report covers what each proxy container's log still holds. That log is
capped by `logging: max-size` (10m by default, see [commands.md](commands.md#defaults)),
and Podman keeps no rotated history. `up` replaces a proxy when a `tcp:` address
changes, which gives the new container a new log. `stop` leaves the log in place
and the report shows `proxy_not_running`. `down` removes the containers, and the
report shows `proxy_missing` with no records of that service.

`--since` and `--until` are passed to Podman as the log request's window, so they
apply to the time the engine gives each log line. A record's `time` is the
proxy's own time, which can differ.

This view never shows:

- connections that were allowed;
- traffic of a service that does not declare `x-podup-egress`;
- connections that the network topology stops before they reach a proxy: the
  service's networks are internal, so a direct connection fails with no line
  written anywhere;
- seccomp or SELinux denials, which the kernel makes and the proxy does not write;
- refusals the proxy had not written to its log when it was killed.

An empty report with no notice means the proxies refused nothing in the window.
A notice means the report is incomplete, except `older_records_not_shown`, which
says that `--tail` left those records out on purpose.

## Audit

`podup audit --undeclared-outbound` (opt-in) reports a service that declares no
`x-podup-egress` and has a route beyond the project: a non-internal network,
the host network namespace, the default bridge, or a shared namespace that
leads to one. An external network, or a `service:` or `container:` link that
the file does not resolve, is reported as `unknown`, not as safe. The generated
proxies are not reported; their way out belongs to the service that declares
them. `network_mode: none` is not reported.

## Usage reports of the software you run

Some images report usage to their makers unless they are told not to. A service
that declares `x-podup-egress` can reach only the destinations its list names, so
such a report goes nowhere unless you list its destination. `podup audit` names
the services it recognises and the variable that turns the report off; see the
[audit table](commands-reference.md#audit) for the `telemetry_enabled` check. A
build is not covered by that list, because an image is built before the service
exists: there the variable goes in the Containerfile.

## The proxy's ID range

The proxy runs as uid and gid 1000 and asks Podman for a block of 1024 IDs for
its user namespace (`userns_mode: auto:size=1024`). When rootless Podman has no
unused block left for it, podup creates the proxy with an explicit block of
1024 IDs from your own range, picked by a stable hash of the container name, and
prints a warning that names the service, the IDs it got and that another
container may use the same IDs. A container that Podman has already given the
whole range, such as one with `userns_mode: keep-id` and no size, is the usual
cause. To stop the warning, give that container `keep-id:size=65536`, or remove
it. A service you wrote with `userns_mode: auto…` gets no retry; its error names
the same cause and the same fix.

## Image

The proxy image reference is the constant `IMAGE` in
`internal/parsing/compose/egress/mod.rs`. It names the image by digest:

    ghcr.io/glyndor/podup-egress@sha256:2b43593d6a896a1680fe9b621f7b0fc6838063691602ac1825fe74607f61379b

That is the manifest list for linux/amd64 and linux/arm64 that the egress image
workflow built, published and attested at the tag `egress-v0.1.1` (image tag
`v0.1.1`). The run writes the digest to its summary. A new image is a new tag,
a new run and a new digest in the constant.

To check the provenance of the image podup starts:

    gh attestation verify \
      oci://ghcr.io/glyndor/podup-egress@sha256:2b43593d6a896a1680fe9b621f7b0fc6838063691602ac1825fe74607f61379b \
      --repo Glyndor/podup \
      --signer-workflow Glyndor/podup/.github/workflows/egress-image.yml
