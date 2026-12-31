$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    cargo fmt --all --check
    if ($LASTEXITCODE) { throw 'Format check failed.' }
    cargo clippy --workspace --locked --all-targets -- -D warnings
    if ($LASTEXITCODE) { throw 'Clippy failed.' }
    cargo test --workspace --locked
    if ($LASTEXITCODE) { throw 'Tests failed.' }
    cargo build --workspace --locked --release
    if ($LASTEXITCODE) { throw 'Release build failed.' }
    & "$PSScriptRoot/build-vcam.ps1"
} finally {
    Pop-Location
}

