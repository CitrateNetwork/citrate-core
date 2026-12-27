# created: 2026-12-18 | branch: feat/v60-l0-wp31-windows-llama-crt
# author: Larry Klosowski + Claude Opus 5.5 (WIN-FIX lane, 0.6.3)
# status: active
#
# Windows update in place (core #777, the installer half), on a throwaway runner user:
#   1. install the PUBLISHED old installer (-OldInstaller, sha256 -OldSha256) per-user, silently;
#   2. launch it and wait for its node sidecar, so the update meets a running app and sidecars;
#   3. hand over exactly as tauri-plugin-updater 2.10.1 does on Windows (src/updater.rs install):
#      start the new NSIS installer with "/P /R /UPDATE /ARGS" (passive, restart, update mode),
#      then end the app at once with no cleanup (the plugin calls std::process::exit(0), so the
#      sidecars are still running when the installer starts);
#   4. require: installer exit 0, the same per-user install dir, DisplayVersion = -NewVersion,
#      citrate-core.exe replaced (sha256 differs from the old one), the new llama runtime in place,
#      the app restarted by the installer (/R) from the install dir, and every file the old version
#      had in its data dirs still there;
#   5. quit, uninstall.
# What this does NOT prove: the plugin's feed fetch and minisign check (Linux K1-L update-e2e
# covers those on the same plugin version) and a real installed 0.6.2 finding 0.6.3 on the
# owner-signed feed (the release rehearsal).
#
# Evidence (no key material: listings, versions, hashes) goes to -Evidence. Exit 0 on pass.

[CmdletBinding()]
param(
  [Parameter(Mandatory)][string]$OldInstaller,
  [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{64}$')][string]$OldSha256,
  [Parameter(Mandatory)][string]$NewInstaller,
  [Parameter(Mandatory)][string]$NewVersion,
  [Parameter(Mandatory)][string]$Evidence,
  [int]$LaunchTimeout = 240,
  [int]$InstallTimeout = 600
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
New-Item -ItemType Directory -Force $Evidence | Out-Null
$Log = Join-Path $Evidence 'update.log'
$AppId = 'ai.citrate.core'
$Results = [ordered]@{}
$Facts = [ordered]@{ image = "$env:ImageOS $env:ImageVersion"; os = (Get-CimInstance Win32_OperatingSystem | ForEach-Object { "$($_.Caption) $($_.Version) build $($_.BuildNumber)" }) }

function Say([string]$m) { $line = "[{0:HH:mm:ss}] {1}" -f (Get-Date).ToUniversalTime(), $m; Write-Host $line; Add-Content -Path $Log -Value $line }
function Check([string]$name, [bool]$ok, [string]$detail) {
  $Results[$name] = [ordered]@{ ok = $ok; detail = $detail }
  Say ("{0} {1}: {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $detail)
}
function Find-Uninstall([string]$hive) {
  @(Get-ChildItem "${hive}:\Software\Microsoft\Windows\CurrentVersion\Uninstall" -ErrorAction SilentlyContinue | Where-Object {
      $p = Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue
      $p -and ($p.PSObject.Properties.Name -contains 'DisplayName') -and ($p.DisplayName -like 'Citrate Core*')
    })
}
function Entry {
  $key = @(Find-Uninstall 'HKCU') | Select-Object -First 1
  if (-not $key) { return $null }
  $p = Get-ItemProperty $key.PSPath
  $dir = if ($p.PSObject.Properties.Name -contains 'InstallLocation' -and $p.InstallLocation) { $p.InstallLocation.Trim('"') } else { Split-Path ($p.UninstallString.Trim('"')) -Parent }
  [ordered]@{ dir = $dir; version = $(if ($p.PSObject.Properties.Name -contains 'DisplayVersion') { $p.DisplayVersion } else { $null }) }
}
function Under([string]$root) {
  $rootFull = [IO.Path]::GetFullPath($root).TrimEnd('\') + '\'
  @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($rootFull, [StringComparison]::OrdinalIgnoreCase) })
}
function Inventory([string]$root) {
  if (-not (Test-Path $root)) { return @() }
  @(Get-ChildItem $root -Recurse -File -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName.Substring($root.Length).TrimStart('\') })
}
function Wait-Node([string]$dir, [int]$sec) {
  $deadline = (Get-Date).AddSeconds($sec)
  while ((Get-Date) -lt $deadline) {
    $n = Under $dir | Where-Object { $_.Name -eq 'citrate.exe' } | Select-Object -First 1
    if ($n) { return $n }
    Start-Sleep -Seconds 2
  }
  return $null
}

$InstallDir = $null
try {
  # ── 1. the published old version ─────────────────────────────────────────────────────────────
  $got = (Get-FileHash $OldInstaller -Algorithm SHA256).Hash.ToLower()
  Check 'old installer is the published bytes' ($got -eq $OldSha256.ToLower()) "sha256 $got"
  if ($got -ne $OldSha256.ToLower()) { throw 'old installer digest mismatch' }
  $p = Start-Process -FilePath $OldInstaller -ArgumentList '/S' -PassThru -Wait
  $e = Entry
  Check 'old version installs' ($p.ExitCode -eq 0 -and $e -and (Test-Path (Join-Path $e.dir 'citrate-core.exe'))) "exit $($p.ExitCode); DisplayVersion $(if ($e) { $e.version }); dir $(if ($e) { $e.dir })"
  if (-not $e) { throw 'no install entry' }
  $InstallDir = $e.dir
  $Facts.installDir = $InstallDir
  $Facts.oldVersion = $e.version
  $oldExeSha = (Get-FileHash (Join-Path $InstallDir 'citrate-core.exe') -Algorithm SHA256).Hash.ToLower()
  $Facts.oldAppSha256 = $oldExeSha
  Get-ChildItem $InstallDir -Recurse -File | ForEach-Object { $_.FullName.Substring($InstallDir.Length) } | Out-File (Join-Path $Evidence 'install-dir-old.txt') -Encoding utf8

  # The quit at the end goes through WM_CLOSE: keep-running-in-tray off for this throwaway user.
  $notifyDir = Join-Path $env:LOCALAPPDATA "$AppId\notify"
  New-Item -ItemType Directory -Force $notifyDir | Out-Null
  Set-Content -LiteralPath (Join-Path $notifyDir 'tray.json') -Value '{"keepRunning":false}' -NoNewline -Encoding ascii

  # ── 2. the old app running, sidecars up ──────────────────────────────────────────────────────
  $app = Start-Process -FilePath (Join-Path $InstallDir 'citrate-core.exe') -WorkingDirectory $InstallDir -PassThru
  $node = Wait-Node $InstallDir $LaunchTimeout
  Check 'old app runs with its node sidecar' ((-not $app.HasExited) -and [bool]$node) "app pid $($app.Id); citrate.exe $(if ($node) { "pid $($node.ProcessId)" } else { 'not started' })"
  Start-Sleep -Seconds 20
  $running = @(Under $InstallDir | ForEach-Object { "$($_.Name) $($_.ProcessId)" })
  $Facts.runningBeforeUpdate = $running
  $dataRoots = @((Join-Path $env:APPDATA $AppId), (Join-Path $env:LOCALAPPDATA $AppId))
  $before = @{}
  foreach ($r in $dataRoots) { $before[$r] = Inventory $r }
  Say "running before the update: $($running -join ', ')"

  # ── 3. the updater's hand-over ───────────────────────────────────────────────────────────────
  $t0 = Get-Date
  $inst = Start-Process -FilePath $NewInstaller -ArgumentList '/P', '/R', '/UPDATE', '/ARGS' -PassThru
  Stop-Process -Id $app.Id -Force   # std::process::exit(0): no shutdown of the sidecars
  Say "installer pid $($inst.Id) started with /P /R /UPDATE /ARGS; app pid $($app.Id) ended"
  $done = $inst.WaitForExit($InstallTimeout * 1000)
  $Facts.updateSeconds = [int]((Get-Date) - $t0).TotalSeconds
  Check 'installer finishes' ($done -and $inst.ExitCode -eq 0) "exited: $done; code $(if ($done) { $inst.ExitCode }); $($Facts.updateSeconds)s"
  # Evidence only (no check): what runs from the install dir at this point. After a hang it
  # names what was still running, the likely holder of a locked file (0.6.4 rc.1 did not record it);
  # after a pass it may list the app the installer restarted (/R) and its sidecars.
  $Facts.runningAfterInstaller = @(Under $InstallDir | ForEach-Object { "$($_.ExecutablePath.Substring($InstallDir.Length).TrimStart('\')) $($_.ProcessId)" })
  Say "running from the install dir after the installer: $(if ($Facts.runningAfterInstaller) { $Facts.runningAfterInstaller -join ', ' } else { 'none' })"

  # ── 4. the result ────────────────────────────────────────────────────────────────────────────
  $e2 = Entry
  $Facts.newVersion = if ($e2) { $e2.version } else { $null }
  Check 'same per-user install' ($e2 -and $e2.dir -eq $InstallDir -and @(Find-Uninstall 'HKCU').Count -eq 1 -and @(Find-Uninstall 'HKLM').Count -eq 0) "dir $(if ($e2) { $e2.dir }); HKCU entries $(@(Find-Uninstall 'HKCU').Count); HKLM entries $(@(Find-Uninstall 'HKLM').Count)"
  Check 'version is the new one' ($e2 -and $e2.version -eq $NewVersion) "DisplayVersion $($Facts.oldVersion) -> $($Facts.newVersion) (want $NewVersion)"
  $newExeSha = (Get-FileHash (Join-Path $InstallDir 'citrate-core.exe') -Algorithm SHA256).Hash.ToLower()
  $Facts.newAppSha256 = $newExeSha
  Check 'citrate-core.exe replaced' ($newExeSha -ne $oldExeSha) "sha256 $oldExeSha -> $newExeSha"
  $llama = @(Get-ChildItem (Join-Path $InstallDir 'llama') -File -ErrorAction SilentlyContinue | ForEach-Object Name)
  $Facts.llamaDirAfter = $llama
  Check 'new llama runtime in place' (($llama -contains 'llama-server.exe') -and ($llama -contains 'llama-server-haswell.exe')) "llama\: $($llama -join ', ')"
  $stale = @($llama | Where-Object { $_ -like '*.dll' })
  $Facts.staleLlamaDlls = $stale
  Check 'no stale llama DLLs remain' ($stale.Count -eq 0) $(if ($stale.Count -eq 0) { 'none remain in llama\ after the update' } else { "left in llama\ after the update: $($stale -join ', ')" })
  Get-ChildItem $InstallDir -Recurse -File | ForEach-Object { $_.FullName.Substring($InstallDir.Length) } | Out-File (Join-Path $Evidence 'install-dir-new.txt') -Encoding utf8

  $restarted = $null
  $deadline = (Get-Date).AddSeconds(120)
  while ((Get-Date) -lt $deadline -and -not $restarted) {
    $restarted = Under $InstallDir | Where-Object { $_.Name -eq 'citrate-core.exe' -and $_.ProcessId -ne $app.Id } | Select-Object -First 1
    if (-not $restarted) { Start-Sleep -Seconds 2 }
  }
  Check 'installer restarts the app (/R)' ([bool]$restarted) $(if ($restarted) { "citrate-core.exe pid $($restarted.ProcessId) from $($restarted.ExecutablePath)" } else { 'no citrate-core.exe from the install dir within 120s' })
  if ($restarted) {
    $node2 = Wait-Node $InstallDir $LaunchTimeout
    Check 'updated app starts its node sidecar' ([bool]$node2) $(if ($node2) { "citrate.exe pid $($node2.ProcessId)" } else { 'not started' })
  }
  $lost = @()
  foreach ($r in $dataRoots) {
    $after = Inventory $r
    $lost += @($before[$r] | Where-Object { $after -notcontains $_ } | ForEach-Object { "$r\$_" })
  }
  # RocksDB rotates its own LOG/WAL/MANIFEST files; those may legitimately disappear.
  $lostData = @($lost | Where-Object { $_ -notmatch '\\(LOG(\.old\.\d+)?|\d+\.log|MANIFEST-\d+|OPTIONS-\d+|LOCK|CURRENT)$' -and $_ -notmatch '\\EBWebView\\' })
  $Facts.dataFilesBefore = ($before.Values | ForEach-Object { $_.Count } | Measure-Object -Sum).Sum
  $Facts.dataFilesGone = $lostData
  Check 'member data kept' ($lostData.Count -eq 0) "files in the data dirs before: $($Facts.dataFilesBefore); gone after (excluding database log rotation and WebView cache): $(if ($lostData) { ($lostData | Select-Object -First 10) -join ', ' } else { 'none' })"

  # ── 5. quit, uninstall ───────────────────────────────────────────────────────────────────────
  if ($restarted) {
    $rp = Get-Process -Id $restarted.ProcessId -ErrorAction SilentlyContinue
    if ($rp) { [void]$rp.CloseMainWindow(); [void]$rp.WaitForExit(90000) }
  }
  Under $InstallDir | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
  Start-Sleep -Seconds 3
  $un = Join-Path $InstallDir 'uninstall.exe'
  if (Test-Path $un) { Start-Process -FilePath $un -ArgumentList '/S' -Wait | Out-Null }
  Start-Sleep -Seconds 5
  $left = @(Get-ChildItem $InstallDir -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName.Substring($InstallDir.Length) })
  $Facts.leftAfterUninstall = $left
  Say "left in the install dir after uninstall: $(if ($left) { $left -join ', ' } else { 'none' })"
}
catch {
  Check 'harness' $false "stopped early: $($_.Exception.Message) at $($_.InvocationInfo.PositionMessage)"
}
finally {
  if ($InstallDir) { Under $InstallDir | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue } }
}

$failed = @($Results.Keys | Where-Object { -not $Results[$_].ok })
[ordered]@{ passed = ($failed.Count -eq 0); failed = $failed; facts = $Facts; checks = $Results } |
  ConvertTo-Json -Depth 6 | Out-File (Join-Path $Evidence 'update-result.json') -Encoding utf8
if ($env:GITHUB_STEP_SUMMARY) {
  $md = @("### Windows update in place ($($Facts.image); $($Facts.os))", '', '| check | result | detail |', '|---|---|---|')
  foreach ($k in $Results.Keys) { $r = $Results[$k]; $md += "| $k | $(if ($r.ok) { 'pass' } else { '**FAIL**' }) | $(($r.detail -replace '\|', '/') -replace '\r?\n', ' ') |" }
  $md -join "`n" | Out-File $env:GITHUB_STEP_SUMMARY -Append -Encoding utf8
}
exit $(if ($failed.Count -eq 0) { 0 } else { 1 })
