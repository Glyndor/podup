# Django, Laravel and WordPress behind the ingress filter

There is no pack for these three products. The published advisories for each were read first. Of 179 Django advisories, 10 can be refused by looking at a request, and the baseline pack already refuses most of those. About 25 more are softened by the limits of the filter, such as sizes and rates. 140 are defects inside the application, and 4 give too little detail to judge. Of 64 Laravel advisories, 4 can be refused, 4 are softened and 56 are defects inside the application. The advisory database that was read does not list WordPress core, and most attacks on WordPress go through its plugins, which no general rule covers. For all of these, an upgrade is the only fix. The filter does not replace it.

## What audit tells you

`podup audit` reports a service that serves Django, Laravel, WordPress or plain PHP on a published port without an ingress filter. The check is `framework_without_ingress_filter`. It is low and informational, so it never fails a run. The finding names the lines to add.

The check recognises each product in these ways. The image name comes from the compose file. The files come from the build folder.

- WordPress: the official `wordpress` image, or a `wp-config.php`, `wp-login.php` or `wp-includes/version.php` file.
- Laravel: an `artisan` file, and `laravel/framework` in the `require` of `composer.json`.
- Django: a `manage.py` file that names `DJANGO_SETTINGS_MODULE`.
- PHP: a `composer.json`, an `index.php` or a `public/index.php` file.

A wrong guess costs one line of text. Nothing is turned on by itself. The check runs nothing.

## Django

Select the baseline pack, as [the ingress page](ingress.md) shows. Django has no pack of its own.

### Optional rules

Each rule is one line of the policy. Copy the lines you need into the policy file, then run `podup up`.

Admin:

```text
deny django-admin prefix=/admin/
```

It refuses every request under `/admin/`. The admin is not reachable through the published address, so reach it from inside the host or publish it on another address.

Debug toolbar:

```text
deny django-debug-toolbar prefix=/__debug__/
```

It refuses every request under `/__debug__/`. It costs nothing on a production site, where the toolbar is not in use.

## Laravel

Select the `php` pack, as [the PHP page](ingress-php.md) shows. Laravel has no pack of its own.

### Optional rules

Ignition:

```text
deny laravel-ignition prefix=/_ignition/
```

It refuses the error pages of Ignition. It costs nothing on a production site, where Ignition is off.

Debug bar:

```text
deny laravel-debugbar prefix=/_debugbar/
```

It refuses the pages of the debug bar. It costs nothing on a production site.

Telescope:

```text
deny laravel-telescope prefix=/telescope
```

It refuses the Telescope pages. Its page is not reachable through the published address.

Horizon:

```text
deny laravel-horizon prefix=/horizon
```

It refuses the Horizon dashboard. Its page is not reachable through the published address.

The `.env` file needs no rule. The baseline pack refuses it with the rule `base.env`.

## WordPress

Select the `php` pack, as [the PHP page](ingress-php.md) shows. WordPress has no pack of its own.

### Optional rules

Uploads:

```text
set uploads /wp-content/uploads/
```

It makes the upload rules of the `php` pack cover `/wp-content/uploads/`, so nothing under that folder runs as PHP. It costs nothing, because a file a visitor sent is never run as PHP.

Entry points of XML-RPC:

```text
deny wp-xmlrpc last=xmlrpc.php
```

It refuses every request for `xmlrpc.php`. It costs Jetpack, the WordPress mobile apps and pingbacks, which stop working.

Version files:

```text
deny wp-version-files last=readme.html,license.txt
```

It refuses the readme and license files, which name the WordPress version. It costs nothing.

Debug log:

```text
deny wp-debug-log last=debug.log
```

It refuses every file named `debug.log`, in any folder. It costs nothing.

The `php.entry` rule of the `php` pack lets through only the PHP files listed in `set scripts`. WordPress serves many PHP files, among them the admin, the login page, cron and comments. This page gives no list of them, because no list was tested against a running WordPress. Until you have your own list, leave `php.entry` out with an `except` line, written as [the PHP page](ingress-php.md) shows: `except php.entry <your reason>`. With that rule left out, the filter no longer refuses PHP files that are not entry points. Keep the other rules.

## What these rules do not do

- The rules refuse requests by their path. They do not read request bodies or sessions.
- A renamed admin path passes, and so does a plugin's own endpoint.
- A defect behind a URL that the application needs passes, because that URL is legitimate.
- Keep the application and every WordPress plugin upgraded. An upgrade is the only fix for the defects these rules do not reach.
