# PHP deployment with podup

This guide shows how to run a PHP application with podup so that the web server is the only public part, PHP-FPM has no published listener, the code and PHP configuration cannot be changed at runtime, and uploaded files cannot run. The example is in [tests/fixtures/php-deployment/](../tests/fixtures/php-deployment/). Every claim below was run on rootless Podman.

The example is a deployment pattern for an application you write. It is not a ready setup for another application. Software such as Roundcube needs its own writable paths, mail and database access, and configuration. Adapt this layout to it; do not copy it as is.

## What the example gives

| Part | Setting |
|---|---|
| Public entry | `web` (nginx) on `127.0.0.1:8080`, the only published port |
| PHP | `fpm` (PHP-FPM) on TCP 9000, no `ports:`, reachable only from `web` |
| Networks | `backend` is `internal: true` and carries both services; `edge` carries only `web` |
| Code | copied into the image, owned by root, not writable by anyone |
| Runtime user | uid 82 in `fpm` (`www-data` in the alpine image), uid 82 in `web` |
| Writable paths | the uploads volume, `/tmp` and `/var/lib/php/sessions`, both tmpfs; everything else is read-only |
| Executed scripts | `/index.php` and `/upload.php` only; any other `.php` path answers 404 |
| Final image | no Composer, no build tools, no build credentials |

The compose file writes out by hand every key that the hardened profile fills, so the example reads the same with or without `x-podup-profile`. For what the profile fills and why, see [the hardened profile](security-model.md#the-hardened-profile-x-podup-profile-hardened).

Versions used in the measured run:

| Component | Image (pinned by digest) | Version reported |
|---|---|---|
| PHP-FPM | `docker.io/library/php:8.5-fpm-alpine` | PHP 8.5.14 |
| Composer (build stage only) | `docker.io/library/composer:2` | Composer 2.11.4 |
| nginx | `docker.io/nginxinc/nginx-unprivileged:stable-alpine` | nginx 1.30.6 |

## The files

The fixture directory holds the whole example:

- `compose.yaml`: the two services, networks, volume and limits.
- `Containerfile`: a Composer stage, then the PHP runtime stage.
- `nginx.conf`: the routing rules for nginx.
- `php.ini` and `www.conf`: PHP and the FPM pool, copied into the image.
- `app/public/index.php` and `app/public/upload.php`: the two scripts.
- `app/composer.json` and `app/composer.lock`: the dependency declaration and its lock file.

The parts that carry the design:

```yaml
# compose.yaml
x-podup-private-ports:
  fpm: ["9000/tcp"]

networks:
  edge: {}
  backend:
    internal: true
```

`x-podup-private-ports` does not change what `up` does. It declares that port 9000 of `fpm` must never be published, and the `private_port_published` check of `podup audit` reports a publication of it.

```nginx
# nginx.conf
location ~ "^/uploads/([0-9a-f]{32}\.bin)$" {
    alias /var/lib/app/uploads/$1;
    default_type application/octet-stream;
    add_header Content-Disposition attachment always;
    add_header X-Content-Type-Options nosniff always;
}

location = /index.php {
    include fastcgi_params;
    fastcgi_param SCRIPT_FILENAME $document_root$fastcgi_script_name;
    fastcgi_pass fpm:9000;
}

location / {
    return 404;
}
```

Only the exact shape of a stored name is served, and only as data. Only the two named scripts reach FastCGI. Everything else falls through to `location / { return 404; }`.

```Dockerfile
# Containerfile (runtime stage, abridged)
RUN chmod -R a-w /var/www/app \
 && install -d -o 82 -g 82 -m 0755 /var/lib/app/uploads \
 && install -d -o 82 -g 82 -m 0700 /var/lib/php/sessions
USER 82:82
```

The code is root-owned and read-only, the directories that take writes belong to uid 82, and the container starts as uid 82 with no root step.

## Running it

From the repository root:

```bash
podup -f tests/fixtures/php-deployment/compose.yaml -p podup-php-guide up -d --build
podup -f tests/fixtures/php-deployment/compose.yaml -p podup-php-guide audit
```

Check it from the host:

```bash
curl -s http://127.0.0.1:8080/index.php        # settings as PHP-FPM uses them
curl -s -F "file=@marker.php" http://127.0.0.1:8080/upload.php
```

Remove it with `podup -f ... -p podup-php-guide down -v`. `down -v` also removes the uploads volume.

## Putting the ingress filter in front of nginx

The ingress filter can stand between the host and `web`. Its `php` pack refuses the requests that name a script nobody declared, such as `/uploads/evil.php` and the variants of it, before nginx sees them. [The PHP pack](ingress-php.md) lists the rules.

To add it, change `web` in `compose.yaml`:

- remove `ports:`, because the filter publishes the same address;
- add the `x-podup-ingress` block, with `port` set to the port nginx listens on.

```yaml
services:
  web:
    image: docker.io/nginxinc/nginx-unprivileged:stable-alpine@sha256:f5116ed4606f3eb015dd4a8e28cb9b351476dc0ad4bc6e9f93b19cec130cdf03 # nginx 1.30.6
    networks: [edge, backend]
    x-podup-ingress:
      policy: ./ingress.policy
      port: 8080
      publish: "127.0.0.1:8080"
      pack:
        name: php
        version: "1.1.0"
        digest: "sha256:012bc9762d3d93fd7972c69b6d6bc44d18a8e8021a76633926e84e4bb3ecd0f0"

networks:
  edge: {}
  backend:
    internal: true
```

Next to `compose.yaml`, write `ingress.policy` with the public host of the application:

```text
podup-ingress 1
public-host app.example.com
```

Then `curl -s -H "Host: app.example.com" http://127.0.0.1:8080/index.php` goes through the filter, and a request for `/uploads/evil.php` returns 403 without reaching nginx. Only the script paths declared in the pack's `scripts` set run; the [pack page](ingress-php.md) explains how to declare more.

## Measured results

Each row was run on the example as deployed. The outputs were kept in the session log and are summarised here.

| Check | Command or request | Result |
|---|---|---|
| Settings served by FPM | `GET /index.php` | `sapi: fpm-fcgi`, `php_version: 8.5.14`; `open_basedir`, `session.save_path`, `session.cookie_*`, `opcache.validate_timestamps: 0`, `disable_functions` as set in `php.ini` |
| Session work | two requests with the `PHPSESSID` cookie | `visits` 2, then 3 |
| Upload | `POST /upload.php` with the file name `../../evil.php` | `201`, body `{"stored_as":"<32 hex>.bin","bytes":38}`; the client name is not used |
| Stored file as data | `GET /uploads/<name>` | body is the PHP source, unexecuted; `Content-Type: application/octet-stream`, `Content-Disposition: attachment`, `X-Content-Type-Options: nosniff` |
| Other `.php` paths | `/uploads/x.php`, `/uploads/<name>.php`, `/anything.php`, `/index.php/extra` | 404 from nginx; FPM logged no request for any of them |
| `upload.php` outside POST | `GET /upload.php` | 405 from PHP, so the script is reached |
| Size limits | a 2 MB body; a 1.5 MB file | 413 from nginx (`client_max_body_size 2m`); the 1.5 MB file was refused by PHP's `upload_max_filesize` (error code 1) |
| Writes that must fail | `echo x >` into the code, `vendor/`, `php.ini`, the FPM pool directory, `/var/log`, `/etc` | exit 1 each (read-only root, and the code is not writable) |
| Writes that must work | `/tmp`, `/var/lib/php/sessions`, `/var/lib/app/uploads` | written and removed |
| Outbound connection from fpm | `fsockopen("1.1.1.1", 443)` in PHP | `bool(false)`, `Network unreachable`; name resolution of `example.com` returned no address |
| Composer in the image | `command -v composer` in `fpm` | not found, exit 127 |
| noexec and interpreters | `php /tmp/marker.php` on the noexec tmpfs | prints `RAN by php file.php` |
| noexec and direct execution | `/tmp/marker.sh` with `chmod +x` | `Permission denied`, exit 126 |
| Mount options | `/proc/mounts` in `fpm` | `/tmp` and sessions: `rw,nosuid,nodev,noexec`; `/` is `ro` |
| Audit | `podup audit -f compose.yaml` | two `no_userns` findings, one per service; explained below. |

Two results are easy to misread:

- `noexec` stopped the direct execution of a script and did not stop PHP from reading and running a PHP file. A `noexec` mount is not a defence against an interpreter. The uploads never reach PHP because no route maps them to a script, and the code is not writable. Those two controls do the work.
- `environment_variables` is 25 in the FPM output. That count is the FastCGI request variables and the `USER` and `HOME` entries that FPM sets, not the container environment. The variable `PHP_INI_DIR` from the image is absent (`clear_env = yes`).

## What podup enforces and what PHP or nginx enforces

| Control | Enforced by | Notes |
|---|---|---|
| No published FastCGI listener | podup (no `ports:` on `fpm`); `audit` checks `x-podup-private-ports` | nginx chooses to talk to it, so the network decides who can reach it |
| No outbound connection from PHP | podup (`backend` is `internal: true`) | measured: no route; DNS does not resolve |
| Read-only root, writes only to declared paths | podup (`read_only: true`, and the tmpfs and volume entries) | measured with the write checks above |
| No extra privileges | podup (`cap_drop: [ALL]`, `no-new-privileges:true`) | `audit` reports them missing when absent |
| Limits | podup (`mem_limit`, `memswap_limit`, `cpus`, `pids_limit`) | `audit` reports missing limits |
| Non-root runtime user | the Containerfile (`USER 82:82`) and the compose `user:` | podup does not choose the user |
| Code and configuration cannot change | the image (root-owned, `a-w`) and the read-only root | both must stay; either alone is enough to stop a write |
| Only `.php` scripts are run, and only two | nginx location rules; FPM `security.limit_extensions = .php` | the nginx rules decide which paths reach PHP |
| Uploads are not executed | nginx serves stored names as octet-stream data; no route maps `/uploads/` to PHP; random names | measured: the marker came back as text |
| Environment hidden from scripts | FPM `clear_env = yes` | measured: `PHP_INI_DIR` absent |
| Settings | `php.ini` and `www.conf` in the image | `ini_get` in FPM shows the effective values |
| No process execution from PHP | `disable_functions` in `php.ini` | a PHP setting; it does not stop a script from being run by another route |

## Settings in php.ini and www.conf

One line each. The values are for a production image; check them against your application.

- `expose_php = Off`: PHP does not add its version to response headers.
- `display_errors = Off`, `log_errors = On`, `error_log = /proc/self/fd/2`: errors go to the container log, not to the page.
- `allow_url_fopen = Off`, `allow_url_include = Off`: no remote files through `fopen` and `include`.
- `open_basedir`: PHP file functions see only the code, the uploads, `/tmp`, the sessions and the PHP library directory. The last path depends on the image's PHP build.
- `disable_functions`: removes the functions that start other programs. An application that shells out will break here; that is intended.
- `upload_tmp_dir = /tmp`, `upload_max_filesize = 1M`, `post_max_size = 2M`, `max_file_uploads = 1`: the size limits. nginx also limits the body to 2 MB.
- `session.save_path`, `session.use_strict_mode`, `session.use_only_cookies`, `session.use_trans_sid = 0`: sessions live in a tmpfs, only cookies carry the id, and URLs never carry it.
- `session.cookie_httponly`, `session.cookie_secure`, `session.cookie_samesite = Strict`: the cookie is not visible to scripts, is sent only over HTTPS, and is not sent across sites. See the version notes and the limits below.
- `opcache.validate_timestamps = 0`: PHP does not check whether a file changed. Correct for an immutable image; a code change needs a new image and a restart.
- `clear_env = yes` (pool): workers get no container environment, so a secret placed in the environment would not reach the code. Secrets belong in files, not here.
- `security.limit_extensions = .php` (pool): the pool runs only `.php` files even if nginx were misconfigured.
- `pm.max_children`, `request_terminate_timeout`: a worker cap and a time limit per request.

Version notes:

- `ini_get` returns an empty string for `Off` (`expose_php`, `display_errors`, `allow_url_fopen`, `allow_url_include`). Read an empty value as off. Measured on PHP 8.5.14.
- `session.cookie_samesite` needs PHP 7.3 or later.
- `opcache.validate_timestamps` only matters when OPcache is loaded. The official image loads it.
- The names in `disable_functions` depend on the PHP build. A misspelled name is not reported, so check the list with `function_exists` after a change.
- The `open_basedir` library path depends on the image layout. Re-check it after an image update.

## Updating images and dependencies

- Images are pinned by digest, with the tag in a comment. To update, read the release notes, pick the new digest, change the line, and rebuild with `podup -f ... up -d --build`. A pull for the nginx image alone is `podup -f ... pull web`.
- Record the new PHP and Composer versions in the table above. The check is `php -v` and `composer --version` in the built image.
- `composer.lock` is committed. Update it in a development environment, review the diff, and commit the lock. The build runs `composer install` from the lock; it never resolves new versions.
- `--no-scripts --no-plugins` stops package install scripts and Composer plugins from running in the build. Review a package before adding it.
- No dependency is installed at runtime. A new dependency means a new image.
- If a dependency needs a private registry credential, do not use `ARG` or `ENV`: they stay in the image history. Mount it as a build secret:

```yaml
# compose.yaml
secrets:
  composer_auth:
    file: ./secrets/auth.json
services:
  fpm:
    build:
      secrets: [composer_auth]
```

```Dockerfile
RUN --mount=type=secret,id=composer_auth,target=/root/.composer/auth.json \
    composer install --no-dev --no-scripts --no-plugins --prefer-dist --optimize-autoloader --no-interaction
```

This form was not part of the measured run. `build.secrets` is documented in [docker-migration.md](docker-migration.md). The secret is not in the final image because the mount exists only during that `RUN`.

## Limits

- **`noexec` is not an interpreter control.** It stops direct execution. A PHP file on a `noexec` mount still runs with `php file.php`. Keep uploads and code away from the interpreter, not only away from execution.
- **The uploads volume is shared.** `fpm` writes it and `web` reads it. Both run as uid 82 because the first container that mounts a named volume sets its owner. The volume has no quota, and uploads are not scanned.
- **`userns_mode: auto` is not used.** It would give each service its own uid range, so the two services would not agree on the owner of the uploads volume. The first attempt failed with `Permission denied` on the upload. Both services therefore keep the default mapping, and `audit` reports `no_userns` for each. That finding stays on purpose; it is the price of a shared writable volume.
- **nginx resolves `fpm` when it starts.** When `fpm` is recreated, restart `web` as well. Measured: after `fpm` was recreated, nginx kept the old address and returned 502 (`Host is unreachable`) until `web` restarted.
- **Sessions do not survive a restart.** The session tmpfs is empty after a container restart.
- **There is no TLS in the example.** `session.cookie_secure = 1` means browsers send the session cookie only over HTTPS. The local test sends the cookie by hand for that reason. Put TLS in front of `web` before real use.
- **Mail and databases need their own internal network.** Add a network that only `fpm` and the database (or a mail relay) join, mark it `internal: true`, and never join it to `edge`. A mail relay that must reach the internet needs a path out of the backend; the internal networks do not provide one, and that path is a separate decision.
- **The example tests the deployment, not the application.** Its PHP code only shows the settings, the session and the upload.
