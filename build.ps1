# Compila ferreupd con cargo, anadiendo al PATH el MinGW de WinLibs que necesita el crate `windows`
# (dlltool.exe para generar las import libs con el target x86_64-pc-windows-gnu).
# Uso:  .\build.ps1                  -> cargo build --release --locked
#       .\build.ps1 run '--' search  -> cualquier subcomando de cargo (el -- entre comillas:
#                                       sin ellas PowerShell se lo queda y no llega a cargo)
# Se puede lanzar desde cualquier carpeta: trabaja en la del proyecto.
$ErrorActionPreference = "Stop"
# Lo que se cambia del entorno se deja como estaba al terminar: lanzado con `.\build.ps1`
# corre en la misma sesion de PowerShell, y la siguiente vez anadiria otra vez los flags.
$savedPath = $env:PATH
$savedEncoded = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location $PSScriptRoot
try {

$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
# Un MinGW que ya este en el PATH (MSYS2, otro WinLibs...) sirve igual.
$inPath = Get-Command dlltool.exe -ErrorAction SilentlyContinue
$mingw = Get-ChildItem (Join-Path $env:LOCALAPPDATA "Microsoft\WinGet\Packages") -Directory -Filter "*WinLibs*" -ErrorAction SilentlyContinue |
    ForEach-Object { Join-Path $_.FullName "mingw64\bin" } |
    Where-Object { Test-Path (Join-Path $_ "dlltool.exe") } |
    Select-Object -First 1

if (-not $mingw -and -not $inPath) {
    throw "No se encontro MinGW (dlltool.exe). Instala con: winget install --id BrechtSanders.WinLibs.POSIX.UCRT --exact"
}

$env:PATH = if ($mingw) { "$cargoBin;$mingw;$env:PATH" } else { "$cargoBin;$env:PATH" }

# El exe guarda las rutas de los fuentes (mensajes de panic): sin esto llevaria la carpeta
# del usuario que compila (C:\Users\<nombre>\...). Se cambian por nombres neutros. Los
# simbolos que llevan esas rutas (los de las import libs que genera dlltool) los quita
# `strip = true` del perfil release de Cargo.toml.
# CARGO_ENCODED_RUSTFLAGS separa con 0x1F, asi que las rutas pueden tener espacios. Si ya
# habia flags (RUSTFLAGS o CARGO_ENCODED_RUSTFLAGS), se conservan y se anaden estas.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
$remap = @(
    "--remap-path-prefix=$(Join-Path $cargoHome 'registry\src')=crates",
    "--remap-path-prefix=$(Join-Path $cargoHome 'git\checkouts')=git",
    "--remap-path-prefix=$PSScriptRoot=ferreupd",
    "--remap-path-prefix=$env:USERPROFILE=~"
)
$sep = [string][char]0x1F
$prev = @()
if ($env:CARGO_ENCODED_RUSTFLAGS) {
    $prev = $env:CARGO_ENCODED_RUSTFLAGS -split $sep
} elseif ($env:RUSTFLAGS) {
    # CARGO_ENCODED_RUSTFLAGS manda sobre RUSTFLAGS: se pasan a el (separados por espacios).
    $prev = $env:RUSTFLAGS -split '\s+' | Where-Object { $_ }
    Write-Host "build.ps1: RUSTFLAGS se pasa a CARGO_ENCODED_RUSTFLAGS junto con los --remap-path-prefix"
}
$env:CARGO_ENCODED_RUSTFLAGS = (@($prev) + $remap) -join $sep

$cargoArgs = if ($args.Count -eq 0) { @("build", "--release", "--locked") } else { $args }
& cargo @cargoArgs
$code = $LASTEXITCODE
} finally {
    Pop-Location
    $env:PATH = $savedPath
    $env:CARGO_ENCODED_RUSTFLAGS = $savedEncoded
}
exit $code
