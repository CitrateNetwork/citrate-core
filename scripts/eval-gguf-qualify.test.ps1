[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$harness = Join-Path $here 'eval-gguf-qualify.ps1'
$powershell = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
$testRoot = Join-Path ([System.IO.Path]::GetTempPath()) 'citrate-gguf-qualify-tests'
$base = Join-Path $testRoot 'latest'
$compiler = Join-Path $base 'compiler'
$fakeServer = Join-Path $compiler 'fake-llama-server.exe'
$fakeDumpbin = Join-Path $compiler 'trusted-dumpbin.exe'
$buildEvidence = Join-Path $compiler 'build.json'
$expectedRevision = 'a2878d30df0130dde503a7d9ba30d3d21bd71b9f'
$expectedRevisionPrefix = $expectedRevision.Substring(0, 9)
$failures = New-Object 'System.Collections.Generic.List[string]'
$checks = 0

function Check([bool]$Ok, [string]$What) {
    $script:checks++
    if ($Ok) { Write-Host "ok   - $What" }
    else { Write-Host "FAIL - $What"; $script:failures.Add($What) }
}

function Is-Alive([int]$ProcessId) { return $null -ne (Get-Process -Id $ProcessId -ErrorAction SilentlyContinue) }

function Write-Json([string]$Path, $Value) {
    [System.IO.File]::WriteAllText($Path, ((ConvertTo-Json -InputObject $Value -Depth 8) + "`n"), (New-Object System.Text.UTF8Encoding($false)))
}

function Get-RuntimeFileEvidence([string]$Runtime = '') {
    if ($Runtime -eq '') {
        $serverHash = (Get-FileHash -LiteralPath $script:fakeServer -Algorithm SHA256).Hash.ToLowerInvariant()
        $serverBytes = (Get-Item -LiteralPath $script:fakeServer).Length
        return @(
            [ordered]@{ name = 'helper.dll'; sha256 = $serverHash; bytes = $serverBytes },
            [ordered]@{ name = 'llama-server.exe'; sha256 = $serverHash; bytes = $serverBytes }
        )
    }
    $names = [string[]]@(Get-ChildItem -LiteralPath $Runtime -File | Where-Object { $_.Extension -ieq '.exe' -or $_.Extension -ieq '.dll' } | ForEach-Object { $_.Name })
    [System.Array]::Sort($names, [System.StringComparer]::Ordinal)
    return @($names | ForEach-Object {
        $path = Join-Path $Runtime $_
        [ordered]@{ name = $_; sha256 = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant(); bytes = (Get-Item -LiteralPath $path).Length }
    })
}

function Write-BuildEvidence([string]$Path, [string]$Runtime = '', [hashtable]$Overrides = @{}) {
    $document = [ordered]@{
        revision = $script:expectedRevision
        tag = 'test-tag'
        toolchain = 'MSVC test toolchain 1.0'
        cmakeFlags = @('-DGGML_CUDA=OFF', '-DLLAMA_CURL=OFF')
        builtAtUtc = '2026-12-14T00:00:00Z'
        uiMarker = 'UI: embedded 0 assets'
        runtimeFiles = @(Get-RuntimeFileEvidence $Runtime)
    }
    foreach ($key in $Overrides.Keys) { $document[$key] = $Overrides[$key] }
    Write-Json $Path $document
}

function Get-TestPort {
    $listener = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback, 0)
    try { $listener.Start(); return ([System.Net.IPEndPoint]$listener.LocalEndpoint).Port }
    finally { $listener.Stop() }
}

function Set-FixtureModels($Fixture, [object[]]$Specifications) {
    $entries = New-Object 'System.Collections.Generic.List[object]'
    $number = 0
    foreach ($specification in $Specifications) {
        $number++
        $path = Join-Path $Fixture.Models ("fixture-$number.gguf")
        [System.IO.File]::WriteAllText($path, "$($specification.Mode)|$($Fixture.ChildPid)|$number", [System.Text.Encoding]::ASCII)
        $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
        $entries.Add([ordered]@{
            name = $specification.Name
            path = $path
            sha256 = $hash
            source = "https://models.example.test/fixture-$number.gguf"
            sourceRevision = "sha256:$hash"
        })
    }
    Write-Json $Fixture.Manifest ([ordered]@{ models = $entries.ToArray() })
    $Fixture.Model = $entries[0].path
    $Fixture.Hash = $entries[0].sha256
    $Fixture.ModelEntries = $entries.ToArray()
}

function New-Fixture([string]$Name, [string]$Mode = 'success') {
    $root = Join-Path $base $Name
    $runtime = Join-Path $root 'runtime'
    $models = Join-Path $root 'models'
    foreach ($directory in @($runtime, $models)) { New-Item -ItemType Directory -Path $directory -Force | Out-Null }
    Copy-Item -LiteralPath $fakeServer -Destination (Join-Path $runtime 'llama-server.exe')
    Copy-Item -LiteralPath $fakeServer -Destination (Join-Path $runtime 'helper.dll')
    $fixture = [pscustomobject]@{
        Root = $root; Runtime = $runtime; Models = $models; Manifest = (Join-Path $root 'corpus.json'); Output = (Join-Path $root 'evidence')
        Model = ''; Hash = ''; ModelEntries = @(); LaunchMarker = (Join-Path $root 'launches.txt'); Audit = (Join-Path $root 'audit.txt')
        ChildPid = (Join-Path $root 'owned-child.pid'); DumpbinMarker = (Join-Path $root 'dumpbin-launches.txt')
    }
    Set-FixtureModels $fixture @([pscustomobject]@{ Name = 'fixture-model-a'; Mode = $Mode }, [pscustomobject]@{ Name = 'fixture-model-b'; Mode = $Mode })
    return $fixture
}

function Invoke-Harness($Fixture, [string]$Output = '', [string]$Revision = $script:expectedRevision, [string]$Dumpbin = $script:fakeDumpbin, [string]$BuildLog = $script:buildEvidence, [int]$Runs = 1) {
    if ($Output -eq '') { $Output = $Fixture.Output }
    $arguments = @(
        '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', $harness,
        '-RuntimeDirectory', $Fixture.Runtime, '-CorpusManifest', $Fixture.Manifest, '-OutputDirectory', $Output,
        '-ConfigurationName', 'test-cpu', '-ExpectedRevision', $Revision, '-ExpectedTag', 'test-tag',
        '-DumpbinPath', $Dumpbin, '-BuildEvidencePath', $BuildLog, '-Runs', "$Runs", '-ContextSize', '128', '-GpuLayers', '0',
        '-Port', "$(Get-TestPort)", '-StartupTimeoutSeconds', '2', '-RequestTimeoutSeconds', '2', '-HealthPollMilliseconds', '50'
    )
    $env:GGUF_FAKE_LAUNCH_MARKER = $Fixture.LaunchMarker
    $env:GGUF_FAKE_AUDIT = $Fixture.Audit
    $env:GGUF_FAKE_DUMPBIN_MARKER = $Fixture.DumpbinMarker
    $oldPreference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    $text = (& $powershell @arguments 2>&1 | Out-String)
    $code = $LASTEXITCODE
    $ErrorActionPreference = $oldPreference
    return [pscustomobject]@{ Code = $code; Text = $text; Output = $Output }
}

function ConvertTo-TestArgument([string]$Value) {
    if ($Value.Length -gt 0 -and $Value -notmatch '[\s"]') { return $Value }
    $builder = New-Object System.Text.StringBuilder
    [void]$builder.Append('"')
    $slashes = 0
    foreach ($character in $Value.ToCharArray()) {
        if ($character -eq '\') { $slashes++ }
        elseif ($character -eq '"') {
            [void]$builder.Append(('\' * (($slashes * 2) + 1)))
            [void]$builder.Append('"')
            $slashes = 0
        } else {
            if ($slashes -gt 0) { [void]$builder.Append(('\' * $slashes)); $slashes = 0 }
            [void]$builder.Append($character)
        }
    }
    if ($slashes -gt 0) { [void]$builder.Append(('\' * ($slashes * 2))) }
    [void]$builder.Append('"')
    return $builder.ToString()
}

function Start-HarnessProcess($Fixture) {
    $arguments = @(
        '-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', $harness,
        '-RuntimeDirectory', $Fixture.Runtime, '-CorpusManifest', $Fixture.Manifest, '-OutputDirectory', $Fixture.Output,
        '-ConfigurationName', 'test-cpu', '-ExpectedRevision', $script:expectedRevision, '-ExpectedTag', 'test-tag',
        '-DumpbinPath', $script:fakeDumpbin, '-BuildEvidencePath', $script:buildEvidence, '-Runs', '1', '-ContextSize', '128', '-GpuLayers', '0',
        '-Port', "$(Get-TestPort)", '-StartupTimeoutSeconds', '2', '-RequestTimeoutSeconds', '2', '-HealthPollMilliseconds', '50'
    )
    $env:GGUF_FAKE_LAUNCH_MARKER = $Fixture.LaunchMarker
    $env:GGUF_FAKE_AUDIT = $Fixture.Audit
    $env:GGUF_FAKE_DUMPBIN_MARKER = $Fixture.DumpbinMarker
    $startInfo = New-Object System.Diagnostics.ProcessStartInfo
    $startInfo.FileName = $powershell
    $startInfo.Arguments = (($arguments | ForEach-Object { ConvertTo-TestArgument $_ }) -join ' ')
    $startInfo.UseShellExecute = $false
    $startInfo.CreateNoWindow = $true
    return [System.Diagnostics.Process]::Start($startInfo)
}

function Read-Summary($Fixture) {
    $path = Join-Path $Fixture.Output 'summary.json'
    $deadline = (Get-Date).AddSeconds(2)
    $lastException = $null
    do {
        try {
            return ConvertFrom-Json -InputObject (Get-Content -LiteralPath $path -Raw -ErrorAction Stop)
        } catch {
            $lastException = $_.Exception
            if ((Get-Date) -ge $deadline) { throw $lastException }
            Start-Sleep -Milliseconds 25
        }
    } while ((Get-Date) -lt $deadline)
    throw $lastException
}

function Get-AttemptFiles($Summary, [string]$Filter) { return @(Get-ChildItem -LiteralPath $Summary.attempt.directory -Filter $Filter -File) }

function Remove-Junction([string]$Path) {
    if (Test-Path -LiteralPath $Path) { & $env:ComSpec /d /c "rmdir `"$Path`"" | Out-Null }
}

if (Test-Path -LiteralPath $base) { Remove-Item -LiteralPath $base -Recurse -Force }
New-Item -ItemType Directory -Path $compiler -Force | Out-Null

Add-Type -OutputType ConsoleApplication -OutputAssembly $fakeServer -TypeDefinition @'
using System;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading;

public static class FakeLlamaServer {
    private static string After(string[] args, string name) {
        for (int i = 0; i + 1 < args.Length; i++) if (args[i] == name) return args[i + 1];
        return null;
    }
    private static void Append(string kind, string value) {
        string audit = Environment.GetEnvironmentVariable("GGUF_FAKE_AUDIT");
        if (!String.IsNullOrEmpty(audit)) File.AppendAllText(audit, kind + "|" + value + Environment.NewLine);
    }
    private static void MarkLaunch() {
        string marker = Environment.GetEnvironmentVariable("GGUF_FAKE_LAUNCH_MARKER");
        if (!String.IsNullOrEmpty(marker)) File.AppendAllText(marker, Process.GetCurrentProcess().Id + Environment.NewLine);
    }
    private static void Reply(NetworkStream stream, string body) {
        byte[] content = Encoding.UTF8.GetBytes(body);
        byte[] header = Encoding.ASCII.GetBytes("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: " + content.Length + "\r\nConnection: close\r\n\r\n");
        stream.Write(header, 0, header.Length); stream.Write(content, 0, content.Length); stream.Flush();
    }
    public static int Main(string[] args) {
        MarkLaunch();
        if (args.Length == 1 && args[0] == "--child") { Thread.Sleep(600000); return 0; }
        if (Array.IndexOf(args, "--version") >= 0) {
            string revision = Environment.GetEnvironmentVariable("GGUF_FAKE_VERSION");
            if (String.IsNullOrEmpty(revision)) revision = "a2878d30d";
            Console.WriteLine("llama.cpp test build commit " + revision); return 0;
        }
        Append("ARGS", String.Join("\u001f", args));
        Append("KEY", Environment.GetEnvironmentVariable("LLAMA_API_KEY") ?? "");
        string modelPath = After(args, "-m"); string portText = After(args, "--port");
        if (modelPath == null || portText == null) return 2;
        string[] control = File.ReadAllText(modelPath).Split(new char[] { '|' }, 3);
        string mode = control[0]; string markerPath = control.Length > 1 ? control[1] : "";
        if (mode == "crash") { Environment.FailFast("fixture crash"); return 1; }
        if (mode == "timeout") {
            ProcessStartInfo childInfo = new ProcessStartInfo(Process.GetCurrentProcess().MainModule.FileName, "--child");
            childInfo.UseShellExecute = false; childInfo.CreateNoWindow = true;
            Process child = Process.Start(childInfo); File.WriteAllText(markerPath, child.Id.ToString()); Thread.Sleep(600000); return 0;
        }
        TcpListener listener = new TcpListener(IPAddress.Loopback, Int32.Parse(portText)); listener.Start();
        while (true) {
            using (TcpClient client = listener.AcceptTcpClient())
            using (NetworkStream stream = client.GetStream())
            using (StreamReader reader = new StreamReader(stream, Encoding.ASCII, false, 1024, true)) {
                string request = reader.ReadLine(); if (request == null) continue;
                int contentLength = 0; string authorization = ""; string line;
                while (!String.IsNullOrEmpty(line = reader.ReadLine())) {
                    if (line.StartsWith("Content-Length:", StringComparison.OrdinalIgnoreCase)) Int32.TryParse(line.Substring(15).Trim(), out contentLength);
                    if (line.StartsWith("Authorization:", StringComparison.OrdinalIgnoreCase)) authorization = line.Substring(14).Trim();
                }
                if (contentLength > 0) { char[] body = new char[contentLength]; int read = 0; while (read < body.Length) { int n = reader.Read(body, read, body.Length - read); if (n <= 0) break; read += n; } }
                if (request.StartsWith("GET /health ", StringComparison.Ordinal)) Reply(stream, mode == "malformed-health" ? "not-json" : "{\"status\":\"ok\"}");
                else if (request.StartsWith("POST /v1/chat/completions ", StringComparison.Ordinal)) {
                    Append("AUTH", authorization);
                    if (mode == "malformed-generation") Reply(stream, "{\"choices\":[]}");
                    else if (mode == "wrong-marker") Reply(stream, "{\"choices\":[{\"message\":{\"content\":\"almost\"}}]}");
                    else Reply(stream, "{\"choices\":[{\"message\":{\"content\":\"CITRATE_GGUF_OK\"}}]}");
                } else Reply(stream, "{}");
            }
        }
    }
}
'@

Add-Type -OutputType ConsoleApplication -OutputAssembly $fakeDumpbin -TypeDefinition @'
using System;
using System.Diagnostics;
using System.IO;
public static class FakeDumpbin {
    public static int Main(string[] args) {
        string marker = Environment.GetEnvironmentVariable("GGUF_FAKE_DUMPBIN_MARKER");
        if (!String.IsNullOrEmpty(marker)) File.AppendAllText(marker, Process.GetCurrentProcess().MainModule.FileName + Environment.NewLine);
        if (args.Length == 1 && args[0] == "/?") { Console.WriteLine("Microsoft (R) COFF/PE Dumper Version test-1.0"); return 0; }
        if (!String.IsNullOrEmpty(Environment.GetEnvironmentVariable("GGUF_FAKE_DUMPBIN_FAIL"))) { Console.Error.WriteLine("fixture inspection failure"); return 3; }
        Console.WriteLine("  KERNEL32.dll");
        string import = Environment.GetEnvironmentVariable("GGUF_FAKE_IMPORT");
        if (!String.IsNullOrEmpty(import)) Console.WriteLine("  " + import);
        return 0;
    }
}
'@

Write-BuildEvidence $buildEvidence

$saved = @{}
foreach ($name in @('GGUF_FAKE_VERSION', 'GGUF_FAKE_LAUNCH_MARKER', 'GGUF_FAKE_AUDIT', 'GGUF_FAKE_DUMPBIN_MARKER', 'GGUF_FAKE_DUMPBIN_FAIL', 'GGUF_FAKE_IMPORT', 'LLAMA_API_KEY', 'PATH')) { $saved[$name] = [Environment]::GetEnvironmentVariable($name) }
$preserve = $false
$runningProcess = $null
try {
    $env:GGUF_FAKE_VERSION = $expectedRevisionPrefix.ToUpperInvariant()
    Remove-Item Env:GGUF_FAKE_DUMPBIN_FAIL -ErrorAction SilentlyContinue
    Remove-Item Env:GGUF_FAKE_IMPORT -ErrorAction SilentlyContinue
    Remove-Item Env:LLAMA_API_KEY -ErrorAction SilentlyContinue

    $fixture = New-Fixture 'success'
    $result = Invoke-Harness $fixture
    Check ($result.Code -eq 0) "success exits 0 (got $($result.Code): $($result.Text.Trim()))"
    $summaryPath = Join-Path $fixture.Output 'summary.json'
    Check (Test-Path -LiteralPath $summaryPath -PathType Leaf) 'success writes a root current summary'
    $summary = Read-Summary $fixture
    Check ($summary.schemaVersion -ceq 'citrate.gguf-preflight/v1') 'success records the versioned preflight schema'
    Check ($summary.preflight.status -eq 'passed' -and $summary.qualification.status -eq 'passed' -and $summary.passed) 'success records passed preflight and qualification statuses'
    Check ($summary.qualification.totalRuns -eq 2 -and $summary.qualification.passedRuns -eq 2) 'success qualifies both independently hashed models'
    Check (@($summary.runs | Where-Object { $_.generation.content -cne 'CITRATE_GGUF_OK' }).Count -eq 0) 'success requires the exact generated marker'
    Check ($summary.expectedTag -eq 'test-tag' -and $summary.expectedRevision -ceq $expectedRevision) 'success records expected tag and full revision'
    Check ($summary.runtimeHashes.Count -eq 2 -and $summary.runtimeHashes[0].name -eq 'helper.dll' -and $summary.runtimeHashes[1].name -eq 'llama-server.exe') 'runtime inventory is complete and ordinally sorted'
    Check ($summary.attempt.id -match '^[0-9a-f]{32}$' -and (Test-Path -LiteralPath $summary.attempt.directory -PathType Container)) 'success uses a GUID attempt directory'
    Check (-not [string]::IsNullOrWhiteSpace($summary.attempt.completedAtUtc)) 'terminal success records attempt completion time'
    Check (Test-Path -LiteralPath (Join-Path $summary.attempt.directory 'SHA256SUMS-runtime.txt') -PathType Leaf) 'runtime sums are attempt-scoped'
    $importsPath = $summary.runtimeInspection.imports
    Check (Test-Path -LiteralPath $importsPath -PathType Leaf) 'raw import evidence is attempt-scoped'
    Check ($summary.runtimeInspection.dumpbin.path -ceq $fakeDumpbin -and $summary.runtimeInspection.dumpbin.sha256 -ceq (Get-FileHash $fakeDumpbin -Algorithm SHA256).Hash.ToLowerInvariant()) 'explicit dumpbin path and hash are recorded'
    Check ($summary.runtimeInspection.dumpbin.version -match 'COFF/PE Dumper Version test-1.0') 'explicit dumpbin identifying version output is recorded'
    $imports = Get-Content -LiteralPath $importsPath -Raw
    Check ($imports -match '===== helper\.dll =====' -and $imports.IndexOf('===== helper.dll =====') -lt $imports.IndexOf('===== llama-server.exe =====')) 'imports include every runtime PE in ordinal order'
    Check ($summary.buildEvidence.uiMarker -ceq 'UI: embedded 0 assets' -and $summary.buildEvidence.sha256 -match '^[0-9a-f]{64}$') 'exact UI marker and build-evidence file digest are recorded'
    Check ($summary.buildEvidence.revision -ceq $expectedRevision -and $summary.buildEvidence.tag -ceq 'test-tag' -and $summary.buildEvidence.toolchain -ceq 'MSVC test toolchain 1.0') 'validated build provenance metadata is recorded'
    Check ($summary.buildEvidence.runtimeFiles.Count -eq 2 -and $summary.buildEvidence.runtimeFiles[0].name -ceq 'helper.dll') 'validated build runtime inventory is recorded'
    $runJson = Get-AttemptFiles $summary 'model-*-run-*.json'
    Check ($runJson.Count -eq 2 -and (Get-AttemptFiles $summary 'model-*-run-*.stdout.log').Count -eq 2 -and (Get-AttemptFiles $summary 'model-*-run-*.stderr.log').Count -eq 2) 'success writes unique per-run JSON and logs'
    Check (@($runJson | Where-Object { $_.Name -notmatch '[0-9a-f]{64}-run-01\.json$' }).Count -eq 0) 'evidence filenames contain each full model digest'
    $auditLines = @(Get-Content -LiteralPath $fixture.Audit)
    $argLines = @($auditLines | Where-Object { $_.StartsWith('ARGS|') })
    $expectedArgs = @('-m', $fixture.ModelEntries[0].path, '--host', '127.0.0.1', '--port', [string]$summary.runs[0].port, '--ctx-size', '128', '--jinja', '--reasoning-format', 'deepseek', '--no-webui', '--no-slots')
    $actualArgs = ($argLines[0].Substring(5) -split [char]0x1f)
    Check (@(Compare-Object $expectedArgs $actualArgs -SyncWindow 0).Count -eq 0) 'captured argv exactly matches the production CPU contract'
    $keys = @($auditLines | Where-Object { $_.StartsWith('KEY|') } | ForEach-Object { $_.Substring(4) } | Select-Object -Unique)
    Check ($keys.Count -eq 1 -and $keys[0] -match '^[0-9a-f]{64}$' -and $null -eq $env:LLAMA_API_KEY) 'a child-only random per-attempt LLAMA_API_KEY reaches every run'
    $auth = @($auditLines | Where-Object { $_.StartsWith('AUTH|') } | ForEach-Object { $_.Substring(5) } | Select-Object -Unique)
    Check ($auth.Count -eq 1 -and $auth[0] -ceq "Bearer $($keys[0])") 'generation uses the matching Bearer authorization header'
    Check (@($argLines | Where-Object { $_ -match [regex]::Escape($keys[0]) }).Count -eq 0) 'the API key is absent from argv'
    $persisted = (Get-ChildItem -LiteralPath $fixture.Output -Recurse -File | ForEach-Object { Get-Content -LiteralPath $_.FullName -Raw -ErrorAction SilentlyContinue }) -join "`n"
    Check ($persisted -notmatch [regex]::Escape($keys[0])) 'the API key is absent from all persisted harness evidence'
    Check (@($summary.runs | Where-Object { -not $_.authentication.secretPersisted -and $_.authentication.environmentVariable -eq 'LLAMA_API_KEY' }).Count -eq 2) 'evidence records auth method without persisting the secret'
    Check (@($summary.runs | Where-Object { $_.model.source -notmatch '^https://' -or [string]::IsNullOrWhiteSpace($_.model.sourceRevision) }).Count -eq 0) 'run evidence records source URI and immutable source revision for every model'

    $firstAttempt = $summary.attempt.id
    $firstRunPath = $runJson[0].FullName
    $firstRunHash = (Get-FileHash -LiteralPath $firstRunPath -Algorithm SHA256).Hash
    $result = Invoke-Harness $fixture '' $expectedRevision $fakeDumpbin $buildEvidence 0
    $failedSummary = Read-Summary $fixture
    Check ($result.Code -ne 0 -and $failedSummary.attempt.id -cne $firstAttempt) 'pass then early argument failure replaces the current summary with a fresh attempt ID'
    Check ($failedSummary.preflight.status -eq 'failed' -and $failedSummary.preflight.phase -eq 'argument-validation') 'early argument failure records a terminal preflight failure phase'
    Check (-not $failedSummary.passed -and $failedSummary.qualification.status -eq 'not-run') 'failed preflight invalidates pass and records qualification not-run'
    Check ((Get-FileHash -LiteralPath $firstRunPath -Algorithm SHA256).Hash -ceq $firstRunHash) 'failed rerun leaves prior attempt evidence byte-for-byte intact'
    Check (@(Get-ChildItem -LiteralPath (Join-Path $fixture.Output 'attempts') -Directory).Count -eq 2) 'attempt evidence is append-only across pass then fail'
    $firstAttemptSummary = Get-Content -LiteralPath (Join-Path (Split-Path -Parent $firstRunPath) 'summary.json') -Raw | ConvertFrom-Json
    Check ($firstAttemptSummary.passed -and $firstAttemptSummary.attempt.id -ceq $firstAttempt) 'prior terminal attempt summary remains independently readable'
    Check (-not [string]::IsNullOrWhiteSpace($failedSummary.preflight.error)) 'failed preflight records its terminal error'

    $fixture = New-Fixture 'running-state' 'timeout'
    $runningProcess = Start-HarnessProcess $fixture
    $runningSummary = $null
    $runningDeadline = (Get-Date).AddSeconds(10)
    while ((Get-Date) -lt $runningDeadline -and $null -eq $runningSummary) {
        $runningSummaryPath = Join-Path $fixture.Output 'summary.json'
        if ((Test-Path -LiteralPath $runningSummaryPath -PathType Leaf) -and (Test-Path -LiteralPath $fixture.LaunchMarker -PathType Leaf)) {
            $candidateSummary = Read-Summary $fixture
            if ($candidateSummary.qualification.status -eq 'running') { $runningSummary = $candidateSummary }
        }
        if ($null -eq $runningSummary) { Start-Sleep -Milliseconds 25 }
    }
    Check ($null -ne $runningSummary -and $runningSummary.preflight.status -eq 'passed' -and $runningSummary.qualification.status -eq 'running') 'qualification publishes a deterministic running state before candidate completion'
    Check ($null -ne $runningSummary -and $null -eq $runningSummary.attempt.completedAtUtc) 'running qualification retains a null attempt completion time'
    $runningExited = $runningProcess.WaitForExit(15000)
    Check ($runningExited -and $runningProcess.ExitCode -ne 0) 'running-state observer fixture reaches its terminal candidate failure'
    if (-not $runningExited) { Stop-Process -Id $runningProcess.Id -Force }
    $runningProcess.Dispose()
    $runningProcess = $null

    $fixture = New-Fixture 'malformed-manifest'; [System.IO.File]::WriteAllText($fixture.Manifest, '{ malformed', [System.Text.Encoding]::ASCII); $result = Invoke-Harness $fixture
    Check ($result.Code -ne 0 -and (Read-Summary $fixture).preflight.phase -eq 'manifest') 'malformed manifest fails after publishing a fresh current attempt'

    $fixture = New-Fixture 'missing-server'; Remove-Item -LiteralPath (Join-Path $fixture.Runtime 'llama-server.exe'); $result = Invoke-Harness $fixture
    Check ($result.Code -ne 0 -and $result.Text -match 'exactly one top-level llama-server.exe') 'missing server is rejected'

    $fixture = New-Fixture 'missing-model'; $fixture.ModelEntries[0].path = Join-Path $fixture.Models 'missing.gguf'; Write-Json $fixture.Manifest ([ordered]@{ models = $fixture.ModelEntries }); $result = Invoke-Harness $fixture
    Check ($result.Code -ne 0 -and $result.Text -match 'is missing') 'missing model is rejected'

    $fixture = New-Fixture 'unexpected-field'; $entries = @([ordered]@{ name = $fixture.ModelEntries[0].name; path = $fixture.ModelEntries[0].path; sha256 = $fixture.ModelEntries[0].sha256; source = $fixture.ModelEntries[0].source; sourceRevision = $fixture.ModelEntries[0].sourceRevision; extra = $true }, $fixture.ModelEntries[1]); Write-Json $fixture.Manifest ([ordered]@{ models = $entries }); $result = Invoke-Harness $fixture
    Check ($result.Code -ne 0 -and (Read-Summary $fixture).preflight.error -match 'exactly name, path, sha256, source, and sourceRevision') 'manifest unexpected fields are rejected'

    $fixture = New-Fixture 'missing-field'; Write-Json $fixture.Manifest ([ordered]@{ models = @([ordered]@{ name = 'a'; path = $fixture.Model }, $fixture.ModelEntries[1]) }); $result = Invoke-Harness $fixture
    Check ($result.Code -ne 0 -and (Read-Summary $fixture).preflight.error -match 'exactly name, path, sha256, source, and sourceRevision') 'manifest missing fields are rejected'

    $fixture = New-Fixture 'non-https-source'; $fixture.ModelEntries[0].source = 'http://models.example.test/model.gguf'; Write-Json $fixture.Manifest ([ordered]@{ models = $fixture.ModelEntries }); $result = Invoke-Harness $fixture
    Check ($result.Code -ne 0 -and $result.Text -match 'source must be an absolute HTTPS URI') 'non-HTTPS model source is rejected'

    $fixture = New-Fixture 'relative-source'; $fixture.ModelEntries[0].source = 'models/model.gguf'; Write-Json $fixture.Manifest ([ordered]@{ models = $fixture.ModelEntries }); $result = Invoke-Harness $fixture
    Check ($result.Code -ne 0 -and $result.Text -match 'source must be an absolute HTTPS URI') 'relative model source is rejected'

    $fixture = New-Fixture 'empty-source-revision'; $fixture.ModelEntries[0].sourceRevision = ' '; Write-Json $fixture.Manifest ([ordered]@{ models = $fixture.ModelEntries }); $result = Invoke-Harness $fixture
    Check ($result.Code -ne 0 -and (Read-Summary $fixture).preflight.error -match 'sourceRevision must be a nonempty immutable identifier') 'empty model source revision is rejected'

    $fixture = New-Fixture 'duplicate-names'; $fixture.ModelEntries[1].name = $fixture.ModelEntries[0].name.ToUpperInvariant(); Write-Json $fixture.Manifest ([ordered]@{ models = $fixture.ModelEntries }); $result = Invoke-Harness $fixture
    Check ($result.Code -ne 0 -and $result.Text -match 'duplicate model name') 'duplicate model names are rejected case-insensitively'

    $fixture = New-Fixture 'duplicate-digests'; $fixture.ModelEntries[1].sha256 = $fixture.ModelEntries[0].sha256; Write-Json $fixture.Manifest ([ordered]@{ models = $fixture.ModelEntries }); $result = Invoke-Harness $fixture
    Check ($result.Code -ne 0 -and $result.Text -match 'duplicate model sha256' -and -not (Test-Path -LiteralPath $fixture.LaunchMarker)) 'duplicate model digests are rejected before native execution'

    $fixture = New-Fixture 'duplicate-sources'; $fixture.ModelEntries[1].source = $fixture.ModelEntries[0].source; Write-Json $fixture.Manifest ([ordered]@{ models = $fixture.ModelEntries }); $result = Invoke-Harness $fixture
    Check ($result.Code -ne 0 -and $result.Text -match 'duplicate model source' -and -not (Test-Path -LiteralPath $fixture.LaunchMarker)) 'duplicate model sources are rejected before native execution'

    $fixture = New-Fixture 'one-model'; Write-Json $fixture.Manifest ([ordered]@{ models = @($fixture.ModelEntries[0]) }); $result = Invoke-Harness $fixture
    Check ($result.Code -ne 0 -and $result.Text -match 'at least two models') 'one-model manifests cannot satisfy issue qualification'

    $fixture = New-Fixture 'wrong-digest'; $fixture.ModelEntries[0].sha256 = '0' * 64; Write-Json $fixture.Manifest ([ordered]@{ models = $fixture.ModelEntries }); $result = Invoke-Harness $fixture
    Check ($result.Code -ne 0 -and $result.Text -match 'digest mismatch' -and -not (Test-Path -LiteralPath $fixture.LaunchMarker)) 'wrong model digest is rejected before version or qualification processes'

    $fixture = New-Fixture 'invalid-revision'; $result = Invoke-Harness $fixture '' $expectedRevisionPrefix
    $summary = Read-Summary $fixture
    Check ($result.Code -ne 0 -and $result.Text -match 'full lowercase 40-hex revision' -and $summary.preflight.phase -eq 'argument-validation' -and -not (Test-Path -LiteralPath $fixture.LaunchMarker)) 'short ExpectedRevision is recorded before native execution'

    $fixture = New-Fixture 'missing-runtime'; Remove-Item -LiteralPath $fixture.Runtime -Recurse -Force; $result = Invoke-Harness $fixture; $summary = Read-Summary $fixture
    Check ($result.Code -ne 0 -and $summary.preflight.phase -eq 'input-validation' -and $result.Text -match 'runtime directory is missing') 'missing runtime publishes a fresh failed attempt summary'

    $fixture = New-Fixture 'missing-manifest'; Remove-Item -LiteralPath $fixture.Manifest -Force; $result = Invoke-Harness $fixture; $summary = Read-Summary $fixture
    Check ($result.Code -ne 0 -and $summary.preflight.phase -eq 'input-validation' -and $result.Text -match 'corpus manifest is missing') 'missing manifest publishes a fresh failed attempt summary'

    $fixture = New-Fixture 'missing-build-evidence'; $missingBuildEvidence = Join-Path $fixture.Root 'missing-build.json'; $result = Invoke-Harness $fixture '' $expectedRevision $fakeDumpbin $missingBuildEvidence; $summary = Read-Summary $fixture
    Check ($result.Code -ne 0 -and $summary.preflight.phase -eq 'input-validation' -and $result.Text -match 'BuildEvidencePath is missing') 'missing build evidence publishes a fresh failed attempt summary'

    $fixture = New-Fixture 'dumpbin-failure'; $env:GGUF_FAKE_DUMPBIN_FAIL = '1'; $result = Invoke-Harness $fixture; Remove-Item Env:GGUF_FAKE_DUMPBIN_FAIL
    $summary = Read-Summary $fixture
    Check ($result.Code -ne 0 -and $summary.preflight.phase -eq 'dependency-import-policy' -and $summary.qualification.status -eq 'not-run') 'failed PE inspection is a preflight failure'

    $fixture = New-Fixture 'wrong-version'; $env:GGUF_FAKE_VERSION = 'fffffffffff'; $result = Invoke-Harness $fixture; $env:GGUF_FAKE_VERSION = $expectedRevisionPrefix
    $summary = Read-Summary $fixture
    Check ($result.Code -ne 0 -and $summary.preflight.status -eq 'failed' -and $summary.preflight.phase -eq 'runtime-version') 'wrong runtime revision is a terminal preflight failure'

    $fixture = New-Fixture 'signed-crash' 'crash'; $result = Invoke-Harness $fixture; $summary = Read-Summary $fixture
    Check ($result.Code -ne 0 -and $summary.preflight.status -eq 'passed' -and $summary.qualification.status -eq 'failed' -and $summary.failureClass -eq 'candidate') 'runtime crash is classified as candidate failure after passed preflight'
    Check ($summary.runs[0].process.exitSigned -lt 0) 'runtime crash records a signed Windows exit integer'
    Check ($summary.runs[0].process.exitUnsignedHex -match '^0x[89A-F][0-9A-F]{7}$') 'runtime crash records an uppercase unsigned Windows exception code'
    Check ((Get-AttemptFiles $summary 'model-*-run-*.json').Count -eq 2 -and (Get-AttemptFiles $summary '*.stdout.log').Count -ge 2 -and (Get-AttemptFiles $summary '*.stderr.log').Count -ge 2) 'candidate crash retains per-run JSON, stdout, and stderr'

    $fixture = New-Fixture 'startup-timeout' 'timeout'; $result = Invoke-Harness $fixture; $summary = Read-Summary $fixture
    Check ($result.Code -ne 0 -and $summary.runs[0].reason -match 'startup timeout') 'startup timeout fails with structured candidate evidence'
    $ownedChild = $(if (Test-Path -LiteralPath $fixture.ChildPid) { [int](Get-Content -LiteralPath $fixture.ChildPid -Raw) } else { 0 })
    if ($ownedChild) { Start-Sleep -Milliseconds 300 }
    Check ($ownedChild -gt 0 -and -not (Is-Alive $ownedChild)) 'startup timeout terminates its owned child process tree'

    $fixture = New-Fixture 'malformed-health' 'malformed-health'; $result = Invoke-Harness $fixture; $summary = Read-Summary $fixture
    Check ($result.Code -ne 0 -and $summary.runs[0].reason -match 'malformed health' -and $summary.failureClass -eq 'candidate') 'malformed health response is a candidate failure'

    $fixture = New-Fixture 'malformed-generation' 'malformed-generation'; $result = Invoke-Harness $fixture; $summary = Read-Summary $fixture
    Check ($result.Code -ne 0 -and $summary.runs[0].reason -match 'malformed generation') 'malformed generation response fails qualification'

    $fixture = New-Fixture 'wrong-generated-marker' 'wrong-marker'; $result = Invoke-Harness $fixture; $summary = Read-Summary $fixture
    Check ($result.Code -ne 0 -and $summary.runs[0].reason -match 'did not exactly match CITRATE_GGUF_OK') 'nonempty but incorrect generated content is rejected'

    $fixture = New-Fixture 'output-refusal'
    $forbiddenOutput = Join-Path $fixture.Runtime 'evidence'; $result = Invoke-Harness $fixture $forbiddenOutput $expectedRevision $fakeDumpbin $buildEvidence 0
    Check ($result.Code -ne 0 -and $result.Text -match 'refusing OutputDirectory' -and -not (Test-Path -LiteralPath $forbiddenOutput)) 'unsafe output is refused without creation before an invalid Runs value is recorded'
    $forbiddenOutput = Join-Path $fixture.Models 'evidence'; $result = Invoke-Harness $fixture $forbiddenOutput
    Check ($result.Code -ne 0 -and $result.Text -match 'refusing OutputDirectory' -and -not (Test-Path -LiteralPath $forbiddenOutput)) 'output inside a model directory is refused without creation'
    $forbiddenOutput = Join-Path $here '.gguf-qualification-test-refused'; $result = Invoke-Harness $fixture $forbiddenOutput
    Check ($result.Code -ne 0 -and $result.Text -match 'refusing OutputDirectory' -and -not (Test-Path -LiteralPath $forbiddenOutput)) 'output inside repository worktree is refused without creation'
    $manifestBefore = (Get-FileHash -LiteralPath $fixture.Manifest -Algorithm SHA256).Hash; $result = Invoke-Harness $fixture $fixture.Manifest; $manifestAfter = (Get-FileHash -LiteralPath $fixture.Manifest -Algorithm SHA256).Hash
    Check ($result.Code -ne 0 -and $manifestBefore -eq $manifestAfter) 'output equal to manifest is refused without modifying it'
    $result = Invoke-Harness $fixture 'C:\'
    Check ($result.Code -ne 0 -and $result.Text -match 'drive or share root' -and $result.Text -match 'no summary was updated') 'drive-root output is rejected before evidence writes'
    $rootViaNormalization = Join-Path $fixture.Root '..\..\..\..\..\..\..\..'; $normalized = [System.IO.Path]::GetFullPath($rootViaNormalization)
    $result = Invoke-Harness $fixture $normalized
    Check ($result.Code -ne 0 -and $result.Text -match 'drive or share root') 'a path normalized to a drive root is rejected'

    $fixture = New-Fixture 'prefix-sibling'; $siblingOutput = Join-Path $fixture.Root 'runtime-sibling\evidence'; $result = Invoke-Harness $fixture $siblingOutput
    Check ($result.Code -eq 0) 'prefix sibling runtime-sibling is not misclassified inside runtime'

    $fixture = New-Fixture 'output-junction'; $target = Join-Path $fixture.Root 'junction-target'; $link = Join-Path $fixture.Root 'junction-output'; New-Item -ItemType Directory $target | Out-Null; & $env:ComSpec /d /c "mklink /J `"$link`" `"$target`"" | Out-Null
    $result = Invoke-Harness $fixture $link
    Check ($result.Code -ne 0 -and $result.Text -match 'reparse point' -and -not (Test-Path -LiteralPath (Join-Path $target 'summary.json'))) 'output junction is rejected without writing through it'
    Remove-Junction $link

    $fixture = New-Fixture 'ancestor-junction'; $target = Join-Path $fixture.Root 'ancestor-target'; $link = Join-Path $fixture.Root 'ancestor-link'; New-Item -ItemType Directory $target | Out-Null; & $env:ComSpec /d /c "mklink /J `"$link`" `"$target`"" | Out-Null
    $result = Invoke-Harness $fixture (Join-Path $link 'child\evidence')
    Check ($result.Code -ne 0 -and $result.Text -match 'reparse point' -and -not (Test-Path -LiteralPath (Join-Path $target 'child'))) 'junction in output ancestry is rejected before creation'
    Remove-Junction $link

    $fixture = New-Fixture 'name-collisions'; Set-FixtureModels $fixture @([pscustomobject]@{ Name = 'a:b'; Mode = 'success' }, [pscustomobject]@{ Name = 'a?b'; Mode = 'success' }); $result = Invoke-Harness $fixture '' $expectedRevision $fakeDumpbin $buildEvidence 2; $summary = Read-Summary $fixture
    $collisionFiles = Get-AttemptFiles $summary 'model-*-run-*.json'
    Check ($result.Code -eq 0 -and $collisionFiles.Count -eq 4 -and @($collisionFiles.Name | Select-Object -Unique).Count -eq 4) 'sanitized-name and repeated-run evidence paths remain collision-proof'
    Check (@($collisionFiles.Name | Where-Object { $_ -match '^model-0[12]-a_b-[0-9a-f]{64}-run-0[12]\.json$' }).Count -eq 4) 'collision-proof names include manifest index, digest, and run number'

    $fixture = New-Fixture 'path-hijack'; $hijack = Join-Path $fixture.Root 'hijack'; New-Item -ItemType Directory $hijack | Out-Null; Copy-Item $fakeDumpbin (Join-Path $hijack 'dumpbin.exe'); $env:PATH = "$hijack;$($saved['PATH'])"; $result = Invoke-Harness $fixture; $summary = Read-Summary $fixture
    $dumpbinLaunches = @(Get-Content -LiteralPath $fixture.DumpbinMarker)
    Check ($result.Code -eq 0 -and @($dumpbinLaunches | Where-Object { $_ -like "$hijack*" }).Count -eq 0 -and $summary.runtimeInspection.dumpbin.path -ceq $fakeDumpbin) 'PATH dumpbin hijack is ignored in favor of the explicit absolute tool'
    $missingExplicit = Join-Path $fixture.Root 'missing-dumpbin.exe'; $result = Invoke-Harness $fixture '' $expectedRevision $missingExplicit; $summary = Read-Summary $fixture
    Check ($result.Code -ne 0 -and $result.Text -match 'DumpbinPath is missing' -and $summary.preflight.phase -eq 'input-validation' -and @($dumpbinLaunches | Where-Object { $_ -like "$hijack*" }).Count -eq 0) 'missing explicit dumpbin records failure and fails closed without PATH fallback'
    $env:PATH = $saved['PATH']

    foreach ($family in @('VCRUNTIME140.dll', 'MSVCP140.dll', 'CONCRT140.dll', 'VCCORLIB140.dll', 'libomp140.x86_64.dll')) {
        $fixture = New-Fixture ("import-" + $family.Replace('.', '-')); $env:GGUF_FAKE_IMPORT = $family; $result = Invoke-Harness $fixture; $summary = Read-Summary $fixture
        Check ($result.Code -ne 0 -and $summary.preflight.phase -eq 'dependency-import-policy' -and $summary.runtimeInspection.violations[0].import -ceq $family -and -not (Test-Path -LiteralPath $fixture.LaunchMarker)) "workflow-forbidden import $family fails preflight before llama execution"
    }
    Check ((Test-Path -LiteralPath $summary.runtimeInspection.imports -PathType Leaf) -and (Get-Content -LiteralPath $summary.runtimeInspection.imports -Raw) -match 'libomp140\.x86_64\.dll') 'forbidden-import failure preserves raw dumpbin evidence'
    Remove-Item Env:GGUF_FAKE_IMPORT

    $fixture = New-Fixture 'malformed-build-json'; $log = Join-Path $fixture.Root 'build.json'; [System.IO.File]::WriteAllText($log, '{ malformed', [System.Text.Encoding]::ASCII); $result = Invoke-Harness $fixture '' $expectedRevision $fakeDumpbin $log
    Check ($result.Code -ne 0 -and (Read-Summary $fixture).preflight.phase -eq 'build-evidence' -and $result.Text -match 'not valid JSON') 'malformed build evidence JSON fails preflight'

    $fixture = New-Fixture 'build-extra-field'; $log = Join-Path $fixture.Root 'build.json'; Write-BuildEvidence $log $fixture.Runtime @{ unexpected = $true }; $result = Invoke-Harness $fixture '' $expectedRevision $fakeDumpbin $log
    Check ($result.Code -ne 0 -and $result.Text -match 'must contain exactly revision') 'unexpected build evidence fields are rejected'

    $fixture = New-Fixture 'build-revision-mismatch'; $log = Join-Path $fixture.Root 'build.json'; Write-BuildEvidence $log $fixture.Runtime @{ revision = ('f' * 40) }; $result = Invoke-Harness $fixture '' $expectedRevision $fakeDumpbin $log
    Check ($result.Code -ne 0 -and $result.Text -match 'revision must exactly match') 'build evidence revision mismatch fails preflight'

    $fixture = New-Fixture 'build-tag-mismatch'; $log = Join-Path $fixture.Root 'build.json'; Write-BuildEvidence $log $fixture.Runtime @{ tag = 'wrong-tag' }; $result = Invoke-Harness $fixture '' $expectedRevision $fakeDumpbin $log
    Check ($result.Code -ne 0 -and $result.Text -match 'tag must exactly match') 'build evidence tag mismatch fails preflight'

    $fixture = New-Fixture 'build-empty-toolchain'; $log = Join-Path $fixture.Root 'build.json'; Write-BuildEvidence $log $fixture.Runtime @{ toolchain = ' ' }; $result = Invoke-Harness $fixture '' $expectedRevision $fakeDumpbin $log
    Check ($result.Code -ne 0 -and $result.Text -match 'toolchain must be a nonempty string') 'empty build toolchain fails preflight'

    $fixture = New-Fixture 'build-empty-flags'; $log = Join-Path $fixture.Root 'build.json'; Write-BuildEvidence $log $fixture.Runtime @{ cmakeFlags = @() }; $result = Invoke-Harness $fixture '' $expectedRevision $fakeDumpbin $log
    Check ($result.Code -ne 0 -and $result.Text -match 'cmakeFlags must be a nonempty array') 'empty CMake flags fail preflight'

    $fixture = New-Fixture 'build-nonutc-time'; $log = Join-Path $fixture.Root 'build.json'; Write-BuildEvidence $log $fixture.Runtime @{ builtAtUtc = '2026-12-14T01:00:00+01:00' }; $result = Invoke-Harness $fixture '' $expectedRevision $fakeDumpbin $log
    Check ($result.Code -ne 0 -and $result.Text -match 'parseable UTC timestamp') 'non-UTC build timestamp fails preflight'

    $fixture = New-Fixture 'build-time-without-zone'; $log = Join-Path $fixture.Root 'build.json'; Write-BuildEvidence $log $fixture.Runtime @{ builtAtUtc = '2026-12-14T00:00:00' }; $result = Invoke-Harness $fixture '' $expectedRevision $fakeDumpbin $log
    Check ($result.Code -ne 0 -and $result.Text -match 'parseable UTC timestamp') 'build timestamp without an explicit UTC zone fails preflight'

    $fixture = New-Fixture 'build-ui-marker-mismatch'; $log = Join-Path $fixture.Root 'build.json'; Write-BuildEvidence $log $fixture.Runtime @{ uiMarker = 'UI: embedded 1 assets' }; $result = Invoke-Harness $fixture '' $expectedRevision $fakeDumpbin $log
    Check ($result.Code -ne 0 -and $result.Text -match 'uiMarker must exactly equal') 'nonzero UI marker fails preflight'

    $fixture = New-Fixture 'build-runtime-hash-mismatch'; $log = Join-Path $fixture.Root 'build.json'; $runtimeFiles = @(Get-RuntimeFileEvidence $fixture.Runtime); $runtimeFiles[0].sha256 = '0' * 64; Write-BuildEvidence $log $fixture.Runtime @{ runtimeFiles = $runtimeFiles }; $result = Invoke-Harness $fixture '' $expectedRevision $fakeDumpbin $log
    Check ($result.Code -ne 0 -and (Read-Summary $fixture).preflight.error -match 'does not match the tested runtime inventory') 'build runtime hash mismatch fails preflight'

    $fixture = New-Fixture 'build-runtime-set-mismatch'; $log = Join-Path $fixture.Root 'build.json'; $runtimeFiles = @(Get-RuntimeFileEvidence $fixture.Runtime); Write-BuildEvidence $log $fixture.Runtime @{ runtimeFiles = @($runtimeFiles[0]) }; $result = Invoke-Harness $fixture '' $expectedRevision $fakeDumpbin $log
    Check ($result.Code -ne 0 -and $result.Text -match 'set does not exactly match') 'build runtime file set mismatch fails preflight'
} catch {
    $failures.Add("test script exception: $($_.Exception.Message)")
    Write-Host "FAIL - test script exception: $($_.Exception.ToString())"
} finally {
    if ($null -ne $runningProcess) {
        try {
            if (-not $runningProcess.HasExited) {
                Stop-Process -Id $runningProcess.Id -Force -ErrorAction Stop
                [void]$runningProcess.WaitForExit(5000)
            }
        } catch {
            Write-Host "warning - failed to stop running-state observer process $($runningProcess.Id): $($_.Exception.Message)"
        } finally {
            try {
                $runningProcess.Dispose()
            } catch {
                Write-Host "warning - failed to dispose running-state observer process: $($_.Exception.Message)"
            }
            $runningProcess = $null
        }
    }
    foreach ($name in $saved.Keys) { [Environment]::SetEnvironmentVariable($name, $saved[$name]) }
    $preserve = $failures.Count -gt 0
    if (-not $preserve -and (Test-Path -LiteralPath $base)) { Remove-Item -LiteralPath $base -Recurse -Force }
}

if ($failures.Count -gt 0) {
    Write-Host "$($failures.Count) of $checks checks failed"
    Write-Host "preserved test evidence: $base"
    exit 1
}
Write-Host "all $checks checks passed"
exit 0
