#Requires -Version 5.1
#
# podup installer for Windows - downloads a release binary, verifies it and
# installs it.
#
# Usage:
#   irm https://glyndor.net/podup/install/windows | iex
#
# Environment:
#   PODUP_VERSION              Release tag to install (e.g. v0.3.0). Default: latest.
#   PODUP_INSTALL_DIR          Installation directory. Default: %LOCALAPPDATA%\Programs\podup.
#   PODUP_RELEASE_PUBKEY_B64   Override the baked-in Ed25519 release public key (for forks).

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
# PowerShell 7.3+ turns a non-zero native exit into a terminating error under
# ErrorActionPreference='Stop'. We branch on $LASTEXITCODE ourselves (a failed
# signature check is expected control flow, not a fatal error), so opt out.
# Harmless no-op on Windows PowerShell 5.1, which lacks this variable.
$PSNativeCommandUseErrorActionPreference = $false

$Repo = 'Glyndor/podup'
$Version = if ($env:PODUP_VERSION) { $env:PODUP_VERSION } else { 'latest' }
$InstallDir = if ($env:PODUP_INSTALL_DIR) { $env:PODUP_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\podup' }

function Write-LogInfo($msg)  { Write-Host "[info] $msg" -ForegroundColor Blue }
function Write-LogOk($msg)    { Write-Host "[ ok ] $msg" -ForegroundColor Green }
function Write-LogError($msg) { Write-Host "[fail] $msg" -ForegroundColor Red }
function Fail($msg) { Write-LogError $msg; exit 1 }

# --- Platform detection ------------------------------------------------------

$osArch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
switch ($osArch) {
	'X64'   { $Arch = 'x86_64' }
	'Arm64' { $Arch = 'arm64' }
	default { Fail "Unsupported architecture: $osArch (supported: x86_64, arm64)" }
}

$Artifact = "podup-windows-$Arch.exe"

# --- Resolve download URL ----------------------------------------------------

if ($Version -eq 'latest') {
	$BaseUrl = "https://github.com/$Repo/releases/latest/download"
} elseif ($Version -match '^v[0-9]+\.[0-9]+\.[0-9]+$') {
	$BaseUrl = "https://github.com/$Repo/releases/download/$Version"
} else {
	Fail "PODUP_VERSION must be 'latest' or a semver tag like v1.2.3, got: $Version"
}

# Windows PowerShell 5.1 defaults to TLS 1.0/1.1; force at least TLS 1.2 for
# GitHub, and allow TLS 1.3 too where the host's .NET Framework defines it
# (an exact Tls12 assignment would exclude a newer, already-supported
# protocol; older .NET Framework builds do not expose the Tls13 member, so
# fall back to Tls12 alone rather than fail the install over it).
try {
	[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 -bor [Net.SecurityProtocolType]::Tls13
} catch {
	[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
}

$TmpDir = New-Item -ItemType Directory -Path (Join-Path ([System.IO.Path]::GetTempPath()) ([System.IO.Path]::GetRandomFileName()))

try {
	# --- Download ------------------------------------------------------------

	# 200 MB, the most any downloaded file may weigh. A download is read from the
	# response in blocks and the ceiling holds while it is read, whatever the
	# response says about its length (Invoke-WebRequest would write the whole
	# body before anything could check it). -TimeoutSec caps the whole request,
	# so a stalled or never-ending response cannot hang the installer.
	$MaxDownloadBytes = 209715200
	$DownloadTimeoutSec = 300

	# Copy a response body into a file, counting the bytes as they arrive: nothing
	# past the ceiling is written, a body shorter than its declared length is
	# refused, and the partial file is removed on any failure.
	function Save-LimitedStream {
		param([System.IO.Stream]$Source, [string]$Path, [long]$MaxBytes, [int]$TimeoutSec, $ExpectedBytes = $null)
		$buffer = New-Object byte[] 65536
		$total = [long]0
		$complete = $false
		$clock = [System.Diagnostics.Stopwatch]::StartNew()
		$file = [System.IO.File]::Open($Path, [System.IO.FileMode]::Create, [System.IO.FileAccess]::Write)
		try {
			while ($true) {
				$read = $Source.ReadAsync($buffer, 0, $buffer.Length)
				$left = [long]$TimeoutSec * 1000 - $clock.ElapsedMilliseconds
				if ($left -le 0 -or -not $read.Wait([int]$left)) { throw "Timed out after $TimeoutSec seconds" }
				$count = $read.Result
				if ($count -eq 0) { break }
				if ($total + $count -gt $MaxBytes) { throw "Download too large (over $MaxBytes bytes)" }
				$file.Write($buffer, 0, $count)
				$total += $count
			}
			if ($null -ne $ExpectedBytes -and $total -ne $ExpectedBytes) {
				throw "Incomplete download: $total of $ExpectedBytes bytes"
			}
			$complete = $true
		} finally {
			$file.Dispose()
			if (-not $complete) { Remove-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue }
		}
	}

	# One download request with redirects switched off, streamed into $OutFile
	# under the ceiling. Returns the same shape as Invoke-HttpHop.
	function Save-HttpDownload {
		param([string]$Uri, [string]$OutFile, [hashtable]$Headers, [int]$TimeoutSec, [long]$MaxBytes)
		Add-Type -AssemblyName System.Net.Http
		$handler = New-Object System.Net.Http.HttpClientHandler
		$handler.AllowAutoRedirect = $false
		$client = New-Object System.Net.Http.HttpClient -ArgumentList $handler
		$response = $null
		try {
			$client.Timeout = [TimeSpan]::FromSeconds($TimeoutSec)
			$client.DefaultRequestHeaders.Add('User-Agent', 'podup-installer')
			if ($Headers) {
				foreach ($name in $Headers.Keys) { $client.DefaultRequestHeaders.Add($name, [string]$Headers[$name]) }
			}
			$response = $client.GetAsync($Uri, [System.Net.Http.HttpCompletionOption]::ResponseHeadersRead).GetAwaiter().GetResult()
			$code = [int]$response.StatusCode
			if ($code -ge 300 -and $code -lt 400) {
				$location = ''
				if ($null -ne $response.Headers.Location) { $location = $response.Headers.Location.OriginalString }
				return [pscustomobject]@{ StatusCode = $code; Location = $location; Content = $null }
			}
			if ($code -ge 400) { throw "HTTP status $code from $Uri" }
			$length = $response.Content.Headers.ContentLength
			if ($null -ne $length -and $length -gt $MaxBytes) { throw "Download too large (over $MaxBytes bytes)" }
			$body = $response.Content.ReadAsStreamAsync().GetAwaiter().GetResult()
			Save-LimitedStream -Source $body -Path $OutFile -MaxBytes $MaxBytes -TimeoutSec $TimeoutSec -ExpectedBytes $length
			return [pscustomobject]@{ StatusCode = $code; Location = $null; Content = $null }
		} finally {
			if ($response) { $response.Dispose() }
			$client.Dispose()
		}
	}

	# One request with redirects switched off, so the caller sees the 3xx and
	# decides. A request that saves to a file goes through Save-HttpDownload. Windows PowerShell 5.1 throws a WebException for a 3xx here and
	# carries the response on the exception (headers are a WebHeaderCollection);
	# PowerShell 7 either throws an HttpResponseException carrying an
	# HttpResponseMessage (Location is a Uri) or returns the 3xx outright, so
	# all three shapes are read. Any other failure is rethrown unchanged.
	# Returns StatusCode, Location (the raw header text, or $null) and Content.
	function Invoke-HttpHop {
		param([string]$Uri, [string]$OutFile, [hashtable]$Headers, [int]$TimeoutSec)
		if ($OutFile) {
			return Save-HttpDownload -Uri $Uri -OutFile $OutFile -Headers $Headers -TimeoutSec $TimeoutSec -MaxBytes $MaxDownloadBytes
		}
		$request = @{ Uri = $Uri; UseBasicParsing = $true; TimeoutSec = $TimeoutSec; MaximumRedirection = 0 }
		if ($Headers) { $request.Headers = $Headers }
		$threw = $false
		try {
			$response = Invoke-WebRequest @request
		} catch {
			$response = $_.Exception.Response
			if ($null -eq $response) { throw }
			$threw = $true
		}
		$code = [int]$response.StatusCode
		if ($code -lt 300 -or $code -ge 400) {
			if ($threw) { throw "HTTP status $code from $Uri" }
			return [pscustomobject]@{ StatusCode = $code; Location = $null; Content = $response.Content }
		}
		$location = $null
		$respHeaders = $response.Headers
		if ($respHeaders -is [System.Net.WebHeaderCollection]) {
			$location = $respHeaders['Location']
		} elseif ($respHeaders -is [System.Collections.IDictionary]) {
			if ($respHeaders.Contains('Location')) { $location = @($respHeaders['Location'])[0] }
		} elseif ($null -ne $respHeaders.Location) {
			$location = $respHeaders.Location.OriginalString
		}
		return [pscustomobject]@{ StatusCode = $code; Location = [string]$location; Content = $null }
	}

	# Fetch a URL, following redirects by hand so every hop can be checked: the
	# request URL and each Location must be https, and a relative Location is
	# resolved against the URL that returned it. Invoke-WebRequest follows
	# redirects on its own with no scheme restriction, which would let a hop to
	# http:// carry a download in the clear. install.sh pins curl to https for
	# redirects and the Rust updater refuses them too; this is the same rule.
	# More than $MaxRedirects hops is refused as a loop.
	function Invoke-HttpsRequest {
		param([string]$Uri, [string]$OutFile, [hashtable]$Headers, [int]$TimeoutSec, [int]$MaxRedirects = 5)
		$current = $Uri
		for ($hop = 0; $hop -le $MaxRedirects; $hop++) {
			if (-not $current.StartsWith('https://', [System.StringComparison]::OrdinalIgnoreCase)) {
				throw "Refusing a non-https URL: $current"
			}
			$result = Invoke-HttpHop -Uri $current -OutFile $OutFile -Headers $Headers -TimeoutSec $TimeoutSec
			if ($result.StatusCode -lt 300) { return $result }
			if (@(301, 302, 303, 307, 308) -notcontains $result.StatusCode) {
				throw "Unexpected HTTP status $($result.StatusCode) from $current"
			}
			if (-not $result.Location) { throw "Redirect from $current has no Location" }
			$next = $null
			if (-not [System.Uri]::TryCreate([System.Uri]$current, [string]$result.Location, [ref]$next)) {
				throw "Redirect from $current has an invalid Location"
			}
			$current = $next.AbsoluteUri
		}
		throw "Too many redirects (over $MaxRedirects) from $Uri"
	}

	function Get-ReleaseFile($name) {
		$dest = Join-Path $TmpDir $name
		$url = "$BaseUrl/$name"
		try {
			$null = Invoke-HttpsRequest -Uri $url -OutFile $dest -TimeoutSec $DownloadTimeoutSec
		} catch {
			Fail "Download failed: $url ($($_.Exception.Message))"
		}
		return $dest
	}

	# Resolve the actual release tag from the GitHub releases API when the
	# caller leaves the version at its default ('latest'). The signature over
	# SHA256SUMS binds the asset bytes but not the release tag, so a CDN or
	# transparent-proxy replay can serve an older, *legitimately* signed
	# binary and matching manifest - both still verify cryptographically. We
	# pin the staged binary's reported --version to this resolved tag in
	# the self-test (Test-StagedVersion) to close that window. Without this
	# resolution we cannot self-test against the literal string 'latest',
	# and using the binary's own --version as the truth would be circular
	# (that is exactly the attack).
	function Resolve-ReleaseTag {
		$apiUrl = "https://api.github.com/repos/$Repo/releases/latest"
		try {
			$resp = Invoke-HttpsRequest -Uri $apiUrl -Headers @{ 'Accept' = 'application/vnd.github+json' } -TimeoutSec 60
		} catch {
			Fail "Cannot resolve latest release tag from $apiUrl ($($_.Exception.Message))"
		}
		# Use ErrorAction to surface a bad response as a fatal condition rather
		# than silently emitting $null and moving on.
		try {
			$json = $resp.Content | ConvertFrom-Json -ErrorAction Stop
		} catch {
			Fail "Malformed GitHub releases JSON from /releases/latest"
		}
		if (-not $json.tag_name) {
			Fail "GitHub releases response missing tag_name"
		}
		return [string]$json.tag_name
	}

	# Confirm the staged binary's --version reports the resolved release
	# tag. This closes the signed-release rollback window: a replayed older
	# binary passes the Ed25519 signature, the SHA-256 digest, and the build
	# provenance (the manifest and the asset are both legitimately signed),
	# but its --version still reports the old release. The self-test refuses
	# such an install the same way the Rust `podup update` does
	# (internal/update/install/self_test.rs:64-120).
	#
	# Strict equality, with one optional leading 'v'. Each whitespace-
	# delimited token in the staged binary's --version output is compared
	# in full; a starts_with / substring match would let `3.7.0-dev` slip
	# past the `3.7.0` check, which is the rollback case this gate exists
	# to reject. Matches the Rust behaviour token-for-token.
	function Test-StagedVersion {
		param(
			[string]$StagedPath,
			[string]$ResolvedTag
		)
		$expected = if ($ResolvedTag.StartsWith('v')) { $ResolvedTag.Substring(1) } else { $ResolvedTag }
		# This is the first launch of the new binary, so a host with Smart
		# App Control enabled refuses it here: the release carries no
		# Authenticode signature, which is what Smart App Control reads (the
		# Ed25519 signature over SHA256SUMS proves provenance, not that).
		# Whether the refusal surfaces as an exception or as a non-zero exit
		# has not been measured, so both failures carry the pointer. A launch
		# that succeeds has already shown Smart App Control let it through,
		# which is why the install no longer prints this on success.
		$refusalNote = ' - if Windows refused to launch it, podup.exe carries no Authenticode signature and Smart App Control blocks unsigned binaries; see the Windows notes under "Optional: macOS, Windows and other Linux distributions" in the README (https://github.com/Glyndor/podup#install) for the route that works today'
		# Run the staged binary's --version. A non-zero exit (or a missing
		# file) fails closed.
		# Continue around the call: stderr captured with 2>&1 would end the script under Stop.
		$savedPreference = $ErrorActionPreference
		$ErrorActionPreference = 'Continue'
		$global:LASTEXITCODE = -1
		try {
			$reported = & $StagedPath --version 2>&1
			$exitCode = $LASTEXITCODE
		} catch {
			$exitCode = -1
		} finally {
			$ErrorActionPreference = $savedPreference
		}
		if ($exitCode -ne 0) {
			Remove-Item -Path $StagedPath -Force -ErrorAction SilentlyContinue
			Fail "Could not run $StagedPath --version to self-test the staged binary$refusalNote"
		}
		$reportedStr = ($reported | Out-String).TrimEnd()
		$tokens = $reportedStr -split '\s+'
		foreach ($token in $tokens) {
			if (($token -eq $expected) -or ($token -eq "v$expected")) {
				Write-LogOk "Reported --version matches $ResolvedTag"
				return
			}
		}
		Remove-Item -Path $StagedPath -Force -ErrorAction SilentlyContinue
		Write-LogError "Staged binary reports `"$reportedStr`", expected $ResolvedTag"
		Fail "Refusing to install: staged binary's --version does not match the resolved release tag (possible rollback) - the staged file has been removed"
	}

	# Compare complete release versions without fixed-width integer overflow.
	function Compare-PodupVersion {
		param([string]$Left, [string]$Right)
		if ($Left -cnotmatch '\Av?[0-9]+\.[0-9]+\.[0-9]+\z' -or
			$Right -cnotmatch '\Av?[0-9]+\.[0-9]+\.[0-9]+\z') { return $null }
		$lhs = ($Left -creplace '^v', '') -split '\.'
		$rhs = ($Right -creplace '^v', '') -split '\.'
		for ($i = 0; $i -lt 3; $i++) {
			$a = $lhs[$i].TrimStart([char]'0')
			$b = $rhs[$i].TrimStart([char]'0')
			if ($a.Length -lt $b.Length) { return -1 }
			if ($a.Length -gt $b.Length) { return 1 }
			$order = [string]::CompareOrdinal($a, $b)
			if ($order -ne 0) { return [Math]::Sign($order) }
		}
		return 0
	}

	function Test-NoDowngrade {
		param([string]$TargetPath, [string]$ResolvedTag, [string]$RequestedVersion)
		# An explicit tag also authorizes an intentional downgrade.
		if ($RequestedVersion -ne 'latest') { return }
		if ($null -eq (Compare-PodupVersion $ResolvedTag $ResolvedTag)) {
			Fail "Invalid resolved release tag: $ResolvedTag"
		}
		# Unreadable or broken binaries must remain replaceable.
		if (-not (Test-Path -LiteralPath $TargetPath)) { return }
		# Continue around the call, so a broken binary is skipped rather than ending the script.
		$savedPreference = $ErrorActionPreference
		$ErrorActionPreference = 'Continue'
		$global:LASTEXITCODE = -1
		try {
			$reported = & $TargetPath --version 2>$null
			$exitCode = $LASTEXITCODE
		} catch {
			return
		} finally {
			$ErrorActionPreference = $savedPreference
		}
		if ($exitCode -ne 0) { return }
		$reportedStr = ($reported | Out-String).Trim()
		if ($reportedStr -cnotmatch '\Apodup\s+(?:version\s+)?(v?[0-9]+\.[0-9]+\.[0-9]+)\z') { return }
		$installed = $Matches[1]
		if ((Compare-PodupVersion $ResolvedTag $installed) -eq -1) {
			Fail "Refusing downgrade: installed $installed is newer than $ResolvedTag. Set PODUP_VERSION=$ResolvedTag explicitly to install this older release."
		}
	}

	# Resolve before fetching assets so a replay cannot downgrade a working install.
	$ResolvedTag = if ($Version -eq 'latest') {
		Write-LogInfo 'Resolving latest release tag ...'
		Resolve-ReleaseTag
	} else {
		$Version
	}
	$target = Join-Path $InstallDir 'podup.exe'
	Test-NoDowngrade -TargetPath $target -ResolvedTag $ResolvedTag -RequestedVersion $Version

	Write-LogInfo "Downloading $Artifact ($Version) ..."
	$artifactPath = Get-ReleaseFile $Artifact
	$sumsPath = Get-ReleaseFile 'SHA256SUMS'
	$sigPath  = Get-ReleaseFile 'SHA256SUMS.sig'

	# --- Verify --------------------------------------------------------------

	# Checksum alone is not a trust anchor: a tampered release can ship a matching
	# SHA256SUMS. The binary is trusted only after at least one cryptographic proof
	# tied to the release key or the repository's build identity succeeds - the
	# Ed25519 signature over SHA256SUMS, or the GitHub build-provenance attestation.
	# If neither verifier can run, the install fails closed.

	# Baked-in base64 (unpadded) raw Ed25519 public keys (32 bytes each) matching
	# the release signing key. Up to two are accepted: the
	# second is empty except during a key rotation, when it holds the new key so a
	# release signed by either key verifies. The signature passes if any key
	# validates. Override for a fork via PODUP_RELEASE_PUBKEY_B64 / _PUBKEY2_B64.
	$PubKeyB64  = if ($env:PODUP_RELEASE_PUBKEY_B64) { $env:PODUP_RELEASE_PUBKEY_B64 } else { 'HFv7vg5FCY7YyKUDbJhaQSfB9SboJGSblJtFbLmLHzM' }
	$PubKey2B64 = if ($env:PODUP_RELEASE_PUBKEY2_B64) { $env:PODUP_RELEASE_PUBKEY2_B64 } else { '' }
	$PubKeys = @($PubKeyB64, $PubKey2B64 | Where-Object { $_ })

	$verified = $false

	# Locate a python interpreter that has the 'cryptography' package. Each
	# candidate carries any leading args (the 'py' launcher needs '-3').
	#
	# The probe runs with -I, the isolated mode. `python -c` puts the
	# current directory at the front of sys.path, so a `cryptography/`
	# package planted in the directory the installer was started from is
	# imported instead of the real one: the probe then reports a usable
	# interpreter that cannot verify anything, and the planted code runs
	# with the installer's privileges. -I removes the current directory
	# (and the user site directory) from the search path, so only what the
	# system installed can be imported. The verification script itself is
	# read from $TmpDir, not from the current directory, so it never had
	# that exposure.
	#
	# Every refused candidate is added to $Refusals with its reason, so the
	# caller can say what was tried. The probe runs with the error preference
	# at Continue: Windows PowerShell 5.1 turns the stderr of a native command
	# into an error that Stop would end the script on, and the Microsoft Store
	# alias python3.exe writes to stderr and exits 9009.
	function Find-Python {
		param([System.Collections.Generic.List[string]]$Refusals)
		$candidates = @(
			@{ Exe = 'python3'; Pre = @() },
			@{ Exe = 'python';  Pre = @() },
			@{ Exe = 'py';      Pre = @('-3') }
		)
		foreach ($c in $candidates) {
			$label = (@($c.Exe) + $c.Pre) -join ' '
			if (-not (Get-Command $c.Exe -ErrorAction SilentlyContinue)) {
				if ($null -ne $Refusals) { $Refusals.Add("$label is not on PATH") }
				continue
			}
			$probeArgs = $c.Pre + @('-I', '-c', 'from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey')
			$savedPreference = $ErrorActionPreference
			$ErrorActionPreference = 'Continue'
			$global:LASTEXITCODE = -1
			$code = -1
			$thrown = $null
			try {
				& $c.Exe @probeArgs *> $null
				$code = $LASTEXITCODE
			} catch {
				$thrown = $_.Exception.Message
			} finally {
				$ErrorActionPreference = $savedPreference
			}
			if ($null -eq $thrown -and $code -eq 0) { return $c }
			$why = if ($null -ne $thrown) { "could not be started: $thrown" } else { "exited with code $code" }
			if ($null -ne $Refusals) { $Refusals.Add("$label $why") }
		}
		return $null
	}

	Write-LogInfo 'Verifying SHA256SUMS signature ...'
	if ($PubKeys.Count -gt 0) {
		$refusals = New-Object 'System.Collections.Generic.List[string]'
		$python = Find-Python -Refusals $refusals
		if ($python) {
			$pyScript = Join-Path $TmpDir 'verify_ed25519.py'
			# Python source - indentation is significant, keep as-is.
			# Exit codes: 0 verified, 1 signature present but INVALID (tampered),
			# 2 unused on this path (no python3/cryptography already handled
			# above), 3 the configured release key is malformed (a configuration
			# problem, kept distinct from rc=1 so the caller can report it
			# without scaring the user about the release).
			$pySource = @'
import base64, binascii, sys
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey
from cryptography.exceptions import InvalidSignature
sig_file, data_file = sys.argv[1], sys.argv[2]
sig = open(sig_file, "rb").read()
data = open(data_file, "rb").read()
for slot, pubkey_b64 in enumerate(sys.argv[3:]):
    try:
        # Pad to a 4-byte boundary the way sign.py does: the installer stores
        # the key unpadded, and a stricter decoder would reject a fixed two-"="
        # suffix when the key is already a multiple of four chars long.
        raw = base64.b64decode(pubkey_b64 + "=" * (-len(pubkey_b64) % 4))
        Ed25519PublicKey.from_public_bytes(raw).verify(sig, data)
        sys.exit(0)
    except (binascii.Error, ValueError) as exc:
        print("configured release key slot %d is malformed: %s" % (slot, exc), file=sys.stderr)
        sys.exit(3)
    except InvalidSignature:
        continue
sys.exit(1)
'@
			Set-Content -Path $pyScript -Value $pySource -Encoding ASCII
			$pyArgs = $python.Pre + @($pyScript, $sigPath, $sumsPath) + $PubKeys
			& $python.Exe @pyArgs
			$pyExit = $LASTEXITCODE
			if ($pyExit -eq 0) {
				Write-LogOk 'SHA256SUMS signature verified'
				$verified = $true
			} elseif ($pyExit -eq 3) {
				Fail 'Configured release key is malformed - check PODUP_RELEASE_PUBKEY_B64 / PODUP_RELEASE_PUBKEY2_B64 environment variables and re-run'
			} else {
				Fail 'SHA256SUMS signature verification failed - release may be tampered'
			}
		} else {
			# A release public key IS configured: the pinned key is the trust anchor
			# and must not be silently bypassed in favour of the (repo-scoped)
			# attestation. Fail closed.
			$tried = if ($refusals.Count -gt 0) { ' Tried: ' + ($refusals -join '; ') + '.' } else { '' }
			Fail "python3 with the 'cryptography' package is required to verify the release signature against the pinned key.$tried A Microsoft Store alias named python3 or python is not Python. Install Python 3 with 'cryptography' and re-run."
		}
	} else {
		Write-LogInfo 'no release public key configured - skipping Ed25519 signature check'
	}

	# Build-provenance attestation: proves the binary was produced by this repo's
	# release workflow (GitHub OIDC). Defence-in-depth next to the pinned key; the
	# trust anchor when no release public key is configured. Pinned to the release
	# workflow - a repo-scoped check would accept an attestation from any workflow
	# in the repo.
	$ghAttestation = $false
	if (Get-Command gh -ErrorAction SilentlyContinue) {
		# Continue around the call: see Find-Python for why Stop cannot be used here.
		$savedPreference = $ErrorActionPreference
		$ErrorActionPreference = 'Continue'
		$global:LASTEXITCODE = -1
		try {
			& gh attestation --help *> $null
			$ghAttestation = ($LASTEXITCODE -eq 0)
		} catch {
			$ghAttestation = $false
		} finally {
			$ErrorActionPreference = $savedPreference
		}
	}
	if ($ghAttestation) {
		Write-LogInfo 'Verifying artifact attestation ...'
		& gh attestation verify $artifactPath --repo $Repo --signer-workflow "$Repo/.github/workflows/release.yml" | Out-Null
		if ($LASTEXITCODE -ne 0) { Fail "Attestation verification failed for $Artifact" }
		Write-LogOk 'Attestation verified'
		$verified = $true
	} else {
		Write-LogInfo 'GitHub CLI with attestation support not found - cannot check attestation'
	}

	# Fail closed: a strong cryptographic proof is mandatory. A checksum alone is not
	# a trust anchor, and there is no opt-out - hardened environments require
	# verifiable supply-chain integrity at install time.
	if (-not $verified) {
		Fail "No signature or attestation verifier available. Install 'gh' (>= 2.49) or python3 with the 'cryptography' package, or set PODUP_RELEASE_PUBKEY_B64, then re-run."
	}

	Write-LogInfo 'Verifying SHA-256 checksum ...'
	$expectedLine = Select-String -Path $sumsPath -Pattern ("\s" + [regex]::Escape($Artifact) + "$") | Select-Object -First 1
	if (-not $expectedLine) { Fail "No checksum entry for $Artifact in SHA256SUMS" }
	$expected = ($expectedLine.Line -split '\s+')[0].ToLower()
	$actual = (Get-FileHash -Path $artifactPath -Algorithm SHA256).Hash.ToLower()
	if ($expected -ne $actual) { Fail "Checksum verification failed for $Artifact" }
	Write-LogOk 'Checksum verified'

	# Recheck before staging if another installer changed the target during download.
	Test-NoDowngrade -TargetPath $target -ResolvedTag $ResolvedTag -RequestedVersion $Version

	# --- Install -------------------------------------------------------------

	if (-not (Test-Path $InstallDir)) {
		New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
	}
	# A running .exe cannot be overwritten, but it can be renamed. Unify
	# with the Rust updater (internal/update/install/backup.rs:17-122): rename
	# the in-use target aside to *.podup-update-old, move the staged binary in, then
	# best-effort remove the leftover. If the staged → target rename
	# fails, the old binary is restored from that backup so the user is never
	# left without a working podup. The backup name is the target's whole file
	# name plus the suffix, so a copy the user keeps beside the binary under
	# another name is never replaced or removed, and a kill between the two
	# renames leaves a single recoverable sibling rather than a
	# stale partial.
	$backup = $target + '.podup-update-old'
	$staged = Join-Path $InstallDir '.podup.install.exe'
	if (Test-Path -LiteralPath $staged) {
		Remove-Item -LiteralPath $staged -Force
	}
	Copy-Item -Path $artifactPath -Destination $staged -Force

	# Self-test against the staged binary BEFORE the move into place. The
	# signed manifest binds the asset bytes but not the release tag, so a
	# CDN or transparent-proxy replay can serve an older, *legitimately*
	# signed binary and matching SHA256SUMS - both still verify. The
	# staged binary's --version still reports the old release, and we
	# refuse. Mirrors the Rust self_test at
	# internal/update/install/self_test.rs:64-120.
	Test-StagedVersion -StagedPath $staged -ResolvedTag $ResolvedTag

	# Move the in-use target aside. Drop any stale leftover from a prior
	# interrupted install (a best-effort removal we still clean up at the
	# start of the next run, but the install path itself should not blow
	# up on it).
	if (Test-Path -LiteralPath $backup) {
		Remove-Item -LiteralPath $backup -Force
	}
	if (Test-Path -LiteralPath $target) {
		Move-Item -LiteralPath $target -Destination $backup -Force
	}
	# Move the verified staged binary into place. If this fails (target
	# directory read-only, AV scanner has the file open, …) restore the
	# old binary so podup is not uninstalled by a failed upgrade.
	try {
		Move-Item -LiteralPath $staged -Destination $target -Force
	} catch {
		if (Test-Path -LiteralPath $backup) {
			try {
				Move-Item -LiteralPath $backup -Destination $target -Force
			} catch {
				Fail "Failed to install the new binary AND to restore the previous one from $backup - re-run the installer: $($_.Exception.Message)"
			}
		}
		Fail "Failed to install the new binary, restored the previous one from ${backup}: $($_.Exception.Message)"
	}
	# Best-effort remove the backup: it may still be locked by the running
	# process, in which case the next updater run reaps it on entry.
	Remove-Item -LiteralPath $backup -Force -ErrorAction SilentlyContinue

	# Add the install dir to the user PATH if it is not already there.
	$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
	$onPath = ($userPath -split ';') -contains $InstallDir
	if (-not $onPath) {
		$newPath = if ([string]::IsNullOrEmpty($userPath)) { $InstallDir } else { "$userPath;$InstallDir" }
		[Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
		$env:Path = "$env:Path;$InstallDir"
		Write-LogInfo "Added $InstallDir to your user PATH (restart your shell to pick it up)"
	}

	$installed = & $target --version
	Write-LogOk "podup installed: $installed"
} finally {
	Remove-Item -Path $TmpDir -Recurse -Force -ErrorAction SilentlyContinue
}
