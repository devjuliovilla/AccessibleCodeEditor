# Compila la versión pública y prepara el .zip en target\publicar. No publica nada.

$ErrorActionPreference = 'Stop'
$raiz = Split-Path $PSScriptRoot
Set-Location $raiz
[Console]::OutputEncoding = [Text.UTF8Encoding]::new()
$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "(.+?)"').Groups[1].Value
$destino = Join-Path $raiz 'target\publicar'
$paquete = Join-Path $destino "AccessibleCodeEditor-$version"
if (Test-Path $paquete) { Remove-Item $paquete -Recurse }
$null = New-Item -ItemType Directory -Force $paquete

# Las rutas de este equipo, que incluyen el nombre de usuario, no se publican.
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$sysroot = rustc --print sysroot
$separador = [string][char]0x1f
$env:CARGO_ENCODED_RUSTFLAGS = @(
    '-Ctarget-feature=+crt-static'
    "--remap-path-prefix=$env:USERPROFILE=usuario"
    "--remap-path-prefix=$sysroot=rust"
    "--remap-path-prefix=$cargo=cargo"
    "--remap-path-prefix=$raiz=ace"
) -join $separador
# Lo mismo para las bibliotecas en C.
$env:CFLAGS = "/d1trimfile:$cargo\"
$env:CARGO_TARGET_DIR = Join-Path $destino 'compilacion'
cargo build --release --locked --bin accessible-code-editor
if ($LASTEXITCODE) { throw 'No se pudo compilar.' }
$env:CARGO_ENCODED_RUSTFLAGS = $null
$env:CFLAGS = $null
$env:CARGO_TARGET_DIR = $null
$exe = Join-Path $destino 'compilacion\release\accessible-code-editor.exe'

# Sin ceros, el texto UTF-16 se lee igual que el demás.
$contenido = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($exe)).Replace([string][char]0, '')
$usuario = Split-Path $env:USERPROFILE -Leaf
foreach ($prohibido in "Users\$usuario", 'VCRUNTIME140') {
    if ($contenido.IndexOf($prohibido, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
        throw "El ejecutable contiene $prohibido."
    }
}
Copy-Item $exe $paquete
Copy-Item (Join-Path $raiz 'docs\LEEME.txt') $paquete
Copy-Item (Join-Path $raiz 'LICENSE') (Join-Path $paquete 'LICENCIA.txt')

# Licencias de todo lo que va dentro del ejecutable.
$texto = [Text.StringBuilder]::new()
$null = $texto.AppendLine('Bibliotecas incluidas en AccessibleCodeEditor y sus licencias.')
$datos = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
$usados = cargo tree -e normal --prefix none -f '{p}' --target x86_64-pc-windows-msvc |
    ForEach-Object { ($_ -split ' ')[0..1] -join ' ' } | Sort-Object -Unique
foreach ($p in $datos.packages | Sort-Object name) {
    if ($usados -notcontains "$($p.name) v$($p.version)" -or -not $p.source) { continue }
    $null = $texto.AppendLine("`r`n==== $($p.name) $($p.version): $($p.license)")
    if ($p.repository) { $null = $texto.AppendLine($p.repository) }
    $archivos = @(Get-ChildItem (Split-Path $p.manifest_path) -File |
        Where-Object Name -Match '^(licen[sc]e|copying|copyright|unlicense|notice)')
    # Algún paquete no trae su licencia: está copiada de su repositorio.
    if (-not $archivos) { $archivos = @(Get-Item (Join-Path $raiz "docs\licencias\$($p.name).txt")) }
    foreach ($a in $archivos) {
        $null = $texto.AppendLine("`r`n-- $($a.Name)`r`n")
        $null = $texto.AppendLine([IO.File]::ReadAllText($a.FullName))
    }
}
$avisos = cargo run --quiet --locked --example avisos
if ($LASTEXITCODE) { throw 'No se pudieron obtener los avisos de las gramáticas.' }
$null = $texto.AppendLine("`r`n==== Gramáticas de color`r`n")
$null = $texto.AppendLine($avisos -join "`r`n")
[IO.File]::WriteAllText((Join-Path $paquete 'LICENCIAS-DE-TERCEROS.txt'), $texto, [Text.UTF8Encoding]::new($true))
Copy-Item (Join-Path $sysroot 'share\doc\rust\COPYRIGHT-library.html') (Join-Path $paquete 'LICENCIAS-DE-RUST.html')

$zip = Join-Path $destino "AccessibleCodeEditor-$version-windows-x64.zip"
# Compress-Archive escribe las rutas con barras no estándar.
& "$env:SystemRoot\System32\tar.exe" -a -c -f $zip -C $destino (Split-Path $paquete -Leaf)
if ($LASTEXITCODE) { throw 'No se pudo crear el .zip.' }
$suma = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
[IO.File]::WriteAllText("$zip.sha256", "$suma  $(Split-Path $zip -Leaf)`n")
Write-Host $zip
Write-Host $suma
