<?php

declare(strict_types=1);

// Reports the settings PHP-FPM is really using, and counts visits per session.
// Served through FastCGI, so the values come from the pool, not from the CLI.

session_start();
$_SESSION['visits'] = ($_SESSION['visits'] ?? 0) + 1;

$settings = [];
foreach ([
    'expose_php',
    'display_errors',
    'allow_url_fopen',
    'allow_url_include',
    'open_basedir',
    'upload_tmp_dir',
    'upload_max_filesize',
    'post_max_size',
    'session.save_path',
    'session.cookie_httponly',
    'session.cookie_secure',
    'session.cookie_samesite',
    'session.use_strict_mode',
    'opcache.validate_timestamps',
    'disable_functions',
] as $key) {
    $settings[$key] = ini_get($key);
}

header('Content-Type: application/json');
header('Cache-Control: no-store');

echo json_encode([
    'sapi' => PHP_SAPI,
    'php_version' => PHP_VERSION,
    'settings' => $settings,
    'environment_variables' => count(getenv()),
    'environment_names' => array_keys(getenv()),
    'image_variable_visible' => getenv('PHP_INI_DIR') !== false,
    'visits' => $_SESSION['visits'],
], JSON_PRETTY_PRINT | JSON_THROW_ON_ERROR) . "\n";
