# Build, strip and gate the Proxy-Wasm interpreters (task 11; design Â§7.7, Â§6.2).
#
#   .\scripts\build-wasm.ps1                 # build both modules, run the gates, write artifacts
#   .\scripts\build-wasm.ps1 -Reproducible   # also rebuild from scratch and compare the unstripped hash
#   .\scripts\build-wasm.ps1 -EnforcePanicGate   # exit non-zero if panic-related functions are linked
#
# Output: target\wasm-artifacts\<module>.wasm (stripped), <module>.unstripped.wasm, <module>.provenance.json,
#         <module>.interpreter-cert-request.json (a request for the verifier, NOT a certificate).
# The pipeline builds into target\wasm-pipeline so its flags never mix with a plain `cargo build`.
param(
    [switch]$Reproducible,
    [switch]$EnforcePanicGate,
    [string]$OutDir = "target\wasm-artifacts"
)
$ErrorActionPreference = "Continue"
$root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
Push-Location $root
$failed = $false

# --- gates configuration -------------------------------------------------------------------------------
# Import allowlist per module (design Â§5.6). proxy_send_local_response and proxy_continue_stream are never allowed.
$normalizeImports = @(
    "proxy_add_header_map_value", "proxy_define_metric", "proxy_get_buffer_bytes", "proxy_get_current_time_nanoseconds",
    "proxy_get_header_map_pairs", "proxy_get_header_map_value", "proxy_increment_metric", "proxy_log",
    "proxy_replace_header_map_value", "proxy_set_buffer_bytes"
)
$passthroughImports = @("proxy_define_metric", "proxy_increment_metric", "proxy_log")
# wg-block: no body write, no header edits, plus the local reply (the only module allowed to import it).
$blockImports = @(
    "proxy_define_metric", "proxy_get_buffer_bytes", "proxy_get_current_time_nanoseconds", "proxy_get_header_map_pairs",
    "proxy_get_header_map_value", "proxy_increment_metric", "proxy_log", "proxy_send_local_response"
)
$requiredExports = @(
    "memory", "_start", "proxy_abi_version_0_2_1", "proxy_on_memory_allocate", "proxy_on_context_create", "proxy_on_vm_start",
    "proxy_on_configure", "proxy_on_request_headers", "proxy_on_request_body", "proxy_on_request_trailers",
    "proxy_on_response_headers", "proxy_on_log", "proxy_on_done", "proxy_on_delete"
)
$forbiddenImports = @("proxy_send_local_response", "proxy_continue_stream", "proxy_http_call", "proxy_set_shared_data")
$blockForbiddenImports = @("proxy_continue_stream", "proxy_http_call", "proxy_set_shared_data", "proxy_set_buffer_bytes", "proxy_replace_header_map_value", "proxy_add_header_map_value", "proxy_remove_header_map_value")
# Features assumed for the pinned V8 [VERIFY-BUILD]: Wasm 2.0 (bulk memory, reference types, sign extension, saturating
# float-to-int, multi-value, mutable globals, SIMD). Not -C target-cpu=mvp.
$validateFeatures = "wasm2"
# stack overflow must trap, and memory is capped at 256 pages (16 MiB) [VERIFY-BUILD].
$rustFlags = "-C link-arg=--stack-first -C link-arg=--max-memory=16777216"
$panicPattern = "panicking|unwrap_failed|expect_failed|handle_alloc_error|capacity_overflow|slice_index|slice_end_index|slice_start_index|rust_begin_unwind|rust_panic"

$modules = @(
    @{ Name = "wg-normalize";   Crate = "wg-normalize";   File = "wg_normalize.wasm";   Imports = $normalizeImports },
    @{ Name = "wg-passthrough"; Crate = "wg-passthrough"; File = "wg_passthrough.wasm"; Imports = $passthroughImports },
    @{ Name = "wg-block";       Crate = "wg-block";       File = "wg_block.wasm";       Imports = $blockImports; Forbidden = $blockForbiddenImports }
)

function Get-Sha256([string]$path) { (Get-FileHash -Algorithm SHA256 -Path $path).Hash.ToLower() }
function Get-Sha256OfText([string]$text) {
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($text)
    $sha = [System.Security.Cryptography.SHA256]::Create()
    -join ($sha.ComputeHash($bytes) | ForEach-Object { $_.ToString("x2") })
}

function Invoke-Build([string[]]$crates) {
    $env:RUSTFLAGS = $rustFlags
    $cargoArgs = @("build") + ($crates | ForEach-Object { @("-p", $_) }) + @("--target", "wasm32-unknown-unknown", "--release", "--target-dir", "target\wasm-pipeline")
    & cargo @cargoArgs
    $rc = $LASTEXITCODE
    Remove-Item Env:\RUSTFLAGS -ErrorAction SilentlyContinue
    return $rc
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

Write-Host "== build (RUSTFLAGS: $rustFlags)"
if ((Invoke-Build ($modules | ForEach-Object { $_.Crate })) -ne 0) { Write-Host "BUILD FAILED"; Pop-Location; exit 1 }

$commit = (& git rev-parse HEAD 2>$null)
if ($LASTEXITCODE -ne 0) { $commit = $null }
$dirty = $null
if ($commit) { $dirty = [bool](& git status --porcelain 2>$null) }
$lockSha = if (Test-Path Cargo.lock) { Get-Sha256 "Cargo.lock" } else { $null }
$rustc = (& rustc --version)
$wasmTools = (& wasm-tools --version)

foreach ($m in $modules) {
    Write-Host "== $($m.Name)"
    $built = "target\wasm-pipeline\wasm32-unknown-unknown\release\$($m.File)"
    $unstripped = Join-Path $OutDir "$($m.Name).unstripped.wasm"
    $stripped = Join-Path $OutDir "$($m.Name).wasm"
    Copy-Item $built $unstripped -Force
    & wasm-tools strip $unstripped -o $stripped
    if ($LASTEXITCODE -ne 0) { Write-Host "  FAIL strip"; $failed = $true; continue }

    foreach ($f in @($unstripped, $stripped)) {
        & wasm-tools validate --features $validateFeatures $f
        if ($LASTEXITCODE -ne 0) { Write-Host "  FAIL validate ($validateFeatures): $f"; $failed = $true }
    }

    $text = (& wasm-tools print $stripped) -join "`n"
    $imports = @([regex]::Matches($text, '\(import "env" "(proxy_[a-z0-9_]+)"') | ForEach-Object { $_.Groups[1].Value } | Sort-Object -Unique)
    $otherImports = @([regex]::Matches($text, '\(import "([^"]+)" "([^"]+)"') | Where-Object { $_.Groups[1].Value -ne "env" -or $_.Groups[2].Value -notlike "proxy_*" })
    $exports = @([regex]::Matches($text, '\(export "([^"]+)"') | ForEach-Object { $_.Groups[1].Value })

    # import gate: exactly the allowlist
    $missing = @($m.Imports | Where-Object { $imports -notcontains $_ })
    $extra = @($imports | Where-Object { $m.Imports -notcontains $_ })
    $forbiddenForModule = if ($m.Forbidden) { $m.Forbidden } else { $forbiddenImports }
    $forbidden = @($imports | Where-Object { $forbiddenForModule -contains $_ })
    if ($missing.Count -or $extra.Count -or $forbidden.Count -or $otherImports.Count) {
        Write-Host "  FAIL import gate: missing=[$($missing -join ',')] extra=[$($extra -join ',')] forbidden=[$($forbidden -join ',')] non-proxy=$($otherImports.Count)"
        $failed = $true
    } else {
        Write-Host "  PASS import gate: $($imports.Count) imports equal the allowlist"
    }
    $noExport = @($requiredExports | Where-Object { $exports -notcontains $_ })
    if ($noExport.Count) { Write-Host "  FAIL exports missing: $($noExport -join ',')"; $failed = $true } else { Write-Host "  PASS exports: lifecycle + allocator + proxy_abi_version_0_2_1" }

    # memory
    $mem = [regex]::Match($text, '\(memory\s*(?:\(;\d+;\)\s*)?(\d+)(?:\s+(\d+))?\)')
    $minPages = [int]$mem.Groups[1].Value
    $maxPages = if ($mem.Groups[2].Success) { [int]$mem.Groups[2].Value } else { $null }
    if ($null -eq $maxPages) { Write-Host "  FAIL memory has no maximum"; $failed = $true } else { Write-Host "  PASS memory: $minPages..$maxPages pages" }

    # panic gate: panic-related functions still linked, from the names kept in the unstripped module
    $names = @((& wasm-tools print $unstripped) | Select-String -Pattern '^\s*\(func \$(\S+)' | ForEach-Object { $_.Matches[0].Groups[1].Value })
    $panics = @($names | Where-Object { $_ -match $panicPattern } | Sort-Object -Unique)
    if ($panics.Count -eq 0) { Write-Host "  PASS panic gate: no panic-related functions linked" }
    else {
        Write-Host "  NOTE panic gate: $($panics.Count) panic-related functions are linked (library code is lint-clean; these come from std/alloc/dependencies):"
        $panics | Select-Object -First 8 | ForEach-Object { Write-Host "       $_" }
        if ($EnforcePanicGate) { $failed = $true }
    }

    $hashUnstripped = Get-Sha256 $unstripped
    $hashStripped = Get-Sha256 $stripped
    $importsSha = Get-Sha256OfText (($imports | Sort-Object) -join "`n")
    Write-Host "  sha256 unstripped $hashUnstripped"
    Write-Host "  sha256 stripped   $hashStripped"

    $provenance = [ordered]@{
        module_name = $m.Name; built_utc = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
        unstripped_sha256 = $hashUnstripped; module_sha256 = $hashStripped
        unstripped_bytes = (Get-Item $unstripped).Length; stripped_bytes = (Get-Item $stripped).Length
        rustc = $rustc; wasm_tools = $wasmTools; rustflags = $rustFlags; validate_features = $validateFeatures
        source_commit = $commit; working_tree_dirty = $dirty; cargo_lock_sha256 = $lockSha
        imports = $imports; imports_sha256 = $importsSha; exports = $exports
        memory_min_pages = $minPages; memory_max_pages = $maxPages
        panic_related_functions = $panics.Count; panic_related_function_names = $panics
        abi_path = "R"
    }
    $provenance | ConvertTo-Json -Depth 5 | Set-Content -Path (Join-Path $OutDir "$($m.Name).provenance.json") -Encoding utf8

    # what the verifier still has to supply: nothing here is claimed as passed
    $notYet = @()
    if (-not $commit) { $notYet += "source_commit: the repository has no commit yet" } elseif ($dirty) { $notYet += "source_commit: the working tree is dirty" }
    $notYet += "toolchain_image_digest: not built inside the pinned container image"
    $notYet += "fuzz_cpu_hours: cargo-fuzz targets exist for the tokenizer only and have not been run"
    $notYet += "fuel_model and v8_timing: not measured (GO-14 / GO-16)"
    $notYet += "properties_passed: the verifier runs I-4, I-15, I-16 against this module hash"
    $notYet += "V8 feature check: validated against '$validateFeatures', not against the pinned V8 [VERIFY-BUILD]"
    if ($panics.Count) { $notYet += "panic gate: $($panics.Count) panic-related functions linked (see provenance)" }
    $request = [ordered]@{
        kind = "interpreter-cert-request"
        payload = [ordered]@{
            module_name = $m.Name; module_sha256 = $hashStripped; unstripped_sha256 = $hashUnstripped
            source_commit = $commit; cargo_lock_sha256 = $lockSha; toolchain_image_digest = $null
            imports_sha256 = $importsSha; imports = $imports; memory_max_pages = $maxPages; abi_path = "R"
            fuzz_cpu_hours = 0; fuel_model = $null; v8_timing = @(); properties_passed = @(); status = "requested"
        }
        not_yet_available = $notYet
    }
    $request | ConvertTo-Json -Depth 6 | Set-Content -Path (Join-Path $OutDir "$($m.Name).interpreter-cert-request.json") -Encoding utf8
}

if ($Reproducible) {
    Write-Host "== reproducibility: clean rebuild, compare unstripped hashes"
    $before = @{}
    foreach ($m in $modules) { $before[$m.Name] = Get-Sha256 "target\wasm-pipeline\wasm32-unknown-unknown\release\$($m.File)" }
    foreach ($m in $modules) { & cargo clean -p $m.Crate --target wasm32-unknown-unknown --release --target-dir target\wasm-pipeline 2>$null }
    if ((Invoke-Build ($modules | ForEach-Object { $_.Crate })) -ne 0) { Write-Host "REBUILD FAILED"; $failed = $true }
    foreach ($m in $modules) {
        $after = Get-Sha256 "target\wasm-pipeline\wasm32-unknown-unknown\release\$($m.File)"
        if ($after -eq $before[$m.Name]) { Write-Host "  PASS $($m.Name): identical ($after)" } else { Write-Host "  FAIL $($m.Name): $($before[$m.Name]) != $after"; $failed = $true }
    }
}

Pop-Location
if ($failed) { Write-Host "RESULT: FAIL"; exit 1 }
Write-Host "RESULT: PASS (artifacts in $OutDir)"
exit 0
