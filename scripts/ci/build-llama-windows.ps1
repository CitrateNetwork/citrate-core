# created: 2026-12-17 | branch: feat/v60-l0-wp31-windows-llama-crt
# author: Larry Klosowski + Claude Opus 5.5 (WIN-FIX lane, 0.6.3)
# status: active
#
# Build one static llama-server.exe for Windows x64 from a llama.cpp checkout (core #1764).
#
# Why static, one file: the 0.6.2 build (BUILD_SHARED_LIBS=ON, GGML_BACKEND_DL=ON, static CRT /MT)
# gave every DLL its own private copy of the C runtime. llama_file (src/llama-mmap.cpp) opens the
# model with ggml_fopen, which runs in ggml-base.dll's CRT, then calls _get_osfhandle(_fileno(fp))
# in llama.dll's CRT, whose descriptor table has never seen that fd. The CRT's invalid-parameter
# handler fast-fails the process with 0xC0000409 on every GGUF load, on every Windows PC.
# A single executable has a single CRT, so the FILE* and its descriptor belong to the same table,
# and the exe still needs no Visual C++ runtime DLL (a member's PC has none).
#
# GGML_BACKEND_DL (run-time CPU variant choice) requires shared libraries, so the CPU level is
# chosen at build time instead, as two tiers the app picks between at run time
# (src-tauri/src/serve.rs llama_cpu_tier):
#   portable  x86-64 baseline (SSE2): runs on any x64 CPU.
#   haswell   SSE4.2 AVX AVX2 BMI2 FMA F16C: Intel Haswell (2013) / AMD Excavator, Zen and newer.
#
# Usage (from a VS developer shell is not required; the script enters one):
#   pwsh scripts/ci/build-llama-windows.ps1 -Src llama.cpp -Tier haswell -Out out\llama -Name llama-server-haswell.exe

param(
  [Parameter(Mandatory)][string]$Src,
  [Parameter(Mandatory)][ValidateSet('portable', 'haswell')][string]$Tier,
  [Parameter(Mandatory)][string]$Out,
  [Parameter(Mandatory)][ValidatePattern('^llama-server[a-z0-9-]*\.exe$')][string]$Name,
  # Appended with this executable's imports (default: llama-imports.txt in -Out).
  [string]$Report = ''
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -property installationPath
& "$vs\Common7\Tools\Launch-VsDevShell.ps1" -Arch amd64 -HostArch amd64 -SkipAutomaticLocation | Out-Null

$src = (Resolve-Path $Src).Path
$bld = Join-Path $src "build-win-$Tier"

# Every x86 instruction-set option is set explicitly, so a changed upstream default cannot move a tier.
$isa = @{
  portable = @{ SSE42 = 'OFF'; AVX = 'OFF'; AVX2 = 'OFF'; BMI2 = 'OFF'; FMA = 'OFF'; F16C = 'OFF' }
  haswell  = @{ SSE42 = 'ON';  AVX = 'ON';  AVX2 = 'ON';  BMI2 = 'ON';  FMA = 'ON';  F16C = 'ON' }
}[$Tier]
$isaArgs = @($isa.GetEnumerator() | Sort-Object Name | ForEach-Object { "-DGGML_$($_.Name)=$($_.Value)" })
$isaArgs += 'AVX_VNNI', 'AVX512', 'AVX512_VBMI', 'AVX512_VNNI', 'AVX512_BF16', 'AMX_TILE', 'AMX_INT8', 'AMX_BF16' |
  ForEach-Object { "-DGGML_$_=OFF" }

# upstream's windows-cpu x64 toolchain (clang, BoringSSL) with the web UI off; the C runtime linked
# statically (/MT) into ONE executable; no run-time backend loading; OpenMP off (it would need
# libomp140.x86_64.dll, and the macOS build has none either).
$cfg = @(cmake -S $src -B $bld -G Ninja `
  "-DCMAKE_BUILD_TYPE=Release" `
  "-DCMAKE_TOOLCHAIN_FILE=$src\cmake\x64-windows-llvm.cmake" `
  "-DCMAKE_POLICY_DEFAULT_CMP0091=NEW" `
  "-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded" `
  "-DBUILD_SHARED_LIBS=OFF" `
  "-DLLAMA_BUILD_SERVER=ON" "-DLLAMA_BUILD_TESTS=OFF" "-DLLAMA_BUILD_EXAMPLES=OFF" `
  "-DLLAMA_BUILD_BORINGSSL=ON" `
  "-DLLAMA_BUILD_WEBUI=OFF" "-DLLAMA_USE_PREBUILT_UI=OFF" `
  "-DGGML_NATIVE=OFF" "-DGGML_BACKEND_DL=OFF" "-DGGML_CPU_ALL_VARIANTS=OFF" `
  "-DGGML_OPENMP=OFF" @isaArgs 2>&1)
$cfg | ForEach-Object { Write-Host $_ }
# scripts/ui-assets.cmake runs at build time and prints "UI: embedded <n> assets".
$bout = @(cmake --build $bld --config Release --target llama-server -j $env:NUMBER_OF_PROCESSORS 2>&1)
$bout | ForEach-Object { Write-Host $_ }
if ($LASTEXITCODE -ne 0) { throw "build failed ($Tier)" }
$ui = ((($cfg + $bout) -join "`n") | Select-String -Pattern 'UI:\s*embedded\s+(\d+)\s+assets' -AllMatches).Matches
if (-not $ui -or @($ui | Where-Object { $_.Groups[1].Value -ne '0' }).Count) { throw 'the build log does not prove "UI: embedded 0 assets"' }

# The configure cache must show the tier's flags and no shared build (fails closed on drift).
$cache = Get-Content (Join-Path $bld 'CMakeCache.txt')
$want = @{ BUILD_SHARED_LIBS = 'OFF'; GGML_BACKEND_DL = 'OFF'; CMAKE_MSVC_RUNTIME_LIBRARY = 'MultiThreaded' }
foreach ($k in $isa.Keys) { $want[$k] = $isa[$k] }
foreach ($kv in $want.GetEnumerator()) {
  $key = if ($kv.Name -match '^(BUILD_|GGML_|CMAKE_)') { $kv.Name } else { "GGML_$($kv.Name)" }
  $line = $cache | Where-Object { $_ -match "^$key(:[A-Z]+)?=" } | Select-Object -First 1
  if (-not $line -or ($line -split '=', 2)[1] -ne $kv.Value) { throw "CMakeCache: $key is '$line', want $($kv.Value)" }
}

$srv = @(Get-ChildItem $bld -Recurse -File -Filter llama-server.exe)
if ($srv.Count -ne 1) { throw "expected one llama-server.exe, found $($srv.Count)" }
New-Item -ItemType Directory -Force $Out | Out-Null
Copy-Item $srv[0].FullName (Join-Path $Out $Name)

# A static build has no companion DLL of its own; any import that is not part of Windows fails.
$dumpbin = Get-ChildItem "$vs\VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe" | Select-Object -First 1
$imp = @(& $dumpbin.FullName /nologo /dependents (Join-Path $Out $Name) | Where-Object { $_ -match '^\s+\S+\.dll\s*$' } | ForEach-Object { $_.Trim() })
$inbox = '^(?i)(kernel32|user32|advapi32|shell32|ws2_32|crypt32|bcrypt|ole32|oleaut32|shlwapi|secur32|ntdll|api-ms-win-core-[a-z0-9-]+)\.dll$'
$bad = @($imp | Where-Object { $_ -notmatch $inbox })
if (-not $Report) { $Report = Join-Path $Out 'llama-imports.txt' }
"${Name}: $($imp -join ', ')" | Add-Content $Report -Encoding utf8
Write-Host "${Name} ($Tier) imports: $($imp -join ', ')"
if ($bad.Count) { throw "$Name imports $($bad -join ', '), which is not part of Windows" }
