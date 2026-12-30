$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root
$version = (Select-String -Path Cargo.toml -Pattern '^version = "([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
foreach ($file in @('LICENSE', 'THIRD-PARTY-NOTICES.txt')) {
    if (!(Test-Path $file)) { throw "Missing $file" }
}
$target = if ($env:CARGO_BUILD_TARGET) { $env:CARGO_BUILD_TARGET } else { 'x86_64-pc-windows-msvc' }
if ($target -notin @('x86_64-pc-windows-msvc', 'x86_64-pc-windows-gnu')) {
    throw "Unsupported Windows target: $target"
}
$metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Cargo metadata failed' }
$binaryDir = Join-Path $metadata.target_directory "$target/release"
cargo build --locked --release --target $target -p pocketfox-desktop -p pocketfox-cli
if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
$out = if ($env:POCKETFOX_PACKAGE_DIR) { $env:POCKETFOX_PACKAGE_DIR } else { Join-Path $root 'artifacts/releases' }
New-Item -ItemType Directory -Force $out | Out-Null
$stage = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
try {
    foreach ($client in @('desktop', 'cli')) {
        $name = "PocketFox-$version-windows-x86_64-$client"
        $dir = Join-Path $stage $name
        New-Item -ItemType Directory -Force $dir | Out-Null
        Copy-Item LICENSE, THIRD-PARTY-NOTICES.txt, README.md $dir
        Copy-Item (Join-Path $binaryDir "pocketfox-$client.exe") $dir
        if ($client -eq 'desktop') { Copy-Item packaging/assets/pocketfox.ico $dir }
        $archive = Join-Path $out "$name.zip"
        Compress-Archive -Path $dir -DestinationPath $archive -Force
        $hash = (Get-FileHash -Algorithm SHA256 $archive).Hash.ToLowerInvariant()
        Set-Content -Encoding ascii (Join-Path $out "$name.sha256") "$hash  $name.zip"
    }
} finally {
    if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
}
