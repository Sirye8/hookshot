# Builds the release files into dist: the setup file, the portable zip and their checksums.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
cargo build --release --locked
if ($LASTEXITCODE) { throw 'The build failed.' }

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(\d+\.\d+)').Matches[0].Groups[1].Value
$dist = New-Item -ItemType Directory -Force dist
$setup = Join-Path $dist "Hookshot-$version-setup.exe"
$zip = Join-Path $dist "Hookshot-$version-portable.zip"
Copy-Item target/release/Hookshot.exe $setup -Force

$stage = Join-Path $dist 'Hookshot'
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
$null = New-Item -ItemType Directory $stage
Copy-Item target/release/Hookshot.exe, assets/portable.txt, NOTICE, LICENSE, licenses $stage -Recurse
Compress-Archive $stage $zip -Force
Remove-Item $stage -Recurse -Force

foreach ($file in $setup, $zip) {
    $hash = (Get-FileHash $file -Algorithm SHA256).Hash.ToLower()
    [IO.File]::WriteAllText("$file.sha256", "$hash  $(Split-Path $file -Leaf)`n")
    '{0,8:N0} KB  {1}' -f ((Get-Item $file).Length / 1KB), $file
}
