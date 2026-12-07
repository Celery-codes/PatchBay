# Cut a release:  npm run release -- 0.3.0
# Bumps the version, commits, tags and pushes. GitHub Actions then builds the
# installer and publishes it; installed copies update themselves from it.
param([Parameter(Mandatory = $true)][string]$Version)

$ErrorActionPreference = 'Stop'
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Version must look like 1.2.3 (got '$Version')." }
Set-Location (Split-Path $PSScriptRoot -Parent)
if (git status --porcelain) { throw 'Commit or stash your changes first.' }

npm version $Version --no-git-tag-version | Out-Null
$cargo = 'src-tauri/Cargo.toml'
$text = Get-Content $cargo -Raw
$text = [regex]::new('(?m)^version = "[^"]+"').Replace($text, "version = `"$Version`"", 1)
Set-Content $cargo $text -NoNewline
cargo update --manifest-path $cargo --package patchbay --offline | Out-Null

git add package.json package-lock.json $cargo src-tauri/Cargo.lock
git commit -m "Release v$Version"
git tag "v$Version"
git push origin HEAD "v$Version"
Write-Host "Pushed v$Version. The installer appears under Releases in about ten minutes."
