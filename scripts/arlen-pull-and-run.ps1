# Fork-only (arlen): get the latest Machining work and run SolidCraft.
# From C:\Dev\solidcraft:  .\scripts\arlen-pull-and-run.ps1
# If Windows blocks scripts: powershell -ExecutionPolicy Bypass -File .\scripts\arlen-pull-and-run.ps1
Set-Location (Split-Path -Parent $PSScriptRoot)
git pull origin arlen
if ($LASTEXITCODE -ne 0) { Write-Host "git pull failed; nothing was built." -ForegroundColor Red; exit 1 }
git log -1 --oneline
cargo run --release -p solidcraft
