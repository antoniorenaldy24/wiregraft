# Local demo stack in one command (deploy/docker-compose.demo.yml, gate GO-10a).
#
#   .\scripts\demo-up.ps1              # build the Wasm modules and the UI if needed, start the stack, wait for it
#   .\scripts\demo-up.ps1 -Rebuild     # rebuild the Wasm modules and the UI even if artifacts exist
#   .\scripts\demo-up.ps1 -Down        # stop the stack and remove its volumes
#   make demo / make demo-down         # the same through pwsh
#
# Needs Docker (Linux containers), Rust with wasm32-unknown-unknown and wasm-tools (scripts/build-wasm.ps1),
# and Node.js for the UI build. Windows PowerShell 5.1 and PowerShell 7 both work.
param(
    [switch]$Down,
    [switch]$Rebuild,
    [int]$TimeoutSeconds = 600
)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"   # no progress bars; also makes Invoke-WebRequest fast on 5.1
$root = Split-Path -Parent $PSScriptRoot
$compose = Join-Path $root "deploy\docker-compose.demo.yml"
$artifacts = Join-Path $root "target\wasm-artifacts"
$uiUrl = "http://127.0.0.1:8088"

function Invoke-Checked([string]$what, [scriptblock]$cmd) {
    Write-Host "== $what"
    & $cmd
    if ($LASTEXITCODE -ne 0) { throw "$what failed (exit $LASTEXITCODE)" }
}

function Invoke-Compose([string[]]$composeArgs) {
    & docker compose -f $compose @composeArgs
    if ($LASTEXITCODE -ne 0) { throw "docker compose $($composeArgs -join ' ') failed (exit $LASTEXITCODE)" }
}

& docker version --format "{{.Server.Os}}" 2>$null | Out-Null
if ($LASTEXITCODE -ne 0) { throw "Docker is not reachable. Start Docker (Linux containers) first." }

if ($Down) {
    Invoke-Compose @("down", "-v", "--remove-orphans")
    Write-Host "demo stack stopped; volumes removed"
    exit 0
}

# 1. Interpreters: the gated build pipeline (import gate, strip, hashes, provenance).
$modules = @("wg-normalize.wasm", "wg-passthrough.wasm") | ForEach-Object { Join-Path $artifacts $_ }
if ($Rebuild -or ($modules | Where-Object { -not (Test-Path $_) })) {
    $hostExe = (Get-Process -Id $PID).Path   # powershell.exe or pwsh, whichever runs this script
    Invoke-Checked "Wasm interpreters (scripts/build-wasm.ps1)" { & $hostExe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $root "scripts/build-wasm.ps1") }
} else {
    Write-Host "== Wasm interpreters: reusing $artifacts (-Rebuild to rebuild)"
}

# 2. UI bundle (static, same origin as wg-api behind nginx).
$ui = Join-Path $root "ui"
if ($Rebuild -or -not (Test-Path (Join-Path $ui "dist\index.html"))) {
    Push-Location $ui
    try {
        if (-not (Test-Path (Join-Path $ui "node_modules"))) { Invoke-Checked "UI dependencies (npm ci)" { & npm ci } }
        Invoke-Checked "UI bundle (npm run build)" { & npm run build }
    } finally { Pop-Location }
} else {
    Write-Host "== UI bundle: reusing ui\dist (-Rebuild to rebuild)"
}

# 3. The stack, always from stopped: run-init resets the socket directories and must not run under live
#    Envoys, and every start makes new ephemeral keys anyway.
Write-Host "== docker compose down, then up (first run builds the Rust images, a few minutes)"
Invoke-Compose @("down", "--remove-orphans")
Invoke-Compose @("up", "-d", "--build", "--remove-orphans")

# 4. Wait until the UI proxy answers /healthz through wg-api.
$deadline = (Get-Date).AddSeconds($TimeoutSeconds)
$ok = $false
while ((Get-Date) -lt $deadline) {
    try {
        $r = Invoke-WebRequest -UseBasicParsing -Uri "$uiUrl/healthz" -TimeoutSec 3
        if ($r.StatusCode -eq 200 -and "$($r.Content)".Trim() -eq "ok") { $ok = $true; break }
    } catch { }
    Start-Sleep -Seconds 2
}
& docker compose -f $compose ps
Write-Host "== wg-demo-init"
& docker compose -f $compose logs --no-color demo-init
if (-not $ok) { throw "the stack did not become healthy within $TimeoutSeconds s; see: docker compose -f deploy\docker-compose.demo.yml logs" }

Write-Host ""
Write-Host "WireGraft demo stack is up (simulated client drift against our test backend)."
Write-Host "  Operating Room UI   $uiUrl"
Write-Host "  Guarded route       curl -X POST http://127.0.0.1:18080/api/v1/items -H 'content-type: application/json' -d '{""name"":""w"",""limit"":""25""}'"
Write-Host "  Logs                docker compose -f deploy\docker-compose.demo.yml logs -f wg-controller traffic"
Write-Host "  Stop                .\scripts\demo-up.ps1 -Down"
Write-Host "Certificates are demo stand-ins (ephemeral key, native-model checks), not GO-2 evidence: deploy\demo\README.md"
exit 0
