param([string]$Cargo = 'cargo')

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$target = 'x86_64-pc-windows-msvc'
$tempRoot = (Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).Path
$stage = Join-Path $tempRoot ('habitat-release-' + [Guid]::NewGuid())
$null = New-Item -ItemType Directory -Path $stage
$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
$separator = [char]0x1f

Push-Location -LiteralPath $root
try {
    $flags = if ($previousFlags) { $previousFlags -split $separator } else { $env:RUSTFLAGS -split '\s+' }
    $flags = @($flags | Where-Object { $_ })
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    # Rust includes dependency paths in panic locations, even in release binaries.
    foreach ($mapping in @(
        @{ Path = $env:USERPROFILE; Label = '/build-home' },
        @{ Path = $cargoHome; Label = '/cargo' },
        @{ Path = $root; Label = '/habitat-bim' }
    )) {
        $native = [IO.Path]::GetFullPath($mapping.Path).TrimEnd([char[]]'\/')
        $prefixes = @($native, $native.Replace('\','/'), "\\?\$native") | Select-Object -Unique
        foreach ($prefix in $prefixes) {
            $flags += "--remap-path-prefix=$prefix=$($mapping.Label)"
        }
    }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join $separator
    & $Cargo build --locked --release --target $target
    if ($LASTEXITCODE -ne 0) { throw 'Cargo build failed.' }

    $metadataJson = & $Cargo metadata --locked --format-version 1 --filter-platform $target
    if ($LASTEXITCODE -ne 0) { throw 'Cargo metadata failed.' }
    $metadata = $metadataJson | ConvertFrom-Json
    $app = $metadata.packages | Where-Object { $_.id -eq $metadata.resolve.root }
    $name = "habitat-bim-$($app.version)-windows-x64"
    $package = Join-Path $stage $name
    $null = New-Item -ItemType Directory -Path $package

    $binary = Join-Path $metadata.target_directory "$target/release/habitat-bim.exe"
    $binaryBytes = [IO.File]::ReadAllBytes($binary)
    $privatePath = '(?i)[A-Z]:[\\/](?:Users|Documents and Settings)[\\/]'
    $encodings = @(
        [Text.Encoding]::UTF8.GetString($binaryBytes),
        [Text.Encoding]::Unicode.GetString($binaryBytes),
        [Text.Encoding]::Unicode.GetString($binaryBytes, 1, $binaryBytes.Length - 1)
    )
    if ($encodings | Where-Object { $_ -match $privatePath }) {
        throw 'The Windows executable contains a local user path.'
    }
    Copy-Item -LiteralPath $binary -Destination $package
    $files = @(
        'README.md', 'AGENTS.md', 'docs/AI.md', 'docs/facade-workflow.md', 'layout.schema.json', 'open-demo.cmd', 'open-project.cmd',
        'examples/drawings.json', 'examples/floor-1.dxf', 'examples/floor-2.dxf',
        'examples/facade-drawings.json', 'examples/facade.dxf', 'examples/families.json',
        'examples/single-door.obj', 'examples/equipment.obj', 'examples/equipment-layout.json',
        'examples/equipment-routing.dxf', 'examples/equipment-dxf-mapping.json',
        'tools/open_project.ps1', 'tools/prepare_envelope.py', 'tools/prepare_proxy.py', 'tools/prepare_t3.py'
    )
    foreach ($file in $files) {
        $destination = Join-Path $package $file
        $null = New-Item -ItemType Directory -Path (Split-Path -Parent $destination) -Force
        Copy-Item -LiteralPath $file -Destination $destination
    }

    $licenses = Join-Path $package 'third-party-licenses'
    $null = New-Item -ItemType Directory -Path $licenses
    Copy-Item -LiteralPath 'src/viewer/THREE-LICENSE' -Destination (Join-Path $licenses 'three.js.txt')
    $dependencies = $metadata.packages | Where-Object { $_.source }
    foreach ($dependency in $dependencies) {
        $folder = Join-Path $licenses "$($dependency.name)-$($dependency.version)"
        $null = New-Item -ItemType Directory -Path $folder
        $packageRoot = Split-Path -Parent $dependency.manifest_path
        $notices = Get-ChildItem -LiteralPath $packageRoot -File |
            Where-Object Name -Match '^(licen[cs]e|copying|copyright|notice|unlicense)'
        if (!$notices -and $dependency.license_file) {
            $notices = Get-Item -LiteralPath (Join-Path $packageRoot $dependency.license_file)
        }
        if (!$notices) { throw "Missing license notice for $($dependency.name)." }
        foreach ($notice in $notices) {
            Copy-Item -LiteralPath $notice.FullName -Destination $folder
        }
    }

    $dist = Join-Path $root 'dist'
    $null = New-Item -ItemType Directory -Path $dist -Force
    $stagedZip = Join-Path $stage "$name.zip"
    # Some Cargo registry files carry a Unix-epoch timestamp outside the ZIP date range.
    Get-ChildItem -LiteralPath $package -Recurse | Where-Object { $_.LastWriteTime.Year -lt 1980 } |
        ForEach-Object { $_.LastWriteTimeUtc = [DateTime]::new(1981, 1, 1, 0, 0, 0, [DateTimeKind]::Utc) }
    Compress-Archive -LiteralPath $package -DestinationPath $stagedZip
    $archive = Join-Path $dist "$name.zip"
    Copy-Item -LiteralPath $stagedZip -Destination $archive -Force
    $hash = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $name.zip" | Set-Content -LiteralPath "$archive.sha256" -Encoding ASCII
    Write-Output $archive
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
    Pop-Location
    $resolvedStage = (Resolve-Path -LiteralPath $stage).Path
    if ((Split-Path -Parent $resolvedStage) -eq $tempRoot -and
        (Split-Path -Leaf $resolvedStage) -match '^habitat-release-[0-9a-f-]+$') {
        Remove-Item -LiteralPath $resolvedStage -Recurse -Force
    }
}
