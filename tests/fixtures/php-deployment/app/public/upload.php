<?php

declare(strict_types=1);

// Stores one uploaded file under a random name in the uploads volume.
// The client's file name is never used: it is only read for its size and
// its temporary path. Files are served back by nginx as plain data.

const UPLOAD_DIR = '/var/lib/app/uploads';
const MAX_BYTES = 1048576;

header('Content-Type: application/json');
header('Cache-Control: no-store');

function reply(int $status, array $body): never
{
    http_response_code($status);
    echo json_encode($body, JSON_THROW_ON_ERROR) . "\n";
    exit;
}

if ($_SERVER['REQUEST_METHOD'] !== 'POST') {
    reply(405, ['error' => 'send a POST with one file in the field "file"']);
}

$file = $_FILES['file'] ?? null;
if ($file === null || $file['error'] !== UPLOAD_ERR_OK) {
    reply(400, ['error' => 'no file, or the upload failed', 'code' => $file['error'] ?? null]);
}
if (!is_uploaded_file($file['tmp_name'])) {
    reply(400, ['error' => 'not an uploaded file']);
}
if ($file['size'] > MAX_BYTES) {
    reply(413, ['error' => 'file is larger than ' . MAX_BYTES . ' bytes']);
}

$stored = bin2hex(random_bytes(16)) . '.bin';
if (!move_uploaded_file($file['tmp_name'], UPLOAD_DIR . '/' . $stored)) {
    reply(500, ['error' => 'the file could not be stored']);
}
chmod(UPLOAD_DIR . '/' . $stored, 0644);

reply(201, ['stored_as' => $stored, 'bytes' => $file['size']]);
