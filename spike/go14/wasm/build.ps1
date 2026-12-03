# Build the GO-14 Wasm stubs on the host (no Docker).
# Output: spike\go14\wasm\out\{wg-passthrough,go14-probe}.wasm (stripped) + hashes.json
# No -C target-cpu=mvp. Features are validated against the pinned V8 in GO-14 S1 [VERIFY-BUILD].
$ErrorActionPreference = "Continue"   # native tools write progress to stderr; failures are caught via $LASTEXITCODE
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
Push-Location $here
try {
    cargo build --release --target wasm32-unknown-unknown
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

    $out = Join-Path $here "out"
    New-Item -ItemType Directory -Force -Path $out | Out-Null
    $names = @{ "wg-passthrough" = "wg_passthrough.wasm"; "go14-probe" = "go14_probe.wasm" }
    $report = [ordered]@{
        built_utc = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
        rustc     = (rustc --version)
        modules   = [ordered]@{}
    }
    foreach ($m in $names.Keys) {
        $raw = Join-Path $here ("target\wasm32-unknown-unknown\release\" + $names[$m])
        if (-not (Test-Path $raw)) { throw "missing $raw" }
        $unstripped = Join-Path $out ($m + ".unstripped.wasm")
        $stripped = Join-Path $out ($m + ".wasm")
        Copy-Item $raw $unstripped -Force
        wasm-tools strip $unstripped -o $stripped
        if ($LASTEXITCODE -ne 0) { throw "wasm-tools strip failed for $m" }
        wasm-tools validate $stripped
        if ($LASTEXITCODE -ne 0) { throw "wasm-tools validate failed for $m" }
        $abi = (wasm-tools print $stripped | Select-String -Pattern "proxy_abi_version_[0-9_]+" -AllMatches |
                ForEach-Object { $_.Matches.Value } | Sort-Object -Unique)
        $report.modules[$m] = [ordered]@{
            unstripped_sha256 = (Get-FileHash $unstripped -Algorithm SHA256).Hash.ToLower()
            stripped_sha256   = (Get-FileHash $stripped -Algorithm SHA256).Hash.ToLower()
            unstripped_bytes  = (Get-Item $unstripped).Length
            stripped_bytes    = (Get-Item $stripped).Length
            abi_exports       = @($abi)
        }
    }
    $report | ConvertTo-Json -Depth 5 | Set-Content -Path (Join-Path $out "hashes.json") -Encoding utf8
    Get-Content (Join-Path $out "hashes.json")
}
finally {
    Pop-Location
}
