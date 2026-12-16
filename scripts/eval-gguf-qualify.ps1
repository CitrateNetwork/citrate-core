[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$RuntimeDirectory,
    [Parameter(Mandatory = $true)][string]$CorpusManifest,
    [Parameter(Mandatory = $true)][string]$OutputDirectory,
    [Parameter(Mandatory = $true)][string]$ConfigurationName,
    [Parameter(Mandatory = $true)][string]$ExpectedRevision,
    [Parameter(Mandatory = $true)][string]$DumpbinPath,
    [Parameter(Mandatory = $true)][string]$BuildEvidencePath,
    [string]$ExpectedTag = '',
    [int]$Runs = 3,
    [int]$ContextSize = 2048,
    [int]$GpuLayers = 0,
    [int]$Port = 18080,
    [int]$StartupTimeoutSeconds = 180,
    [int]$RequestTimeoutSeconds = 180,
    [int]$HealthPollMilliseconds = 5000
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$script:Utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$script:SchemaVersion = 'citrate.gguf-preflight/v1'
$script:GenerationMarker = 'CITRATE_GGUF_OK'

function Get-FullPath([string]$Path, [string]$Label) {
    if ([string]::IsNullOrWhiteSpace($Path)) { throw "$Label is empty" }
    if (-not [System.IO.Path]::IsPathRooted($Path)) { throw "$Label must be an absolute path: $Path" }
    try {
        $full = [System.IO.Path]::GetFullPath($Path)
        $root = [System.IO.Path]::GetPathRoot($full)
        if ($full.Equals($root, [System.StringComparison]::OrdinalIgnoreCase)) { return $root }
        return $full.TrimEnd([char[]]@('\', '/'))
    } catch {
        throw "$Label is not a usable absolute path: $Path ($($_.Exception.Message))"
    }
}

function Get-FullPathForSafety([string]$Path) {
    if ([string]::IsNullOrWhiteSpace($Path) -or -not [System.IO.Path]::IsPathRooted($Path)) { return $null }
    try {
        $full = [System.IO.Path]::GetFullPath($Path)
        $root = [System.IO.Path]::GetPathRoot($full)
        if ($full.Equals($root, [System.StringComparison]::OrdinalIgnoreCase)) { return $root }
        return $full.TrimEnd([char[]]@('\', '/'))
    } catch {
        Write-Verbose "Could not normalize an input path for preliminary output safety: $Path"
        return $null
    }
}

function Test-PathAtOrBelow([string]$Candidate, [string]$Root) {
    if ($Candidate.Equals($Root, [System.StringComparison]::OrdinalIgnoreCase)) { return $true }
    $prefix = $Root
    if (-not $prefix.EndsWith([System.IO.Path]::DirectorySeparatorChar.ToString()) -and
        -not $prefix.EndsWith([System.IO.Path]::AltDirectorySeparatorChar.ToString())) {
        $prefix += [System.IO.Path]::DirectorySeparatorChar
    }
    return $Candidate.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase)
}

function Assert-NotFileSystemRoot([string]$Path, [string]$Label) {
    $root = [System.IO.Path]::GetPathRoot($Path)
    if ($Path.Equals($root, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "$Label must not be a drive or share root: $Path"
    }
}

function Assert-NoReparseAncestry([string]$Path) {
    $cursor = $Path
    while (-not [string]::IsNullOrEmpty($cursor)) {
        if (Test-Path -LiteralPath $cursor) {
            $item = Get-Item -LiteralPath $cursor -Force
            if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw "OutputDirectory ancestry contains a reparse point: $($item.FullName)"
            }
        }
        $parent = Split-Path -Parent $cursor
        if ([string]::IsNullOrEmpty($parent) -or $parent.Equals($cursor, [System.StringComparison]::OrdinalIgnoreCase)) { break }
        $cursor = $parent
    }
}

function Write-AtomicText([string]$Path, [string]$Text) {
    $parent = Split-Path -Parent $Path
    if (-not (Test-Path -LiteralPath $parent -PathType Container)) { New-Item -ItemType Directory -Path $parent | Out-Null }
    $temporary = Join-Path $parent ('.' + [System.IO.Path]::GetFileName($Path) + '.' + [guid]::NewGuid().ToString('N') + '.tmp')
    $backup = Join-Path $parent ('.' + [System.IO.Path]::GetFileName($Path) + '.' + [guid]::NewGuid().ToString('N') + '.bak')
    try {
        [System.IO.File]::WriteAllText($temporary, $Text, $script:Utf8NoBom)
        if (Test-Path -LiteralPath $Path -PathType Leaf) { [System.IO.File]::Replace($temporary, $Path, $backup) }
        else { [System.IO.File]::Move($temporary, $Path) }
    } finally {
        if (Test-Path -LiteralPath $temporary -PathType Leaf) { Remove-Item -LiteralPath $temporary -Force }
        if (Test-Path -LiteralPath $backup -PathType Leaf) { Remove-Item -LiteralPath $backup -Force }
    }
}

function Write-AtomicJson([string]$Path, $Value) {
    Write-AtomicText $Path ((ConvertTo-Json -InputObject $Value -Depth 16) + "`n")
}

function ConvertTo-WindowsArgument([string]$Value) {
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

function Start-CapturedProcess([string]$FilePath, [string[]]$Arguments, [string]$WorkingDirectory, $EnvironmentVariables = $null) {
    $startInfo = New-Object System.Diagnostics.ProcessStartInfo
    $startInfo.FileName = $FilePath
    $startInfo.Arguments = (($Arguments | ForEach-Object { ConvertTo-WindowsArgument $_ }) -join ' ')
    $startInfo.WorkingDirectory = $WorkingDirectory
    $startInfo.UseShellExecute = $false
    $startInfo.CreateNoWindow = $true
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true
    if ($null -ne $EnvironmentVariables) {
        foreach ($name in $EnvironmentVariables.Keys) { $startInfo.EnvironmentVariables[$name] = [string]$EnvironmentVariables[$name] }
    }
    $process = New-Object System.Diagnostics.Process
    $process.StartInfo = $startInfo
    if (-not $process.Start()) { throw "could not start $FilePath" }
    $null = $process.Handle
    return [pscustomobject]@{ Process = $process; Stdout = $process.StandardOutput.ReadToEndAsync(); Stderr = $process.StandardError.ReadToEndAsync(); StartedAt = (Get-Date).ToUniversalTime() }
}

function Stop-OwnedProcessTree([System.Diagnostics.Process]$Process) {
    $Process.Refresh()
    if ($Process.HasExited) { return }
    $taskkill = Join-Path $env:SystemRoot 'System32\taskkill.exe'
    $startInfo = New-Object System.Diagnostics.ProcessStartInfo
    $startInfo.FileName = $taskkill
    $startInfo.Arguments = "/PID $($Process.Id) /T /F"
    $startInfo.UseShellExecute = $false
    $startInfo.CreateNoWindow = $true
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true
    $killer = [System.Diagnostics.Process]::Start($startInfo)
    $null = $killer.StandardOutput.ReadToEnd()
    $killError = $killer.StandardError.ReadToEnd()
    $killer.WaitForExit()
    $Process.Refresh()
    if (-not $Process.HasExited) {
        try { $Process.Kill() }
        catch { throw "could not terminate owned process $($Process.Id): $($_.Exception.Message); taskkill: $killError" }
    }
    if (-not $Process.WaitForExit(10000)) { throw "owned process $($Process.Id) did not exit after termination" }
}

function Get-ExitFacts([int]$ExitCode) {
    $unsigned = [System.BitConverter]::ToUInt32([System.BitConverter]::GetBytes([int32]$ExitCode), 0)
    return [ordered]@{ signed = $ExitCode; unsignedHex = ('0x{0:X8}' -f $unsigned) }
}

function Test-LoopbackPortFree([int]$CandidatePort) {
    $listener = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback, $CandidatePort)
    try { $listener.Start(); return $true }
    catch { return $false }
    finally { $listener.Stop() }
}

function New-ApiKey {
    $bytes = New-Object byte[] 32
    $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
    try { $rng.GetBytes($bytes) } finally { $rng.Dispose() }
    return (($bytes | ForEach-Object { $_.ToString('x2') }) -join '')
}

function Get-SafeFileName([string]$Value) {
    $invalid = [System.IO.Path]::GetInvalidFileNameChars()
    $builder = New-Object System.Text.StringBuilder
    foreach ($character in $Value.ToCharArray()) {
        if ($invalid -contains $character) { [void]$builder.Append('_') } else { [void]$builder.Append($character) }
    }
    $safe = $builder.ToString().Trim()
    if ($safe -eq '') { return 'model' }
    return $safe
}

function Read-CorpusManifest([string]$ManifestPath) {
    try { $document = Get-Content -LiteralPath $ManifestPath -Raw | ConvertFrom-Json }
    catch { throw "corpus manifest is not valid JSON: $($_.Exception.Message)" }
    if ($null -eq $document -or $document -is [System.Array]) { throw 'corpus manifest must be a JSON object' }
    $topFields = @($document.PSObject.Properties.Name)
    if ($topFields.Count -ne 1 -or $topFields[0] -ne 'models') { throw "corpus manifest must contain exactly the top-level field 'models'" }
    if (-not ($document.models -is [System.Array])) { throw "corpus manifest field 'models' must be an array" }
    if ($document.models.Count -lt 2) { throw "corpus manifest field 'models' must contain at least two models" }
    $seenNames = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::OrdinalIgnoreCase)
    $seenDigests = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
    $seenSources = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::OrdinalIgnoreCase)
    $models = New-Object 'System.Collections.Generic.List[object]'
    $index = 0
    foreach ($entry in $document.models) {
        $index++
        if ($null -eq $entry -or $entry -is [string] -or $entry -is [System.Array]) { throw 'each model entry must be an object' }
        $fields = @($entry.PSObject.Properties.Name)
        $expected = @('name', 'path', 'sha256', 'source', 'sourceRevision')
        if ($fields.Count -ne 5 -or @($expected | Where-Object { $fields -notcontains $_ }).Count -ne 0) { throw 'each model entry must contain exactly name, path, sha256, source, and sourceRevision' }
        if (-not ($entry.name -is [string]) -or [string]::IsNullOrWhiteSpace($entry.name)) { throw 'model name must be a nonempty string' }
        if (-not ($entry.path -is [string]) -or -not [System.IO.Path]::IsPathRooted($entry.path)) { throw "model '$($entry.name)' path must be absolute" }
        if (-not ($entry.sha256 -is [string]) -or $entry.sha256 -cnotmatch '^[0-9a-f]{64}$') { throw "model '$($entry.name)' sha256 must be lowercase 64-hex" }
        $sourceUri = $null
        if (-not ($entry.source -is [string]) -or $entry.source -cne $entry.source.Trim() -or
            -not [System.Uri]::TryCreate($entry.source, [System.UriKind]::Absolute, [ref]$sourceUri) -or
            $sourceUri.Scheme -cne [System.Uri]::UriSchemeHttps) {
            throw "model '$($entry.name)' source must be an absolute HTTPS URI"
        }
        if (-not ($entry.sourceRevision -is [string]) -or [string]::IsNullOrWhiteSpace($entry.sourceRevision) -or $entry.sourceRevision -cne $entry.sourceRevision.Trim()) {
            throw "model '$($entry.name)' sourceRevision must be a nonempty immutable identifier"
        }
        $name = $entry.name.Trim()
        if (-not $seenNames.Add($name)) { throw "duplicate model name: $name" }
        if (-not $seenDigests.Add($entry.sha256)) { throw "duplicate model sha256: $($entry.sha256)" }
        if (-not $seenSources.Add($sourceUri.AbsoluteUri)) { throw "duplicate model source: $($entry.source)" }
        $path = Get-FullPath $entry.path "model '$name' path"
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "model '$name' is missing: $path" }
        $models.Add([pscustomobject]@{ index = $index; name = $name; path = $path; sha256 = $entry.sha256; source = $entry.source; sourceRevision = $entry.sourceRevision })
    }
    return ,$models.ToArray()
}

function Get-ManifestModelDirectoriesForSafety([string]$ManifestPath) {
    $directories = New-Object 'System.Collections.Generic.List[string]'
    try {
        $document = Get-Content -LiteralPath $ManifestPath -Raw | ConvertFrom-Json
        foreach ($entry in @($document.models)) {
            if ($null -ne $entry -and $entry.path -is [string] -and [System.IO.Path]::IsPathRooted($entry.path)) {
                $full = Get-FullPath $entry.path 'model path'
                $directories.Add((Split-Path -Parent $full))
            }
        }
    } catch {
        Write-Verbose 'Could not extract model directories for preliminary output safety; full manifest validation will fail later.'
    }
    return ,$directories.ToArray()
}

function Get-DumpbinMetadata([string]$Path, [string]$EvidenceDirectory) {
    $capture = $null
    try {
        $capture = Start-CapturedProcess $Path @('/?') (Split-Path -Parent $Path)
        if (-not $capture.Process.WaitForExit(60000)) { Stop-OwnedProcessTree $capture.Process; throw 'explicit DumpbinPath version probe timed out' }
        $stdout = $capture.Stdout.Result
        $stderr = $capture.Stderr.Result
        Write-AtomicText (Join-Path $EvidenceDirectory 'dumpbin-version.stdout.log') $stdout
        Write-AtomicText (Join-Path $EvidenceDirectory 'dumpbin-version.stderr.log') $stderr
        if ($capture.Process.ExitCode -ne 0) { throw "explicit DumpbinPath version probe exited $($capture.Process.ExitCode)" }
        return [ordered]@{ path = $Path; sha256 = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant(); version = (($stdout + "`n" + $stderr).Trim()) }
    } finally {
        if ($null -ne $capture) { if (-not $capture.Process.HasExited) { Stop-OwnedProcessTree $capture.Process }; $capture.Process.Dispose() }
    }
}

function Get-DumpbinDependentsReport($Dumpbin, [string]$RuntimeDirectory, [string[]]$Names) {
    $report = New-Object System.Text.StringBuilder
    $violations = New-Object 'System.Collections.Generic.List[object]'
    [void]$report.AppendLine("dumpbin: $($Dumpbin.path)")
    [void]$report.AppendLine("sha256: $($Dumpbin.sha256)")
    foreach ($name in $Names) {
        $path = Join-Path $RuntimeDirectory $name
        $capture = $null
        try {
            $capture = Start-CapturedProcess $Dumpbin.path @('/nologo', '/dependents', $path) (Split-Path -Parent $Dumpbin.path)
            if (-not $capture.Process.WaitForExit(60000)) { Stop-OwnedProcessTree $capture.Process; throw "dumpbin /dependents timed out for $path" }
            $stdout = $capture.Stdout.Result
            $stderr = $capture.Stderr.Result
            [void]$report.AppendLine(); [void]$report.AppendLine("===== $name =====")
            [void]$report.AppendLine("command: $($Dumpbin.path) /nologo /dependents $path")
            [void]$report.AppendLine("exit: $($capture.Process.ExitCode)")
            [void]$report.AppendLine('stdout:'); [void]$report.Append($stdout); if (-not $stdout.EndsWith("`n")) { [void]$report.AppendLine() }
            [void]$report.AppendLine('stderr:'); [void]$report.Append($stderr); if (-not $stderr.EndsWith("`n")) { [void]$report.AppendLine() }
            if ($capture.Process.ExitCode -ne 0) { throw "dumpbin could not inspect runtime PE '$path' (exit $($capture.Process.ExitCode)): $($stderr.Trim())" }
            foreach ($line in ($stdout -split '\r?\n')) {
                $import = $line.Trim()
                if ($import -match '^(vcruntime|msvcp|concrt|vccorlib|libomp)[^\\/]*\.dll$') { $violations.Add([ordered]@{ file = $name; import = $import }) }
            }
        } finally {
            if ($null -ne $capture) { if (-not $capture.Process.HasExited) { Stop-OwnedProcessTree $capture.Process }; $capture.Process.Dispose() }
        }
    }
    return [pscustomobject]@{ text = $report.ToString(); violations = $violations.ToArray() }
}

function Get-BuildEvidence([string]$Path, [string]$Revision, [string]$Tag, [object[]]$RuntimeFiles) {
    try { $document = Get-Content -LiteralPath $Path -Raw | ConvertFrom-Json }
    catch { throw "build evidence is not valid JSON: $($_.Exception.Message)" }
    if ($null -eq $document -or $document -is [System.Array]) { throw 'build evidence must be a JSON object' }
    $fields = @($document.PSObject.Properties.Name)
    $expected = @('revision', 'tag', 'toolchain', 'cmakeFlags', 'builtAtUtc', 'uiMarker', 'runtimeFiles')
    if ($fields.Count -ne 7 -or @($expected | Where-Object { $fields -notcontains $_ }).Count -ne 0) {
        throw 'build evidence must contain exactly revision, tag, toolchain, cmakeFlags, builtAtUtc, uiMarker, and runtimeFiles'
    }
    if (-not ($document.revision -is [string]) -or $document.revision -cne $Revision) { throw "build evidence revision must exactly match ExpectedRevision '$Revision'" }
    if (-not ($document.tag -is [string])) { throw 'build evidence tag must be a string' }
    if ($Tag -ne '' -and $document.tag -cne $Tag) { throw "build evidence tag must exactly match ExpectedTag '$Tag'" }
    if (-not ($document.toolchain -is [string]) -or [string]::IsNullOrWhiteSpace($document.toolchain)) { throw 'build evidence toolchain must be a nonempty string' }
    if (-not ($document.cmakeFlags -is [System.Array]) -or $document.cmakeFlags.Count -lt 1 -or
        @($document.cmakeFlags | Where-Object { -not ($_ -is [string]) -or [string]::IsNullOrWhiteSpace($_) }).Count -ne 0) {
        throw 'build evidence cmakeFlags must be a nonempty array of nonempty strings'
    }
    $builtAt = [System.DateTimeOffset]::MinValue
    if (-not ($document.builtAtUtc -is [string]) -or
        $document.builtAtUtc -cnotmatch '(?:Z|\+00:00)$' -or
        -not [System.DateTimeOffset]::TryParse($document.builtAtUtc, [System.Globalization.CultureInfo]::InvariantCulture, [System.Globalization.DateTimeStyles]::RoundtripKind, [ref]$builtAt) -or
        $builtAt.Offset -ne [System.TimeSpan]::Zero) {
        throw 'build evidence builtAtUtc must be a parseable UTC timestamp'
    }
    if (-not ($document.uiMarker -is [string]) -or $document.uiMarker -cne 'UI: embedded 0 assets') { throw 'build evidence uiMarker must exactly equal "UI: embedded 0 assets"' }
    if (-not ($document.runtimeFiles -is [System.Array])) { throw 'build evidence runtimeFiles must be an array' }
    $evidenceFiles = New-Object 'System.Collections.Generic.Dictionary[string,object]' ([System.StringComparer]::Ordinal)
    foreach ($file in $document.runtimeFiles) {
        if ($null -eq $file -or $file -is [string] -or $file -is [System.Array]) { throw 'each build evidence runtimeFiles entry must be an object' }
        $fileFields = @($file.PSObject.Properties.Name)
        $fileExpected = @('name', 'sha256', 'bytes')
        if ($fileFields.Count -ne 3 -or @($fileExpected | Where-Object { $fileFields -notcontains $_ }).Count -ne 0) { throw 'each build evidence runtimeFiles entry must contain exactly name, sha256, and bytes' }
        if (-not ($file.name -is [string]) -or [string]::IsNullOrWhiteSpace($file.name)) { throw 'build evidence runtime file name must be nonempty' }
        if (-not ($file.sha256 -is [string]) -or $file.sha256 -cnotmatch '^[0-9a-f]{64}$') { throw "build evidence runtime file '$($file.name)' sha256 must be lowercase 64-hex" }
        if (-not ($file.bytes -is [ValueType]) -or [long]$file.bytes -lt 0 -or [double]$file.bytes -ne [long]$file.bytes) { throw "build evidence runtime file '$($file.name)' bytes must be a nonnegative integer" }
        if ($evidenceFiles.ContainsKey($file.name)) { throw "duplicate build evidence runtime file: $($file.name)" }
        $evidenceFiles.Add($file.name, $file)
    }
    if ($evidenceFiles.Count -ne $RuntimeFiles.Count) { throw 'build evidence runtimeFiles set does not exactly match the tested runtime inventory' }
    foreach ($runtimeFile in $RuntimeFiles) {
        if (-not $evidenceFiles.ContainsKey($runtimeFile.name)) { throw "build evidence runtimeFiles is missing '$($runtimeFile.name)'" }
        $evidenceFile = $evidenceFiles[$runtimeFile.name]
        if ($evidenceFile.sha256 -cne $runtimeFile.sha256 -or [long]$evidenceFile.bytes -ne [long]$runtimeFile.bytes) { throw "build evidence runtime file '$($runtimeFile.name)' does not match the tested runtime inventory" }
    }
    return [ordered]@{
        path = $Path
        sha256 = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
        revision = $document.revision
        tag = $document.tag
        toolchain = $document.toolchain
        cmakeFlags = @($document.cmakeFlags)
        builtAtUtc = $document.builtAtUtc
        uiMarker = $document.uiMarker
        runtimeFiles = @($document.runtimeFiles)
    }
}

function Invoke-HealthProbe([string]$Uri, [int]$TimeoutSeconds) {
    try { $response = Invoke-WebRequest -Uri $Uri -Method Get -UseBasicParsing -TimeoutSec $TimeoutSeconds }
    catch { return [ordered]@{ ready = $false; retry = $true; detail = $_.Exception.Message } }
    try { $body = $response.Content | ConvertFrom-Json }
    catch { return [ordered]@{ ready = $false; retry = $false; detail = "malformed health JSON: $($_.Exception.Message)" } }
    if ($null -eq $body -or -not ($body.PSObject.Properties.Name -contains 'status') -or -not ($body.status -is [string])) { return [ordered]@{ ready = $false; retry = $false; detail = 'malformed health response: nonempty string status is required' } }
    if ($body.status -ne 'ok') { return [ordered]@{ ready = $false; retry = $true; detail = "health status '$($body.status)'" } }
    return [ordered]@{ ready = $true; retry = $false; detail = 'HTTP 200 status ok' }
}

function Invoke-Generation([string]$Uri, [string]$ModelName, [string]$ApiKey, [int]$TimeoutSeconds) {
    $request = [ordered]@{ model = $ModelName; messages = @([ordered]@{ role = 'user'; content = "Reply with exactly: $script:GenerationMarker" }); temperature = 0; stream = $false }
    $body = ConvertTo-Json -InputObject $request -Depth 5 -Compress
    try { $response = Invoke-WebRequest -Uri $Uri -Method Post -ContentType 'application/json' -Headers @{ Authorization = "Bearer $ApiKey" } -Body $body -UseBasicParsing -TimeoutSec $TimeoutSeconds }
    catch { return [ordered]@{ ok = $false; detail = $_.Exception.Message; content = $null } }
    try { $json = $response.Content | ConvertFrom-Json }
    catch { return [ordered]@{ ok = $false; detail = "malformed generation JSON: $($_.Exception.Message)"; content = $null } }
    try { $content = $json.choices[0].message.content }
    catch { return [ordered]@{ ok = $false; detail = 'malformed generation response: choices[0].message.content is missing'; content = $null } }
    if (-not ($content -is [string]) -or $content.Trim() -cne $script:GenerationMarker) { return [ordered]@{ ok = $false; detail = "generation content did not exactly match $script:GenerationMarker"; content = $content } }
    return [ordered]@{ ok = $true; detail = "HTTP 200 with exact $script:GenerationMarker"; content = $content }
}

function Save-Summary {
    $terminal = $script:summary.preflight.status -eq 'failed' -or $script:summary.qualification.status -eq 'passed' -or $script:summary.qualification.status -eq 'failed'
    if ($terminal -and $null -eq $script:summary.attempt.completedAtUtc) { $script:summary.attempt.completedAtUtc = (Get-Date).ToUniversalTime().ToString('o') }
    Write-AtomicJson $script:attemptSummaryPath $script:summary
    Write-AtomicJson $script:summaryPath $script:summary
}

$exitCode = 1
$script:summaryInitialized = $false
$script:summary = $null
$script:summaryPath = $null
$script:attemptSummaryPath = $null
$phase = 'output-path'
try {
    $output = Get-FullPath $OutputDirectory 'OutputDirectory'
    $repoRoot = Get-FullPath (Split-Path -Parent $PSScriptRoot) 'repository root'
    Assert-NotFileSystemRoot $output 'OutputDirectory'
    if (Test-Path -LiteralPath $output -PathType Leaf) { throw "OutputDirectory is a file: $output" }
    if (Test-PathAtOrBelow $output $repoRoot) { throw "refusing OutputDirectory at or below repository worktree: $output" }
    $runtimeForSafety = Get-FullPathForSafety $RuntimeDirectory
    if ($null -ne $runtimeForSafety -and (Test-PathAtOrBelow $output $runtimeForSafety)) { throw "refusing OutputDirectory at or below runtime directory: $output" }
    $manifestForSafety = Get-FullPathForSafety $CorpusManifest
    $dumpbinForSafety = Get-FullPathForSafety $DumpbinPath
    $buildEvidenceForSafety = Get-FullPathForSafety $BuildEvidencePath
    foreach ($inputFile in @($manifestForSafety, $dumpbinForSafety, $buildEvidenceForSafety)) {
        if ($null -ne $inputFile -and $output.Equals($inputFile, [System.StringComparison]::OrdinalIgnoreCase)) { throw "refusing OutputDirectory equal to an input file path: $output" }
    }
    if ($null -ne $manifestForSafety) {
        foreach ($directory in (Get-ManifestModelDirectoriesForSafety $manifestForSafety)) {
            if (Test-PathAtOrBelow $output $directory) { throw "refusing OutputDirectory at or below a model directory: $output" }
        }
    }
    Assert-NoReparseAncestry $output
    if (-not (Test-Path -LiteralPath $output -PathType Container)) { New-Item -ItemType Directory -Path $output | Out-Null }
    Assert-NoReparseAncestry $output
    $attemptsDirectory = Join-Path $output 'attempts'
    if (-not (Test-Path -LiteralPath $attemptsDirectory -PathType Container)) { New-Item -ItemType Directory -Path $attemptsDirectory | Out-Null }
    Assert-NoReparseAncestry $attemptsDirectory
    $attemptId = [guid]::NewGuid().ToString('N')
    $attemptDirectory = Join-Path $attemptsDirectory $attemptId
    New-Item -ItemType Directory -Path $attemptDirectory | Out-Null
    Assert-NoReparseAncestry $attemptDirectory
    $script:summaryPath = Join-Path $output 'summary.json'
    $script:attemptSummaryPath = Join-Path $attemptDirectory 'summary.json'
    $script:summary = [ordered]@{
        schemaVersion = $script:SchemaVersion
        attempt = [ordered]@{ id = $attemptId; directory = $attemptDirectory; startedAtUtc = (Get-Date).ToUniversalTime().ToString('o'); completedAtUtc = $null }
        preflight = [ordered]@{ status = 'running'; phase = 'initializing'; error = $null }
        qualification = [ordered]@{ status = 'not-run'; totalRuns = 0; passedRuns = 0; failedRuns = 0 }
        passed = $false
        failureClass = $null
        configuration = $ConfigurationName
        expectedRevision = $ExpectedRevision
        expectedTag = $(if ($ExpectedTag -eq '') { $null } else { $ExpectedTag })
        runtimeDirectory = $RuntimeDirectory
        corpusManifest = $CorpusManifest
        runtimeHashes = @()
        runtimeInspection = $null
        buildEvidence = $null
        runs = @()
    }
    $script:summaryInitialized = $true
    Save-Summary

    $phase = 'argument-validation'
    if ($Runs -lt 1) { throw 'Runs must be at least 1' }
    if ($ContextSize -lt 1) { throw 'ContextSize must be at least 1' }
    if ($GpuLayers -ne 0) { throw 'GpuLayers must be 0 for the CPU qualification lane' }
    if ($Port -lt 1 -or $Port -gt 65535) { throw 'Port must be between 1 and 65535' }
    if ($StartupTimeoutSeconds -lt 1 -or $RequestTimeoutSeconds -lt 1 -or $HealthPollMilliseconds -lt 1) { throw 'timeouts and polling interval must be positive' }
    if ([string]::IsNullOrWhiteSpace($ConfigurationName)) { throw 'ConfigurationName must not be empty' }
    if ($ExpectedRevision -cnotmatch '^[0-9a-f]{40}$') { throw 'ExpectedRevision must be a full lowercase 40-hex revision' }

    $phase = 'input-validation'
    $runtime = Get-FullPath $RuntimeDirectory 'RuntimeDirectory'
    $manifestPath = Get-FullPath $CorpusManifest 'CorpusManifest'
    $dumpbinFile = Get-FullPath $DumpbinPath 'DumpbinPath'
    $buildEvidenceFile = Get-FullPath $BuildEvidencePath 'BuildEvidencePath'
    $script:summary.runtimeDirectory = $runtime
    $script:summary.corpusManifest = $manifestPath
    if (-not (Test-Path -LiteralPath $runtime -PathType Container)) { throw "runtime directory is missing: $runtime" }
    if (-not (Test-Path -LiteralPath $manifestPath -PathType Leaf)) { throw "corpus manifest is missing: $manifestPath" }
    if (-not (Test-Path -LiteralPath $dumpbinFile -PathType Leaf)) { throw "DumpbinPath is missing or not a regular file: $dumpbinFile" }
    if (-not (Test-Path -LiteralPath $buildEvidenceFile -PathType Leaf)) { throw "BuildEvidencePath is missing or not a regular file: $buildEvidenceFile" }

    $phase = 'manifest'
    $script:summary.preflight.phase = $phase
    $models = Read-CorpusManifest $manifestPath
    foreach ($model in $models) {
        if (Test-PathAtOrBelow $output (Split-Path -Parent $model.path)) { throw "refusing OutputDirectory at or below model '$($model.name)' directory: $output" }
        $actual = (Get-FileHash -LiteralPath $model.path -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actual -cne $model.sha256) { throw "model '$($model.name)' digest mismatch: expected $($model.sha256), got $actual" }
    }

    $phase = 'runtime-inventory'
    $script:summary.preflight.phase = $phase
    $serverFiles = @(Get-ChildItem -LiteralPath $runtime -File | Where-Object { $_.Name.Equals('llama-server.exe', [System.StringComparison]::OrdinalIgnoreCase) })
    if ($serverFiles.Count -ne 1) { throw "runtime directory must contain exactly one top-level llama-server.exe (found $($serverFiles.Count))" }
    $server = $serverFiles[0].FullName
    $binaryFiles = @(Get-ChildItem -LiteralPath $runtime -File | Where-Object { $_.Extension -ieq '.exe' -or $_.Extension -ieq '.dll' })
    $names = [string[]]@($binaryFiles | ForEach-Object { $_.Name })
    [System.Array]::Sort($names, [System.StringComparer]::Ordinal)
    $runtimeHashes = New-Object 'System.Collections.Generic.List[object]'
    foreach ($name in $names) {
        $path = Join-Path $runtime $name
        $runtimeHashes.Add([ordered]@{ name = $name; sha256 = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant(); bytes = (Get-Item -LiteralPath $path).Length })
    }
    $script:summary.runtimeHashes = $runtimeHashes.ToArray()
    Write-AtomicText (Join-Path $attemptDirectory 'SHA256SUMS-runtime.txt') ((@($runtimeHashes | ForEach-Object { "$($_.sha256)  $($_.name)" }) -join "`n") + "`n")

    $phase = 'build-evidence'
    $script:summary.preflight.phase = $phase
    $buildEvidence = Get-BuildEvidence $buildEvidenceFile $ExpectedRevision $ExpectedTag $runtimeHashes.ToArray()
    $script:summary.buildEvidence = $buildEvidence

    $phase = 'dependency-import-policy'
    $script:summary.preflight.phase = $phase
    $dumpbin = Get-DumpbinMetadata $dumpbinFile $attemptDirectory
    $importsPath = Join-Path $attemptDirectory 'llama-imports.txt'
    $imports = Get-DumpbinDependentsReport $dumpbin $runtime $names
    Write-AtomicText $importsPath $imports.text
    $script:summary.runtimeInspection = [ordered]@{ dumpbin = $dumpbin; imports = $importsPath; violations = $imports.violations }
    if ($imports.violations.Count -gt 0) { throw "forbidden runtime import: $($imports.violations[0].file) imports $($imports.violations[0].import)" }

    $phase = 'runtime-version'
    $script:summary.preflight.phase = $phase
    $versionCapture = $null
    try {
        $versionCapture = Start-CapturedProcess $server @('--version') $runtime
        $versionTimeoutMilliseconds = [Math]::Max(30000, $StartupTimeoutSeconds * 1000)
        if (-not $versionCapture.Process.WaitForExit($versionTimeoutMilliseconds)) { Stop-OwnedProcessTree $versionCapture.Process; throw "llama-server.exe --version timed out after $([int]($versionTimeoutMilliseconds / 1000)) seconds" }
        $versionStdout = $versionCapture.Stdout.Result
        $versionStderr = $versionCapture.Stderr.Result
        Write-AtomicText (Join-Path $attemptDirectory 'version.stdout.log') $versionStdout
        Write-AtomicText (Join-Path $attemptDirectory 'version.stderr.log') $versionStderr
        if ($versionCapture.Process.ExitCode -ne 0) { throw "llama-server.exe --version exited $($versionCapture.Process.ExitCode)" }
        $versionText = $versionStdout + "`n" + $versionStderr
        $commitMatch = [System.Text.RegularExpressions.Regex]::Match($versionText, '\bcommit(?:\s*[:=])?\s+([0-9a-f]{7,40})\b', [System.Text.RegularExpressions.RegexOptions]::IgnoreCase)
        if (-not $commitMatch.Success) { throw 'llama-server.exe --version does not report a commit prefix of at least 7 hex characters' }
        $reportedRevision = $commitMatch.Groups[1].Value
        if (-not $ExpectedRevision.StartsWith($reportedRevision, [System.StringComparison]::OrdinalIgnoreCase)) { throw "llama-server.exe --version commit '$reportedRevision' is not a prefix of expected revision '$ExpectedRevision'" }
        $script:summary.runtimeVersion = $versionText.Trim()
    } finally {
        if ($null -ne $versionCapture) { if (-not $versionCapture.Process.HasExited) { Stop-OwnedProcessTree $versionCapture.Process }; $versionCapture.Process.Dispose() }
    }

    $phase = 'launch-preparation'
    $script:summary.preflight.phase = $phase
    if (-not (Test-LoopbackPortFree $Port)) { throw "loopback port $Port is already occupied" }
    $apiKey = New-ApiKey
    $os = Get-CimInstance Win32_OperatingSystem
    $cpu = @(Get-CimInstance Win32_Processor | ForEach-Object { $_.Name.Trim() })
    $environment = [ordered]@{ os = [ordered]@{ caption = $os.Caption; version = $os.Version; build = $os.BuildNumber; architecture = $os.OSArchitecture }; cpu = $cpu; powershell = [ordered]@{ edition = $PSVersionTable.PSEdition; version = $PSVersionTable.PSVersion.ToString(); processArchitecture = $env:PROCESSOR_ARCHITECTURE } }
    $script:summary.preflight.status = 'passed'
    $script:summary.preflight.phase = 'complete'
    Save-Summary

    $phase = 'qualification'
    $script:summary.qualification.status = 'running'
    Save-Summary
    $results = New-Object 'System.Collections.Generic.List[object]'
    foreach ($model in $models) {
        for ($runNumber = 1; $runNumber -le $Runs; $runNumber++) {
            $safeName = Get-SafeFileName $model.name
            $prefix = 'model-{0:D2}-{1}-{2}-run-{3:D2}' -f $model.index, $safeName, $model.sha256, $runNumber
            $stdoutPath = Join-Path $attemptDirectory "$prefix.stdout.log"
            $stderrPath = Join-Path $attemptDirectory "$prefix.stderr.log"
            $evidencePath = Join-Path $attemptDirectory "$prefix.json"
            $arguments = @('-m', $model.path, '--host', '127.0.0.1', '--port', "$Port", '--ctx-size', "$ContextSize", '--jinja', '--reasoning-format', 'deepseek', '--no-webui', '--no-slots')
            $startedAt = (Get-Date).ToUniversalTime()
            $capture = $null
            $health = [ordered]@{ ok = $false; detail = 'not attempted'; attempts = 0 }
            $generation = [ordered]@{ ok = $false; detail = 'not attempted'; content = $null }
            $outcome = 'fail'; $reason = 'run did not complete'; $observedExit = $false; $terminatedByHarness = $false; $exitFacts = $null
            try {
                $capture = Start-CapturedProcess $server $arguments $runtime @{ LLAMA_API_KEY = $apiKey }
                $deadline = (Get-Date).AddSeconds($StartupTimeoutSeconds)
                while ((Get-Date) -lt $deadline) {
                    $capture.Process.Refresh()
                    if ($capture.Process.HasExited) { $observedExit = $true; $exitFacts = Get-ExitFacts $capture.Process.ExitCode; $reason = "server exited before health succeeded ($($exitFacts.unsignedHex))"; break }
                    $health.attempts++
                    $probe = Invoke-HealthProbe "http://127.0.0.1:$Port/health" ([Math]::Min(5, $RequestTimeoutSeconds))
                    $health.detail = $probe.detail
                    if ($probe.ready) { $health.ok = $true; break }
                    if (-not $probe.retry) { $reason = $probe.detail; break }
                    Start-Sleep -Milliseconds $HealthPollMilliseconds
                }
                if (-not $health.ok -and $reason -eq 'run did not complete') { $reason = "startup timeout after $StartupTimeoutSeconds seconds: $($health.detail)" }
                if ($health.ok) {
                    $generation = Invoke-Generation "http://127.0.0.1:$Port/v1/chat/completions" $model.name $apiKey $RequestTimeoutSeconds
                    if (-not $generation.ok) { $reason = $generation.detail }
                    else {
                        $capture.Process.Refresh()
                        if ($capture.Process.HasExited) { $observedExit = $true; $exitFacts = Get-ExitFacts $capture.Process.ExitCode; if ($capture.Process.ExitCode -ne 0) { $reason = "server exited nonzero after generation ($($exitFacts.unsignedHex))" } else { $outcome = 'pass'; $reason = 'health and exact deterministic generation succeeded' } }
                        else { $outcome = 'pass'; $reason = 'health and exact deterministic generation succeeded' }
                    }
                }
            } catch { $reason = "candidate run exception: $($_.Exception.Message)" }
            finally {
                if ($null -ne $capture) {
                    $capture.Process.Refresh()
                    if (-not $capture.Process.HasExited) { $terminatedByHarness = $true; Stop-OwnedProcessTree $capture.Process }
                    $capture.Process.WaitForExit()
                    if ($null -eq $exitFacts) { $exitFacts = Get-ExitFacts $capture.Process.ExitCode }
                    Write-AtomicText $stdoutPath $capture.Stdout.Result
                    Write-AtomicText $stderrPath $capture.Stderr.Result
                } else { Write-AtomicText $stdoutPath ''; Write-AtomicText $stderrPath '' }
            }
            $finishedAt = (Get-Date).ToUniversalTime()
            $evidence = [ordered]@{
                schemaVersion = $script:SchemaVersion; attemptId = $attemptId; configuration = $ConfigurationName; expectedRevision = $ExpectedRevision
                model = [ordered]@{ index = $model.index; name = $model.name; path = $model.path; sha256 = $model.sha256; source = $model.source; sourceRevision = $model.sourceRevision }; run = $runNumber
                command = $server; arguments = $arguments; port = $Port; startedAt = $startedAt.ToString('o'); finishedAt = $finishedAt.ToString('o'); durationMilliseconds = [long]($finishedAt - $startedAt).TotalMilliseconds
                environment = $environment; authentication = [ordered]@{ environmentVariable = 'LLAMA_API_KEY'; authorizationScheme = 'Bearer'; secretPersisted = $false }
                process = [ordered]@{ exitSigned = $(if ($null -eq $exitFacts) { $null } else { $exitFacts.signed }); exitUnsignedHex = $(if ($null -eq $exitFacts) { $null } else { $exitFacts.unsignedHex }); exitObservedBeforeCleanup = $observedExit; terminatedByHarness = $terminatedByHarness }
                health = $health; generation = $generation; outcome = $outcome; failureClass = $(if ($outcome -eq 'pass') { $null } else { 'candidate' }); reason = $reason
                logs = [ordered]@{ stdout = $stdoutPath; stderr = $stderrPath }
            }
            Write-AtomicJson $evidencePath $evidence
            $results.Add($evidence)
            if ($null -ne $capture) { $capture.Process.Dispose() }
        }
    }
    $failed = @($results | Where-Object { $_.outcome -ne 'pass' })
    $script:summary.runs = $results.ToArray()
    $script:summary.qualification.totalRuns = $results.Count
    $script:summary.qualification.passedRuns = $results.Count - $failed.Count
    $script:summary.qualification.failedRuns = $failed.Count
    $script:summary.qualification.status = $(if ($failed.Count -eq 0) { 'passed' } else { 'failed' })
    $script:summary.failureClass = $(if ($failed.Count -eq 0) { $null } else { 'candidate' })
    $script:summary.passed = ($script:summary.preflight.status -eq 'passed' -and $script:summary.qualification.status -eq 'passed')
    Save-Summary
    if ($script:summary.passed) { $exitCode = 0 }
} catch {
    $message = $_.Exception.Message
    if ($script:summaryInitialized) {
        if ($script:summary.preflight.status -eq 'running') {
            $script:summary.preflight.status = 'failed'; $script:summary.preflight.phase = $phase; $script:summary.preflight.error = $message
            $script:summary.qualification.status = 'not-run'; $script:summary.failureClass = 'preflight'
        } else {
            $script:summary.qualification.status = 'failed'; $script:summary.failureClass = 'harness'
        }
        $script:summary.passed = $false
        try { Save-Summary } catch { [Console]::Error.WriteLine("GGUF qualification could not update terminal summary: $($_.Exception.Message)") }
    } else { [Console]::Error.WriteLine('GGUF qualification failed before a safe evidence directory was established; no summary was updated.') }
    [Console]::Error.WriteLine("GGUF qualification failed: $message")
    $exitCode = 1
}

exit $exitCode
