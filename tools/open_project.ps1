param([string]$Project)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$bim = Join-Path $root 'habitat-bim.exe'
if (!(Test-Path -LiteralPath $bim -PathType Leaf)) {
    $bim = Join-Path $root 'target/release/habitat-bim.exe'
}
if (!(Test-Path -LiteralPath $bim -PathType Leaf)) {
    throw 'habitat-bim.exe is missing. Extract the full release zip or run cargo build --release.'
}

if (!$Project) {
    Add-Type -AssemblyName System.Windows.Forms
    $dialog = New-Object System.Windows.Forms.OpenFileDialog
    try {
        $dialog.Title = 'Open a Habitat BIM project'
        $dialog.Filter = 'Habitat BIM project (*.json)|*.json'
        if ($dialog.ShowDialog() -ne [System.Windows.Forms.DialogResult]::OK) { exit 0 }
        $Project = $dialog.FileName
    } finally {
        $dialog.Dispose()
    }
}

& $bim view $Project 0 --open
exit $LASTEXITCODE
