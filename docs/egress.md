# Egress declarations: `x-podup-egress`

A service that declares `x-podup-egress:` may connect only to the destinations
its list names. Podup places it on internal networks only and generates one
proxy container for it, named `<service>-egress`. The proxy is the only
container with a route out; the service's own networks have none.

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
  `NO_PROXY` lists the services it shares a network with.
- `tcp: "HOST:PORT"` forwards one TCP destination. The service reaches it by
  the host name on its internal network, with no proxy variables.

A `host:` or `tcp:` value that the proxy cannot read as one host (a line break,
a space, a `#`) is refused when the file is loaded.

## `tcp:` names are resolved when `up` runs

Each `tcp:` name is looked up once per `up`, with the resolver of the machine
podup runs on, as a fully qualified name, with a deadline of 5 seconds. Every
address returned is checked with the rule the proxy applies to its
destinations. That rule refuses: the unspecified address, loopback, private
ranges, carrier-grade NAT, link-local, multicast, reserved ranges, addresses
that carry another address inside them, and the cloud metadata addresses.

If any address returned is refused, the rule is refused as a whole. If the name
resolves to nothing, the lookup fails, or it does not answer within 5 seconds,
the rule cannot be written. In each case `up` stops before it changes any
container, and the message names the service, the name, and the reason.

The proxy never resolves a `tcp:` name itself. Its rules file carries the name
and the addresses on a `fixed` line, and the proxy connects to those addresses
in order. A literal address (`tcp: "203.0.113.7:9000"`) is written as a
`forward` line and needs no lookup.

- `config` and `config --hash` do not look names up. They show the name; the
  addresses are a fact of a run.
- An unchanged answer changes nothing on a repeated `up`.
- When the addresses change, only the proxy is replaced. The service it serves
  is restarted in place, keeping its container.

Repeat `up` when a destination moves.

## Rules file

The proxy reads its rules from the `egress-<service>` config, which podup
writes in version 2 (`podup-egress 2`). Version 2 adds
`fixed LISTEN NAME PORT ADDRESS...`: the listener, the name it stands for, the
port, and the addresses it connects to. The proxy reads version 1 files too,
without `fixed`. A file with any other version is refused.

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

## Audit

`podup audit --undeclared-outbound` (opt-in) reports a service that declares no
`x-podup-egress` and has a route beyond the project: a non-internal network,
the host network namespace, the default bridge, or a shared namespace that
leads to one. An external network, or a `service:` or `container:` link that
the file does not resolve, is reported as `unknown`, not as safe. The generated
proxies are not reported; their way out belongs to the service that declares
them. `network_mode: none` is not reported.

## Image

The proxy image reference is the constant `IMAGE` in
`internal/parsing/compose/egress/mod.rs`. It names the image by digest:

    ghcr.io/glyndor/podup-egress@sha256:f5679aa7ccb55655b95e52949a66aa9005b126b057bfb7434b38442d790fe6b6

That is the manifest list for linux/amd64 and linux/arm64 that the egress image
workflow built, published and attested at the tag `egress-v0.1.0` (image tag
`v0.1.0`). The run writes the digest to its summary. A new image is a new tag,
a new run and a new digest in the constant.

To check the provenance of the image podup starts:

    gh attestation verify \
      oci://ghcr.io/glyndor/podup-egress@sha256:f5679aa7ccb55655b95e52949a66aa9005b126b057bfb7434b38442d790fe6b6 \
      --repo Glyndor/podup \
      --signer-workflow Glyndor/podup/.github/workflows/egress-image.yml
