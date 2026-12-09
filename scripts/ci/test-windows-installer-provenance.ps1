# Runs the exact workflow verifier with dummy bytes. No package is installed or launched.
$ErrorActionPreference = 'Stop'
$lines = @(Get-Content .github/workflows/release-windows.yml)
$step = [Array]::IndexOf($lines, '      - name: Verify installer provenance before install')
if ($step -lt 0) { throw 'Windows provenance step is missing' }
$run = $step + 1
while ($run -lt $lines.Count -and $lines[$run] -ne '        run: |') { $run++ }
if ($run -eq $lines.Count) { throw 'Windows provenance run block is missing' }
$body = @()
for ($i = $run + 1; $i -lt $lines.Count; $i++) {
  if ($lines[$i] -eq '') { $body += ''; continue }
  if (-not $lines[$i].StartsWith('          ')) { break }
  $body += $lines[$i].Substring(10)
}
if ($body.Count -eq 0) { throw 'Windows provenance run block is empty' }

$temp = Join-Path ([IO.Path]::GetTempPath()) ("citrate-provenance-" + [guid]::NewGuid())
$pkg = Join-Path $temp 'pkg'
New-Item -ItemType Directory -Path $pkg -Force | Out-Null
$verifier = Join-Path $temp 'verify.ps1'
$summary = Join-Path $temp 'summary.txt'
$name = 'Citrate-Core-windows-x86_64-setup.exe'
$setup = Join-Path $pkg $name
$record = Join-Path $pkg "$name.provenance.json"
[IO.File]::WriteAllBytes($setup, [byte[]](1, 2, 3, 4))
Set-Content -LiteralPath $verifier -Value ($body -join "`n") -Encoding utf8
$saved = @{}
foreach ($key in @('RUNNER_TEMP', 'GITHUB_STEP_SUMMARY', 'GITHUB_SHA', 'GITHUB_RUN_ID', 'GITHUB_RUN_ATTEMPT', 'REUSE_BUNDLE', 'STAGE', 'REUSE_SIDECARS_RUN')) {
  $saved[$key] = [Environment]::GetEnvironmentVariable($key)
}

function Test-Case($label, $doc, [bool]$pass, [string]$reuse = '', [string]$summaryText = '') {
  $env:REUSE_BUNDLE = $reuse
  Set-Content -LiteralPath $record -Value (ConvertTo-Json -InputObject $doc -Depth 5 -Compress) -Encoding utf8
  Set-Content -LiteralPath $summary -Value ''
  $failed = $false
  try { & $verifier } catch { $failed = $true }
  if ($failed -eq $pass) { throw "${label}: expected pass=$pass, got failure=$failed" }
  if ($pass -and -not (Select-String -LiteralPath $summary -SimpleMatch $summaryText -Quiet)) {
    throw "${label}: expected summary classification was not written"
  }
}

try {
  $env:RUNNER_TEMP = $temp
  $env:GITHUB_STEP_SUMMARY = $summary
  $env:GITHUB_SHA = 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'
  $env:GITHUB_RUN_ID = '2468'
  $env:GITHUB_RUN_ATTEMPT = '2'
  $env:STAGE = 'pinned'
  $env:REUSE_SIDECARS_RUN = ''
  $version = (Get-Content src-tauri/tauri.conf.json -Raw | ConvertFrom-Json).version
  $hash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant()
  $base = [ordered]@{
    version = $version; commit = $env:GITHUB_SHA; runId = [long]2468; runAttempt = [int]2
    target = 'x86_64-pc-windows-msvc'; filename = $name; sha256 = $hash
    stage = 'pinned'; sidecarsRun = ''; unpinned = @()
  }
  Test-Case 'valid fresh' $base $true '' 'same-run installer provenance'
  Test-Case 'valid fresh candidate' $base $true '' 'release candidate (pinned stage'
  # REVIEWER-4 on #1605: how the sidecars were staged is recorded and checked against this run.
  foreach ($case in @(
      @('stage mismatch', 'stage', 'build'),
      @('bad stage', 'stage', 'other'),
      @('sidecars run mismatch', 'sidecarsRun', '777'),
      @('non-string sidecars run', 'sidecarsRun', 0),
      @('non-array unpinned', 'unpinned', 'citrate-node'),
      @('bad unpinned name', 'unpinned', @('../x')))) {
    $bad = [ordered]@{}; foreach ($key in $base.Keys) { $bad[$key] = $base[$key] }
    $bad[$case[1]] = $case[2]
    Test-Case $case[0] $bad $false
  }
  $missing = [ordered]@{}; foreach ($key in $base.Keys) { if ($key -ne 'stage') { $missing[$key] = $base[$key] } }
  Test-Case 'missing stage' $missing $false
  # A probe still smoke-tests, but is labelled so (release-local refuses it).
  $env:STAGE = 'build'
  $probe = [ordered]@{}; foreach ($key in $base.Keys) { $probe[$key] = $base[$key] }
  $probe['stage'] = 'build'; $probe['unpinned'] = @('citrate-node', 'mem-mcp')
  Test-Case 'build-stage probe' $probe $true '' 'probe; not a release candidate'
  $env:STAGE = 'pinned'
  $unp = [ordered]@{}; foreach ($key in $base.Keys) { $unp[$key] = $base[$key] }
  $unp['unpinned'] = @('hermes-sidecar')
  Test-Case 'pinned stage with an unpinned sidecar' $unp $true '' 'probe; not a release candidate'
  Test-Case 'root array' @($base) $false
  foreach ($field in @('filename', 'target', 'sha256', 'version', 'commit')) {
    $bad = [ordered]@{}; foreach ($key in $base.Keys) { $bad[$key] = $base[$key] }
    $bad[$field] = @($base[$field])
    Test-Case "array $field" $bad $false
  }
  foreach ($field in @('runId', 'runAttempt')) {
    $bad = [ordered]@{}; foreach ($key in $base.Keys) { $bad[$key] = $base[$key] }
    $bad[$field] = @($base[$field])
    Test-Case "array $field" $bad $false
    $bad[$field] = 0
    Test-Case "zero $field" $bad $false
  }
  foreach ($field in @('sha256', 'commit', 'runId', 'runAttempt', 'version')) {
    $bad = [ordered]@{}; foreach ($key in $base.Keys) { $bad[$key] = $base[$key] }
    $bad[$field] = if ($field -in @('runId', 'runAttempt')) { 999 } else { 'wrong' }
    Test-Case "mismatch $field" $bad $false
  }
  Test-Case 'valid reuse' $base $true '2468' 'bring-up reuse; not exact RC acceptance'
  Test-Case 'wrong reuse run' $base $false '999'
  Write-Host 'Windows installer provenance dummy-byte fixtures PASS'
} finally {
  foreach ($key in $saved.Keys) { [Environment]::SetEnvironmentVariable($key, $saved[$key]) }
  Remove-Item -LiteralPath $temp -Recurse -Force
}
