# created: 2026-12-17 | branch: feat/v60-l0-wp31-windows-llama-crt
# author: Larry Klosowski + Claude Opus 5.5 (WIN-FIX lane, 0.6.3)
# status: active
#
# Load a real GGUF through a Windows llama-server.exe and serve one request (core #1764, #1766).
#
#   1. The model's sha256 must equal -Sha256 (the fixture is digest-pinned).
#   2. llama-server starts from -Server (the installed package, not PATH or a checkout).
#   3. Process start is not readiness: /health must answer 200 after the model loaded, and the
#      process must not exit first (0xC0000409 during load is the #1764 failure).
#   4. One deterministic request: a completion with nonempty text and >= 1 predicted token, or
#      with -Embedding, a nonempty embedding vector.
#   5. Every non-Windows module loaded in the process lives in -AllowedModuleDir (default: the
#      server's own folder), so the runtime under test is the one that was installed.
# On failure the server log, the exit code and any Application-log crash record for
# llama-server.exe (faulting module, exception code) are printed and written to -LogDir.
#
# Exit 0 on pass, 1 on fail. Writes <LogDir>\llama-load-<Label>.json either way.

param(
  [Parameter(Mandatory)][string]$Server,
  [Parameter(Mandatory)][string]$Model,
  [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{64}$')][string]$Sha256,
  [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9._-]+$')][string]$Label,
  [string]$LogDir = '.',
  [int]$Port = 18089,
  [int]$ReadyTimeoutSec = 300,
  [switch]$Embedding,
  [string]$AllowedModuleDir = ''
)

$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $LogDir | Out-Null
$Server = (Resolve-Path $Server).Path
$Model = (Resolve-Path $Model).Path
if (-not $AllowedModuleDir) { $AllowedModuleDir = Split-Path $Server }
$AllowedModuleDir = (Resolve-Path $AllowedModuleDir).Path.TrimEnd('\') + '\'
$stdout = Join-Path $LogDir "llama-load-$Label.out.log"
$stderr = Join-Path $LogDir "llama-load-$Label.err.log"
$result = [ordered]@{
  label = $Label; server = $Server; serverSha256 = (Get-FileHash $Server -Algorithm SHA256).Hash.ToLower()
  model = $Model; modelSha256 = $null; embedding = [bool]$Embedding
  pass = $false; stage = 'digest'; detail = ''; exitCode = $null; loadSeconds = $null
  promptTokensPerSec = $null; tokensPerSec = $null; modules = @(); foreignModules = @(); output = $null; crashEvents = @()
}

function Finish([bool]$ok, [string]$detail) {
  $result.pass = $ok
  $result.detail = $detail
  if ($script:p -and -not $script:p.HasExited) { Stop-Process -Id $script:p.Id -Force -ErrorAction SilentlyContinue }
  if (-not $ok) {
    # The Windows Error Reporting record names the faulting module and exception code.
    try {
      $since = (Get-Date).AddMinutes(-30)
      $result.crashEvents = @(Get-WinEvent -FilterHashtable @{ LogName = 'Application'; Id = 1000, 1001; StartTime = $since } -ErrorAction SilentlyContinue |
        Where-Object { $_.Message -match 'llama-server' } | Select-Object -First 4 | ForEach-Object { $_.Message })
    } catch { $result.crashEvents = @("event log unreadable: $($_.Exception.Message)") }
    foreach ($f in $stdout, $stderr) {
      if (Test-Path $f) { Write-Host "----- $f (tail)"; Get-Content $f -Tail 60 | ForEach-Object { Write-Host $_ } }
    }
    $result.crashEvents | ForEach-Object { Write-Host "----- crash record`n$_" }
  }
  $result | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $LogDir "llama-load-$Label.json") -Encoding utf8
  $mark = if ($ok) { 'PASS' } else { 'FAIL' }
  Write-Host "llama load [$Label]: $mark - $detail"
  exit $(if ($ok) { 0 } else { 1 })
}

$got = (Get-FileHash $Model -Algorithm SHA256).Hash.ToLower()
$result.modelSha256 = $got
if ($got -ne $Sha256.ToLower()) { Finish $false "model sha256 $got, pinned $Sha256" }

$result.stage = 'start'
$threads = [Math]::Max(1, [Math]::Min(4, [Environment]::ProcessorCount))
$argv = @('-m', "`"$Model`"", '--host', '127.0.0.1', '--port', "$Port", '--ctx-size', '2048',
  '--gpu-layers', '0', '--threads', "$threads", '--no-webui')
if ($Embedding) { $argv += '--embedding' }
$sw = [Diagnostics.Stopwatch]::StartNew()
$p = Start-Process -FilePath $Server -ArgumentList ($argv -join ' ') -WorkingDirectory (Split-Path $Server) `
  -RedirectStandardOutput $stdout -RedirectStandardError $stderr -PassThru -WindowStyle Hidden
try {
  $result.stage = 'ready'
  $ready = $false
  while ($sw.Elapsed.TotalSeconds -lt $ReadyTimeoutSec) {
    if ($p.HasExited) {
      $code = $p.ExitCode
      $result.exitCode = $code
      Finish $false ("llama-server exited during load with {0} (0x{1:X8})" -f $code, ([uint32]([int64]$code -band 0xFFFFFFFF)))
    }
    try {
      $h = Invoke-WebRequest -UseBasicParsing -TimeoutSec 5 "http://127.0.0.1:$Port/health"
      if ($h.StatusCode -eq 200) { $ready = $true; break }
    } catch { }
    Start-Sleep -Milliseconds 500
  }
  if (-not $ready) { Finish $false "no /health 200 within ${ReadyTimeoutSec}s" }
  $result.loadSeconds = [Math]::Round($sw.Elapsed.TotalSeconds, 1)

  $result.stage = 'modules'
  $mods = @((Get-Process -Id $p.Id).Modules | ForEach-Object { $_.FileName })
  $sys = $env:SystemRoot.TrimEnd('\') + '\'
  $result.modules = $mods
  $result.foreignModules = @($mods | Where-Object {
      -not $_.StartsWith($sys, [StringComparison]::OrdinalIgnoreCase) -and
      -not $_.StartsWith($AllowedModuleDir, [StringComparison]::OrdinalIgnoreCase) })
  if ($result.foreignModules.Count) { Finish $false "modules from outside $AllowedModuleDir and Windows: $($result.foreignModules -join ', ')" }

  $result.stage = 'request'
  if ($Embedding) {
    $body = @{ content = 'Citrate Core loads a model on Windows.' } | ConvertTo-Json -Compress
    $r = Invoke-RestMethod -Method Post -TimeoutSec 120 -ContentType 'application/json' -Body $body "http://127.0.0.1:$Port/embedding"
    $vec = @($r)[0].embedding
    while ($vec -and $vec[0] -is [array]) { $vec = $vec[0] }
    $n = @($vec).Count
    $result.output = "embedding dims=$n"
    if ($n -lt 1) { Finish $false 'empty embedding' }
  } else {
    $body = @{ prompt = 'The capital of France is'; n_predict = 16; temperature = 0; seed = 1; cache_prompt = $false } | ConvertTo-Json -Compress
    $r = Invoke-RestMethod -Method Post -TimeoutSec 180 -ContentType 'application/json' -Body $body "http://127.0.0.1:$Port/completion"
    $result.output = $r.content
    if ($r.timings) {
      $result.promptTokensPerSec = [Math]::Round([double]$r.timings.prompt_per_second, 2)
      $result.tokensPerSec = [Math]::Round([double]$r.timings.predicted_per_second, 2)
    }
    if ([string]::IsNullOrWhiteSpace($r.content) -or [int]$r.tokens_predicted -lt 1) {
      Finish $false "empty completion (tokens_predicted=$($r.tokens_predicted))"
    }
  }
  if ($p.HasExited) { $result.exitCode = $p.ExitCode; Finish $false "llama-server exited after the request with $($p.ExitCode)" }
  Finish $true ("ready in {0}s, {1} tok/s, served: {2}" -f $result.loadSeconds, $result.tokensPerSec, ($result.output -replace '\s+', ' ').Trim())
} finally {
  if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
}
