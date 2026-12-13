# Builds a release and (optionally) publishes it so every copy of the app can update itself.
#
#   .\release.ps1 -Notes "What changed"                       # build dist\heist-rust.zip + dist\version.json only
#   .\release.ps1 -Notes "What changed" -Repo you/EggheistV2  # also publish a GitHub release (needs the gh tool, logged in)
#
# The app's feed is https://github.com/<Repo>/releases/latest/download/version.json
# Bump `version` in Cargo.toml first: the app only offers versions newer than its own.
# The zip is the whole app folder (program, maps, marks, collectibles), so every update is a clean reinstall.
param(
    [Parameter(Mandatory = $true)][string]$Notes,
    [string]$Repo = "",
    [switch]$Beta
)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(.+)"').Matches[0].Groups[1].Value
Write-Host "Building $version"
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained;$env:PATH"
cargo test --release
if ($LASTEXITCODE -ne 0) { throw 'Tests failed, nothing released.' }
cargo build --release
if ($LASTEXITCODE -ne 0) { throw 'Build failed.' }
Copy-Item target\release\AniimoChaosEggHeistMaps.exe . -Force

$stage = Join-Path $env:TEMP "heist-release-$version"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory $stage | Out-Null
Copy-Item AniimoChaosEggHeistMaps.exe, maps, marks, collectibles -Destination $stage -Recurse
New-Item -ItemType Directory dist -Force | Out-Null
$zip = Join-Path $PSScriptRoot 'dist\heist-rust.zip'
if (Test-Path $zip) { Remove-Item $zip -Force }
# Program at the root of the zip: older copies of the app expect it there.
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip
Remove-Item $stage -Recurse -Force
$sha = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()

$file = 'heist-rust.zip'
if ($Repo) { $file = "https://github.com/$Repo/releases/download/v$version/heist-rust.zip" }
$feed = [ordered]@{
    version = $version
    notes   = $Notes
    rust    = [ordered]@{ version = $version; beta = [bool]$Beta; file = $file; sha256 = $sha; notes = $Notes }
}
# No byte-order mark: older copies of the app cannot read JSON that starts with one.
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'dist\version.json'), ($feed | ConvertTo-Json -Depth 4), (New-Object Text.UTF8Encoding $false))
Write-Host "dist\heist-rust.zip  $([math]::Round((Get-Item $zip).Length / 1MB, 1)) MB  sha256 $sha"

if ($Repo) {
    if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { throw 'Install the GitHub tool first: winget install GitHub.cli, then run: gh auth login' }
    gh release create "v$version" $zip dist\version.json --repo $Repo --title "v$version" --notes $Notes --latest
    if ($LASTEXITCODE -ne 0) { throw 'Publishing failed.' }
    Write-Host "Published. Apps update from https://github.com/$Repo/releases/latest/download/version.json"
} else {
    Write-Host 'Built only. Upload dist\heist-rust.zip and dist\version.json to your update site, or rerun with -Repo owner/name.'
}
