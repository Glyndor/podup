# The PHP pack of the ingress filter

The `php` pack extends the baseline pack of the ingress filter with rules for an application that runs PHP. It lets through only the PHP files the service declares, refuses anything under the upload folder that runs as code, and refuses the files that describe the application. This page is for whoever runs such a service. It says how to select the pack, how to give the entry points of the application, which rules are in force, which optional rules an operator may copy and what each one costs, and what the pack does not do.

## Select the pack

A service selects the pack by name, version and digest in its declaration of `x-podup-ingress`:

- name: `php`
- version: `1.1.0`

The pack extends the baseline pack `1.0.0`, and it is written into the policy together with that baseline. The pack's rules are in `ingress/packs/php/1.1.0/rules.policy`. Version `1.0.0` is still published and does not change: a service that names it keeps the rules it had, and the new refusal of `php.upload-script-name` comes only with `1.1.0`.

This Compose file puts the filter in front of a web server, `web`, that passes the PHP files to PHP-FPM, as [the PHP guide](php-deployment.md) shows:

```yaml
services:
  web:
    image: ghcr.io/example/web:1.4.2
    networks:
      - backend
    x-podup-ingress:
      policy: ./ingress.policy
      port: 80
      publish: "127.0.0.1:8080"
      pack:
        name: php
        version: "1.1.0"
        digest: "sha256:012bc9762d3d93fd7972c69b6d6bc44d18a8e8021a76633926e84e4bb3ecd0f0"

networks:
  backend:
    internal: true
```

The digest is the sha256 of the pack's rules file, `ingress/packs/php/1.1.0/rules.policy` in the podup source tree. It is the output of `sha256sum` on that file, and it is the value written above.

The file `ingress.policy`, in the same directory as the Compose file, holds the header, the public host and the operator's own rules:

```text
podup-ingress 1
public-host app.example.com
```

podup composes the baseline pack `1.0.0` first, then the PHP pack, then the operator's policy, and it writes the result as the policy of the filter. It reads the pack when it reads the Compose file, and it refuses the file before it starts anything in these cases:

- The pack is not one that podup ships. With `version: "9.9.9"`, podup refuses the file with this message:

  ```text
  service 'web' x-podup-ingress: unknown pack php 9.9.9
  ```

- The digest is not the digest of the rules file that podup ships. With a digest of 64 zeros, podup refuses the file with this message:

  ```text
  service 'web' x-podup-ingress: pack php 1.1.0 has digest sha256:012bc9762d3d93fd7972c69b6d6bc44d18a8e8021a76633926e84e4bb3ecd0f0, not sha256:0000000000000000000000000000000000000000000000000000000000000000
  ```

To change one rule of the pack, write `except <id> <reason>` in the policy file, with the id of the rule and a reason of up to 200 bytes. The rule is left out of the policy, and the other rules of the pack stay in force. An `except` for a rule that the policy does not hold is refused, so an `except` for a rule of the pack works only while the pack is selected.

## The two sets

The pack reads two sets. Each one has a default that matches a common layout, and an operator replaces it by writing a set of the same name in its own file.

| Set | Pack default | Meaning |
| --- | --- | --- |
| `scripts` | `/index.php` | The entry points: the only PHP paths the server may run. |
| `uploads` | `/uploads/` | The folder of the files users send. Nothing under it runs as PHP. |

An application with more than one entry point lists all of them on one line. For example, an application with a front controller and an administration page writes:

```
set scripts /index.php /admin/index.php
```

The line replaces the pack's default, so `/index.php` stays an entry point only because the line names it. A folder of uploads that is not `/uploads/` is written the same way, for example `set uploads /media/ /files/`.

## Rules in force

These rules apply once the pack is selected.

| Rule | What it does | Status |
| --- | --- | --- |
| `php.entry` | Refuses a request for a PHP file that is not in `scripts`. A segment that names a PHP file refuses a path after it, so `/index.php/x` is refused. | 403 |
| `php.upload-script` | Refuses a path under `uploads` that has a segment ending in a PHP suffix, such as `/uploads/a.phtml` or `/uploads/a.phtml/b.jpg`. | 403 |
| `php.upload-script-name` | Refuses a path under `uploads` whose segment holds a PHP suffix followed by another suffix, such as `/uploads/evil.php.jpg`, in any letter case. Version `1.1.0` only. | 403 |
| `php.manifests` | Refuses `composer.json`, `composer.lock` and `auth.json` at any folder. | 403 |
| `php.server-config` | Refuses `.user.ini`, `.htaccess` and `.htpasswd` at any folder. | 403 |

The suffixes that make a file a PHP file are `.php`, `.php3`, `.php4`, `.php5`, `.php7`, `.php8`, `.phtml`, `.pht`, `.phps` and `.phar`, in any letter case. A name that only contains `.php`, such as `a.php.jpg`, is not a PHP file. Under `uploads` such a name is refused by `php.upload-script-name` in `1.1.0`, because a server that matches a PHP suffix anywhere in the name may run it. That rule's suffixes are `.php`, `.php3` to `.php8` (with `.php6`), `.phtml`, `.pht`, `.phps` and `.phar`, each followed by another suffix. A file such as `photo.jpg` or `my.photo.jpg` is served.

A request for `/index.php?a=1` reaches the application. The query string is not part of the path.

## Optional rules

The file `ingress/packs/php/1.0.0/optional.policy` holds rules that are not part of the pack. An operator copies the lines that fit the application into the policy, one rule at a time. Each rule has a cost: the legitimate requests it refuses.

| Rule | Refuses | Cost | Change before copying |
| --- | --- | --- | --- |
| `php.no-vendor` | a path with a segment named `vendor` | Some frameworks publish the browser files of their packages under `/vendor/`, and a request for one of them is refused. | Leave the rule out when the application serves such files. |
| `php.forbidden` | a path under the set `forbidden` | Nothing under that folder is served. | Copy it with `set forbidden` and give the folder of the application that must not be served. |
| `php.no-uploads-html` | an HTML, SVG, XML or XHTML file under `uploads` | Such a file cannot be served from the upload folder at all, so an upload cannot be used as a page of the site. | Leave the rule out when the application serves such uploads from the folder. Copy its `set uploads` line too, with the folders the application uses. |

The rule `php.forbidden` and the set it reads are copied together, two lines: `set forbidden /private/` and `deny php.forbidden prefix=@forbidden`. The `set uploads` line sits above `php.no-uploads-html` because that rule reads the set and the pack's own value is not in the operator's file.

The optional file also holds example settings (`listen`, `upstream`, `public-host`). Replace them with the operator's own, and copy only the rules. There is no optional rule for a path after a script name: `php.entry` already refuses it.

## What to keep behind the filter

The web server is the only public part, and PHP-FPM has no published listener. Keep the FastCGI listener of PHP-FPM on a private network that only the web server joins. The PHP guide of this repository, [php-deployment.md](php-deployment.md), shows that layout.

## What this does not do

Plainly:

- The pack refuses requests by their path. It does not read the application. A file that the code of the application includes from a local or remote path is not refused.
- It does not refuse data that the client chooses and that the application passes to `unserialize`.
- It does not fix a flaw in PHP or in one of its extensions, such as the image, archive or XML extensions.
- It does not stop SQL injection, cross-site scripting or an authorization mistake of the application. Those are for the application to fix.
- An upload that is harmful without running on the server, such as HTML or SVG, is refused only with the optional rule `php.no-uploads-html`, and only with the cost that rule states.
- A script is refused when its path is not listed in `scripts`. Every path listed there runs as PHP, so an operator who lists a file that is not an entry point of the application gives up the refusal for that file.
- The pack is no reason to delay an upgrade of PHP to a release that fixes the flaws of PHP and its extensions.

The filter always removes the `X-Powered-By` and `Server` headers from answers, so the PHP and web server versions are not shown to clients. This hides the versions; it does not fix them. Keeping PHP and the web server up to date is still what matters.

## How the inventory is kept

The inventory is `ingress/packs/php/1.1.0/coverage.tsv`. It has one row for each class of problem the pack covers, 11 rows in all. Each row has eight tab-separated fields: the advisory id, the date it was published, its severity, its class, the rules that cover it, its configuration, the condition under which the rule applies, and the class of problem. The first three fields are `-`, because the pack is not written from one advisory.

The class is one of four words:

| Class | Meaning |
| --- | --- |
| `prevented-under-conditions` | A rule refuses the request that triggers it, under the stated condition. |
| `mitigated` | A rule lowers the harm, under the stated condition, and does not refuse every request of the class. |
| `unsupported` | No request property can be refused for it. |
| `insufficient-evidence` | The class does not say what request triggers it. |

A pack never changes after its release. A new reading of the problems the pack covers is a new version of the pack, with its own rules and its own inventory.
