# Ingress filter: `x-podup-ingress`

A service that declares `x-podup-ingress:` gets a filter in front of it. The filter is a container named `<service>-ingress`: it holds the address the service is published on and reads one policy file that you write. It forwards to the service only the requests that the policy and the pack it starts from let through, and it answers every other request itself. It does not end TLS, so when clients connect over HTTPS, a TLS terminator stands in front of the filter.

## Example

The project has one service, `web`, on a network of its own. The filter publishes it on `127.0.0.1:8080`, so only the host itself can reach it. For public access, put a TLS terminator in front of that address, as described in [Behind a proxy that ends TLS](#behind-a-proxy-that-ends-tls).

`compose.yaml`:

```yaml
services:
  web:
    image: ghcr.io/example/shop:1.4.2
    networks:
      - shop
    x-podup-ingress:
      policy: ./ingress.policy
      port: 8080
      publish: "127.0.0.1:8080"
      pack:
        name: baseline
        version: "1.0.0"
        digest: "sha256:6e85cb6fb30d8800f13ab8f13cfe6a82525002b968536cbe4ef797d4d0d3436e"

networks:
  shop: {}
```

`ingress.policy`, in the same directory:

```text
podup-ingress 1
public-host app.example.com
deny no-admin prefix=/admin
```

Run `podup up`, then:

```sh
curl -i -H 'Host: app.example.com' http://127.0.0.1:8080/
curl -i -H 'Host: app.example.com' http://127.0.0.1:8080/admin
curl -i -H 'Host: other.example' http://127.0.0.1:8080/
```

The first request reaches `web`, and the answer is `web`'s own. The second is refused with `403` by the rule `no-admin`. The third names a host that the policy does not list, so the filter answers `421`.

## Quoted and unquoted values

YAML reads an unquoted `0.5` as a number and an unquoted `8080` as a number too. The declaration takes both forms where it can. A value of the wrong type is refused, and the message names the service and the key where the parser can name them:

- `port` takes `8080` or `"8080"`.
- `cpus` takes `0.5` or `"0.5"`. A value of 0, a negative value, or one below `0.01` is refused.
- `mem_limit` takes `"256m"` or a number, but a number is read as bytes, so write `"256m"` for megabytes.
- `publish` must be quoted, because it is an address and a port: `publish: 8080` is refused with the message for `publish`, which says that it must be `IP:PORT`.
- `pack.version` must be quoted too: `version: 1.0` is a number, and it is refused. Write `version: "1.0.0"`.

```yaml
services:
  web:
    image: nginx
    x-podup-ingress:
      policy: ./ingress.policy
      port: 8080
      publish: "127.0.0.1:8080"
      cpus: 0.5
      mem_limit: "256m"
```

## What podup adds, and what the service gives up

`podup up` adds these to the project:

- `web-ingress`, the filter. It reads the policy from the config `ingress-web`, mounted as a file with mode `0444`, and runs no other command.
- `ingress-in-web`, an internal network shared by the filter and `web`, and `ingress-pub-web`, the network the address is published on. The filter never joins the default network.
- `web` joins `ingress-in-web` and keeps the networks it names. The filter guards the published address only: a container on one of those networks, a peer of `web`, reaches `web` directly and does not pass the filter. To close that path, give `web` only networks that no other service joins; a network shared with a peer is the peer's way in.
- A dependency: `web` waits for `web-ingress` to start. The filter does not wait for `web`, and it answers `503` while `web` is down.

The filter runs as uid and gid 1000, in its own user namespace (`userns_mode: auto:size=1024`), with `init: true`, a read-only root filesystem, every capability dropped, `no-new-privileges`, a pids limit of 64 and `restart: unless-stopped`. Its memory and CPU come from `mem_limit` and `cpus`, which default to `128m` and `1.0`.

The declaration takes `policy`, `port` and `publish`, which are required, and `pack`, `mem_limit` and `cpus`, which are optional. Any other key is refused. `publish` is an IP address and a port, such as `[::1]:8080` for IPv6. Without the `pack` lines, podup uses the same baseline; `pack: none` starts with no pack rules at all.

## The proxy's ID range

The filter runs as uid and gid 1000 and asks Podman for a block of 1024 IDs for
its user namespace (`userns_mode: auto:size=1024`). When rootless Podman has no
unused block left for it, podup creates the filter with an explicit block of
1024 IDs from your own range, picked by a stable hash of the container name, and
prints a warning that names the service, the IDs it got and that another
container may use the same IDs. A container that Podman has already given the
whole range, such as one with `userns_mode: keep-id` and no size, is the usual
cause. To stop the warning, give that container `keep-id:size=65536`, or remove
it. A service you wrote with `userns_mode: auto…` gets no retry; its error names
the same cause and the same fix.

`policy` is a path to the policy file, read the way `env_file` and the configs are: a relative path is taken from the directory of the file that declares it, an absolute path is read where it points, and `../` leaves the project directory. A declaration in an included or extended file is read beside that file. The compose file is trusted input, so podup does not confine the path. A leading `~` is not expanded; write the path out.

`web` gives up its `ports:`, which the declaration refuses: move the port to `publish`. `network_mode` and pod mode are refused with the declaration too.

With `scale: 2` or `deploy.replicas: 2`, `web` runs two containers and `web-ingress` stays one filter. It calls `web` by its name, and for each request it connects to the first address that the resolver returns and that accepts a connection: while the first replica answers, it takes every request, and the other replica receives traffic only when the first refuses. The filter does not spread requests across replicas.

## How a request is handled

The first refusal ends the request. The filter answers it and logs it (see [Reading refusals](#reading-refusals)). The steps run in this order:

1. The connection. `limit connections` (`503` when full) takes a seat for every connection the door accepts. `limit rate` (`429` when over) is charged once per request, after its head has been read. If per-client limits are set, `limit client-connections` takes a seat for the address that opened the connection, `limit client-rate` is charged per request for the client that the head names, and `client-table-full` decides what happens when the table has no room. A client's own limits are judged before the shared ones, so a client over its limit spends nothing of what everybody shares.
2. The head. It must arrive within `head-secs` (`408` otherwise) and within `head-bytes` and `headers` (`431` otherwise).
3. The client. A peer named by `trusted-proxy` is replaced by the client that its `X-Forwarded-For` names, and the per-client limits count that client.
4. The shape of the head. `400` for a folded header line, a `CONNECT`, a missing `Host` in HTTP/1.1, or a repeated or malformed `Host`; `417` for an `Expect` other than `100-continue`; `505` for an HTTP version other than 1.0 or 1.1.
5. The host. A host that is not a `public-host` gets the status of `unlisted-host`, which is `421` by default.
6. The rules. In order: `deny` rules and the rules of the pack answer `403`; `allow-method` and `script` rules answer `403`; an upgrade that the policy does not allow answers `403`; and a declared body over `body-bytes` answers `413`.
7. The forwarding headers. The filter writes the headers that the service reads, as described below.
8. The service. The filter connects within `connect-secs`. It answers `503` when the service cannot be reached and `504` when a wait on the service runs out, and it relays the answer under the response limits.

The rules read the path of the request. A path that arrives in the query string is forwarded untouched: `GET /foo?/admin` reaches the service as `/foo?/admin`, and no rule sees the `/admin` in it.

With `forwarded rewrite`, the default, the filter writes `X-Forwarded-For`, `X-Real-IP`, `X-Forwarded-Host` and `X-Forwarded-Proto` for the service. It drops the client's `Forwarded` and `X-Real-IP`, and the client's `X-Forwarded-For`, `X-Forwarded-Host` and `X-Forwarded-Proto` unless the peer is a trusted proxy. With `forwarded keep`, it relays the client's forwarded headers unchanged and writes none. The baseline pack also strips the headers that carry a client address, such as `CF-Connecting-IP` and `X-Client-IP`.

## What is fixed and what you decide

The framing rules are fixed. A policy cannot change how a head or a body is read, and it cannot strip `Host`, `Content-Length`, `Transfer-Encoding` or `Connection`. The filter writes `Connection: close` to the service, except for an upgrade that the policy allows.

The rest is yours. Each setting below starts at the value given in [the settings table](security-model.md#the-ingress-policy), which also lists what switching it off costs:

- Hosts: `public-host` (none; name at least one host, or write `unlisted-host pass`), `unlisted-host` (`421`) and `public-port` (none; a number from 1 to 65535, up to 32 lines). A request whose `Host` names a public host and a declared port keeps that port upstream, except the default port of the scheme; podup writes a `public-port` line for the port of the address the filter publishes, and an operator with another proxy in front writes its line in `policy`.
- Forwarding: `forwarded` (`rewrite`), `forwarded-proto` (`https`) and `trusted-proxy` (none).
- Upgrades: `upgrade allow` (none, so every upgrade is refused).
- Limits: the `limit` lines in the table, which cover sizes, rates, per-client limits and time bounds.
- Logging: `log` (`refused`), `log-fields` (none) and `log-failure` (`drop`).
- Rules: `deny`, `strip`, `allow-method`, `script` and `set`. Rule ids are lowercase words with dots and dashes. The prefixes `core.`, `limit.`, `host.`, `upgrade.`, `log.` and `upstream.` are reserved.
- Pack rules: `except ID REASON` turns off one rule of the pack, with a reason of up to 200 bytes. An `except` that names a rule the policy does not hold is refused. For example: `except base.source-map the source map is public`. The baseline pack refuses a path with two slashes, an encoded separator, `.git` and `.env`, among others; its rules are in [the baseline pack](../ingress/packs/baseline/1.0.0/rules.policy).

The filter always removes the response headers that name the software behind the service: `Server`, `X-Powered-By`, `X-AspNet-Version`, `X-AspNetMvc-Version`, `X-Generator`, `X-Runtime`, `X-Powered-CMS`, `X-Redirect-By`, `X-Drupal-Cache`, `X-Drupal-Dynamic-Cache` and every `X-LiteSpeed-*` header. The names are compared without regard to case, repeated lines are removed too, and no policy line, `except` or compose key turns this off. It hides the names; it does not fix anything. Updating the framework or the server is still what matters.

## Allow a WebSocket

Add a line that names the protocol and the path:

```text
upgrade allow websocket /ws
```

The filter lets a `websocket` upgrade through only where every reading of the path lies under `/ws`. The prefix `/ws` covers `/ws` and `/ws/...`, but not `/wsfoo`. Any other upgrade gets `403`, and so does every upgrade while the policy has no `upgrade allow` line. Protocol names are compared without regard to case. `any` covers every protocol except `h2c`, which has to be named. After the upgrade the filter relays bytes, and `upgrade-idle-secs` and `upgrade-max-secs` bound the connection, as the [settings table](security-model.md#the-ingress-policy) describes.

## Reading refusals

`podup logs web-ingress` shows what the filter wrote. Under the default `log refused`, each request that the filter answers with a refusal gets one line, a JSON object. This is the line for a request to `/admin` under the example policy:

```json
{"v":1,"time":1798156812,"event":"refused","rule":"no-admin","status":403,"policy":"baseline@1.0.0:9019f1d983b3"}
```

The fields mean:

- `v` and `time`: the version of the line format (`1`), and the time in whole seconds since the Unix epoch.
- `event`: `refused` for a request answered with a refusal; `request` for a request that was sent on, written under `log all`; `listening` when the filter starts; `stopped` when it stops.
- `rule` and `status`: the rule that refused, and the status the filter answered with. The rule is an id from the policy or the pack, such as `no-admin` or `base.env`, or a fixed id such as `host.unlisted`, `core.malformed` or `limit.rate`.
- `policy`: the pack in force, its version, and twelve hex digits of a hash of the composed policy text. The digits change when any part of the text changes.

The fields `client`, `method`, `host` and `path` appear only when `log-fields` names them, and `path` is written without its query. The body and the query are never written. The filter reads its policy once, when it starts: after you edit the file, run `podup up` and check that the `listening` line in `podup logs web-ingress` shows the new `policy` identity.

## Behind a proxy that ends TLS

A TLS terminator stands in front of the published address and connects to the filter. Declare the address the terminator connects from, or a network that contains it, so that the filter reads the client from the terminator's headers:

```text
trusted-proxy 192.0.2.10
```

The terminator sends `X-Forwarded-For` with the client's address and `X-Forwarded-Proto` with the scheme. From a trusted peer, the filter extends the chain with the terminator's address and reads the client from it. It passes the scheme on when the terminator sends exactly one value, `http` or `https`; any other value is refused with `400`. A peer that is not trusted cannot set these headers, as [the forwarding rules](#how-a-request-is-handled) above describe.

Per-visitor limits, `limit client-connections`, `limit client-rate` and `limit client-burst`, are off by default. Set them only together with `trusted-proxy`. Without it, the filter counts the terminator's address for every visitor, so a per-client limit would hold all visitors to one bucket. With `trusted-proxy` set, each limit counts the client that the chain names.

A published address that speaks clear HTTP needs `forwarded-proto http`: the default writes `https` to `X-Forwarded-Proto`, and the service then believes a request that arrived in clear was TLS.

## The address the filter sees

On rootless Podman, a published address on a bridge network is served by the port forwarder of rootless Podman, which hands every connection to the filter from one address: the filter's own address on `ingress-in-<service>`. The filter sees neither 127.0.0.1 nor the client's address. That one address is what the log writes, what `X-Forwarded-For` carries, and what `trusted-proxy` and `limit client-connections` compare. This section covers rootless Podman only.

It has three consequences:

- A limit per client becomes one limit for every client.
- The log cannot tell clients apart: the `client` field holds the same value on every line.
- When a proxy on the same machine ends TLS, `trusted-proxy` must name the address that the log shows, not 127.0.0.1. See [Behind a proxy that ends TLS](#behind-a-proxy-that-ends-tls) and [the settings table](security-model.md#the-ingress-policy).

To find the address, set `log all` and `log-fields client` in the policy, send one request, and read the `client` field of `podup logs web-ingress`.

## Advisories the baseline covers

The table lists the advisories of the issue that the baseline pack documents, with what the filter does for each. The coverage file [packs/baseline/1.0.0/coverage.tsv](../ingress/packs/baseline/1.0.0/coverage.tsv) holds the full row for each one: its severity, its class and the test that proves it. A row that says `prevented` means a test sends that request form; `mitigated` means the filter narrows the case but does not send the same form; `unsupported` means the baseline does not cover the advisory.

| Advisory | What it was | What the filter does |
| --- | --- | --- |
| GHSA-2pvr-wf23-7pc7 | A framework built the request URL of its error pages from the `Host` header, so a forged `Host` sent the server to a host of the attacker's choice. | Refuses a `Host` that is not in `public-host` with 421 `host.unlisted`; the request does not reach the upstream. |
| GHSA-qh8j-hqjv-7m4x | A Node adapter failed with an error on a `Host` whose port was malformed. | Refuses a malformed `Host` with 400 `core.host-malformed` before the upstream sees it. The test sends port `99999`, so the row is `mitigated`, not `prevented`. |
| GHSA-569q-mpph-wgww | An authentication library took `X-Forwarded-Host` and `X-Forwarded-Proto` from the client to build its base URL. | Strips the forwarded headers a client sends unless the peer is a `trusted-proxy`, and keeps the `Host` the client sent. The application's own use of the headers is not checked. |
| GHSA-x732-6j76-qmhm | A router treated `//path` as `/path`, so a route check written for one did not see the other. | Refuses a path with a double slash with 403 `base.double-slash`. |
| GHSA-49w6-73cw-chjr | A framework served source maps from its public folder. | Refuses a path ending in `.map` with 403 `base.source-map`. |
| GHSA-f59h-q822-g45g | A reverse proxy copied the `Remote_User` header to the upstream, and the CGI mapping turned it into `Remote-User`. | Refuses a request that carries a `Remote-User` header, or its underscore form, with 403 `base.identity`. Each of `X-Remote-User`, `X-Forwarded-User`, `X-Authenticated-User` and `X-WEBAUTH-USER` has its own rule, `base.identity-<name>`. |

A login proxy in front of the service writes one of these headers for the user it has authenticated, so it needs the rules off. A rule id is given once, so each header has its own id, and an `except` removes one of them. A proxy that writes all five headers needs five exceptions, each with its reason:

```text
except base.identity the login proxy sets Remote-User
except base.identity-x-remote-user the login proxy sets X-Remote-User
except base.identity-x-forwarded-user the login proxy sets X-Forwarded-User
except base.identity-x-authenticated-user the login proxy sets X-Authenticated-User
except base.identity-x-webauth-user the login proxy sets X-WEBAUTH-USER
```

## Health checks that call by IP address

A load balancer or a monitor that calls the service by its IP address sends a `Host` header with that address. The address is not in `public-host`, so the filter refuses the request with 421 `host.unlisted`. The filter does not match the port: `public-host` takes a name or an address without a port, so the monitor's `Host: 203.0.113.7:8080` matches `public-host 203.0.113.7`.

To let the monitor through, add the address to the operator's policy next to the `public-host` line:

```text
podup-ingress 1
public-host app.example.com
public-host 203.0.113.7
```

With these lines the filter passes a request whose `Host` is `203.0.113.7` or `203.0.113.7:8080`, and refuses any other address with 421 `host.unlisted`. Keep the monitor on a network the public cannot reach, because the allowance lets every caller that sends that `Host` through.

## TLS on the plain port and the start of the filter

A client that speaks TLS to the plain port gets no answer from the service: the filter waits for a request line, answers 408 when the head timeout ends and closes the connection, and nothing reaches the service. The test `a_tls_hello_on_the_plain_port_reaches_nothing_and_the_next_client_is_served` in `ingress/tests/wire.rs` proves it.

`podup up` waits up to 10 seconds for the filter to be ready; if the filter exits or does not become ready, `up` ends with an error that shows the filter's last log lines, and the service stays unpublished.

## Known limits

These are the cases the filter does not refuse, or refuses only in part. Each one says what to do about it.

- An open connection that sends no head holds its connection seat until the head timeout closes it, and spends no rate. A client that opens many such connections is bounded by the seats (`limit connections`, and `limit client-connections` where set), not by the rate. A rate refusal is logged with the method, host and path of the request, when `log-fields` asks for them.
- `name.php.jpg` is refused under `@uploads` by the PHP pack `1.1.0` (`php.upload-script-name`), but not by the pack `1.0.0`, which stays published as it was. The name matters only where the server runs a file by a suffix in the middle of its name. Apache does that with `AddHandler`: as Apache's documentation describes it, the handler applies to each extension of a file name, so `name.php.jpg` can run as PHP. A `FilesMatch` anchored with `$`, such as `<FilesMatch "\.php$">`, does not match `name.php.jpg`. This is Apache's documented behaviour; it has not been tested here.
- Uploaded HTML and SVG pages are refused only with the optional rule `php.no-uploads-html`. Without it, a file the application stores under the upload folder can be served to a browser as a page. To refuse them, copy these two lines from `ingress/packs/php/1.0.0/optional.policy` into the policy:

  ```text
  set uploads /uploads/
  deny php.no-uploads-html prefix=@uploads suffix=.html,.htm,.svg,.xhtml,.xml
  ```

  The cost is that such a file cannot be served from the upload folder at all. The page [php](ingress-php.md#optional-rules) says the same.

## Framework packs

A pack for a framework extends the baseline. Each pack has its own page, which says how to select it, what it refuses and what an operator may change:

- [nextjs](ingress-nextjs.md), for an application that runs on Next.js.
- [php](ingress-php.md), for an application that runs PHP.

Django, Laravel and WordPress have no pack. Their optional rules, and what the filter does not do for them, are in [ingress-frameworks.md](ingress-frameworks.md).

## Commands

- `podup config` prints the policy text the filter reads: the header, the pack in force with its version and digest, the identity, the listener, the upstream, the rules of the pack and the rules of the operator. `podup config` prints the policy with its comments, so do not write a secret in it.
- `podup run SERVICE` starts the service's dependencies first, the filter among them, unless `--no-deps` is given. With `--no-deps` the filter is not started, so nothing listens on the published address unless the filter is already running. Unlike `x-podup-egress`, this key adds no refusal to `--no-deps`.
- `podup generate quadlet` refuses a project that has the declaration, with this message: `service 'web' declares x-podup-ingress, and the policy of its filter is inline content that the Quadlet export does not write yet; run the project with podup up, or remove x-podup-ingress`. Run the project with `podup up` instead.

## Image and provenance

The filter runs the image `ghcr.io/glyndor/podup-ingress@sha256:c126f0c8d538688720e666eaa3836913073cc1db56e59e6e875cf84b9156cfb3`. That digest is the constant `IMAGE` in `internal/parsing/compose/ingress/image.rs`. The image holds the filter binary alone, built on `scratch`, and it runs as user `65534`. The image workflow publishes it under tags of the form `ingress-v*` and attests its provenance. To check the image that podup starts:

```sh
gh attestation verify \
  oci://ghcr.io/glyndor/podup-ingress@sha256:c126f0c8d538688720e666eaa3836913073cc1db56e59e6e875cf84b9156cfb3 \
  --repo Glyndor/podup \
  --signer-workflow Glyndor/podup/.github/workflows/ingress-image.yml
```
