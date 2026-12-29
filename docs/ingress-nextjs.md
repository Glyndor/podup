# The Next.js pack of the ingress filter

The `nextjs` pack extends the baseline pack of the ingress filter with rules for an application that runs on Next.js. This page is for whoever runs such a service. It says how to select the pack, which requests the pack refuses, which optional rules an operator may copy and what each one costs, and what the pack does not do.

## Select the pack

A service selects the pack by name, version and digest in its declaration of `x-podup-ingress`:

- name: `nextjs`
- version: `1.0.0`

The pack extends the baseline pack `1.0.0`, and it is written into the policy together with that baseline. The pack's rules are in `ingress/packs/nextjs/1.0.0/rules.policy`.

This Compose file runs a Next.js application that listens on port 3000:

```yaml
services:
  web:
    image: ghcr.io/example/shop:1.4.2
    networks:
      - shop
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3000
      publish: "127.0.0.1:8080"
      pack:
        name: nextjs
        version: "1.0.0"
        digest: "sha256:cbcb765b9309e3549ea83f1620e32ba2be2237c069093f41fcf6e9b768a0745e"

networks:
  shop: {}
```

The digest is the sha256 of the pack's rules file, `ingress/packs/nextjs/1.0.0/rules.policy` in the podup source tree. It is the output of `sha256sum` on that file, and it is the value written above.

The file `ingress.policy`, in the same directory as the Compose file, holds the header, the public host and the operator's own rules:

```text
podup-ingress 1
public-host app.example.com
```

podup composes the baseline pack `1.0.0` first, then the Next.js pack, then the operator's policy, and it writes the result as the policy of the filter. It reads the pack when it reads the Compose file, and it refuses the file before it starts anything in these cases:

- The pack is not one that podup ships. With `version: "9.9.9"`, podup refuses the file with this message:

  ```text
  service 'web' x-podup-ingress: unknown pack nextjs 9.9.9
  ```

- The digest is not the digest of the rules file that podup ships. With a digest of 64 zeros, podup refuses the file with this message:

  ```text
  service 'web' x-podup-ingress: pack nextjs 1.0.0 has digest sha256:cbcb765b9309e3549ea83f1620e32ba2be2237c069093f41fcf6e9b768a0745e, not sha256:0000000000000000000000000000000000000000000000000000000000000000
  ```

To change one rule of the pack, write `except <id> <reason>` in the policy file, with the id of the rule and a reason of up to 200 bytes. The rule is left out of the policy, and the other rules of the pack stay in force. An `except` for a rule that the policy does not hold is refused, so an `except` for a rule of the pack works only while the pack is selected.

Excepting `next.middleware-subrequest` gives up the refusal that the critical advisory GHSA-f82v-jwr5-mffw calls for, so a request that carries `x-middleware-subrequest` reaches the application.

## Rules in force

These three rules apply once the pack is selected. No client of a Next.js application sends the requests they refuse.

| Rule | What it does | Status |
| --- | --- | --- |
| `next.middleware-subrequest` | Refuses a request that carries `X-Middleware-Subrequest`. The framework sets this header on its own internal subrequests. | 403 |
| `next.resume` | Refuses a request that carries `Next-Resume`. The framework sets this header on a render it resumes from a stored state. | 403 |
| `next.inbound-csp` | Removes `Content-Security-Policy` and `Content-Security-Policy-Report-Only` from the request before the upstream reads it. The request is served. | none |

The header names are matched in any letter case, and a repeated header is refused the same way as a single one.

## Optional rules

The file `ingress/packs/nextjs/1.0.0/optional.policy` holds rules that are not part of the pack. An operator copies the lines that fit the application into the policy, one rule at a time. Each rule has a cost: the legitimate requests it refuses.

| Rule | Refuses | Cost | Change before copying |
| --- | --- | --- | --- |
| `next.no-image-optimizer` | the path `/_next/image`, with any query | An image loaded through the optimizer no longer loads. | Serve the images from the application's own paths, or leave the rule out. |
| `next.no-upgrade` | requests that ask to switch protocols | A WebSocket or another upgrade does not reach the application. | Do not copy it when the application serves upgrades. |
| `next.null-origin` | a POST with `Origin: null` | A form posted from a sandboxed frame, or by a page with the policy `no-referrer` when JavaScript is off, is refused. | Leave it out if such a form is part of the application. |
| `next.dev-null-origin` | `Origin: null` on paths that begin with `/_next/` or `/__nextjs` | A request from a sandboxed frame to those paths is refused. | Copy it only for a development server. |
| `next.no-locale-internal` | the framework's paths under a locale prefix | A static file under a locale prefix is refused. | Replace `/en/` and `/es/` with the locales of the application. |
| `next.no-chunked-rewrite` | a chunked `DELETE` or `OPTIONS` under `/api/` | A chunked body on those methods is refused. | Replace `/api/` with the prefixes the application rewrites. |
| `next.path-placeholder` | a path with a segment that starts with `[` and another that ends with `]` | A request for a literal route name such as `/[slug]` is refused. | Copy it only when no request for the application names a bracketed segment. |
| `next.unique-query` | a request that repeats a query parameter name, such as `?tag=a&tag=b` | A parameter that the application reads as a list of repeated values is refused. | Do not copy it when the application reads repeated parameters by design. |
| `next.no-head-streaming` | `HEAD` on the paths under `/stream/` | A `HEAD` request to a streaming route is refused. | Replace `/stream/` with the streaming routes of the application, and copy it only when the application streams them. |

The optional file also holds example settings (`listen`, `upstream`, `public-host`). Replace them with the operator's own, and copy only the rules.

## Settings that matter

- `public-host` names the hosts the filter serves. A request for another host gets the answer of `unlisted-host`, 421 by default. `unlisted-host pass` turns that check off.
- Server Actions need `public-port` when the published port is not 80 or 443, and podup writes it for the port of the address the filter publishes.
- The `limit` lines bound the request head, the request body, the connections and the upgrade hold. Five advisories are mitigated by a setting and not by a rule; the inventory names the setting for each.

## What this does not do

Plainly:

- 43 of the 84 advisories are flaws in rendering, caches, authorization or dependencies. No request filter can fix them; they are for the application and its dependencies to fix.
- 13 of the 84 advisories do not say what request triggers them, so no rule can be written for them.
- 23 advisories are prevented only under conditions, and 5 are mitigated by a limit. Of these 23, 14 need an optional rule that the operator copies into the policy; the rules are listed under [Optional rules](#optional-rules). A rule in this pack covers a request only when the inventory names it, and only under the condition the row states.
- The pack is no reason to delay an upgrade of Next.js to a release that fixes the advisories.
- Three rules of issue 2762 are not in the pack. `next-public-authority` is covered by `public-host`: a request whose Host is not listed gets 421, so the pack writes no rule of its own for it. `next-unique-query` and `next-no-head-streaming` are optional rules, `next.unique-query` and `next.no-head-streaming`, because each one refuses a request that some applications send legitimately. Their advisories, GHSA-v3w4-h9c5-whmh and GHSA-88fg-wmqf-r2vf, are withdrawn, so their two rows in the inventory name the rule and no advisory.

The filter always removes the `X-Powered-By` and `Server` headers from answers, so the Next.js version is not shown to clients. This hides the version; it does not fix it. Keeping Next.js up to date is still what matters.

## How the inventory is kept

The inventory is `ingress/packs/nextjs/1.0.0/coverage.tsv`. It has one row per advisory, 84 rows in all, read from the GitHub Advisory Database on 2026-12-25. Each row has eight tab-separated fields: the advisory id, the date it was published, its severity, its class, the rules that cover it, its configuration, the condition under which the rule applies, and the trigger as the advisory states it.


Withdrawn advisories are not in the table. The ids of the 84 published advisories are in `ingress/packs/nextjs/1.0.0/advisories-2026-12-27.txt`, a snapshot with its date and source, and the check compares the table with that file.

The class is one of four words:

| Class | Meaning | Rows |
| --- | --- | --- |
| `prevented-under-conditions` | A rule refuses the request that triggers it, under the stated condition. | 23 |
| `mitigated` | A limit shortens or bounds the effect; no rule refuses the request. | 5 |
| `unsupported` | No request property can be refused for it. | 43 |
| `insufficient-evidence` | The advisory does not say what request triggers it. | 13 |

A pack never changes after its release. A new reading of the advisories is a new version of the pack, with its own rules and its own inventory.
