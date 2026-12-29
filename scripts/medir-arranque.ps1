# Mide cuánto tarda en aparecer la ventana de ace. Para el arranque en frío,
# ejecutarlo una sola vez tras reiniciar el equipo, antes de abrir ace.
# Guarda el resultado en target\arranque.txt.

$raiz = Split-Path $PSScriptRoot
$exe = Join-Path $raiz 'target\release\accessible-code-editor.exe'
$salida = Join-Path $raiz 'target\arranque.txt'

function Measure-Window {
    $reloj = [Diagnostics.Stopwatch]::StartNew()
    $proceso = Start-Process -FilePath $exe -PassThru
    while ($reloj.Elapsed.TotalSeconds -lt 60 -and -not $proceso.HasExited) {
        $proceso.Refresh()
        if ($proceso.MainWindowHandle -ne 0) { break }
        Start-Sleep -Milliseconds 2
    }
    $tiempo = $reloj.ElapsedMilliseconds
    $visible = -not $proceso.HasExited -and $proceso.MainWindowHandle -ne 0
    # Cierra solo la ventana vacía que abrió esta medición.
    if (-not $proceso.HasExited) {
        $null = $proceso.CloseMainWindow()
        $null = $proceso.WaitForExit(5000)
    }
    if ($visible) { $tiempo } else { 'sin ventana' }
}

$encendido = (Get-CimInstance Win32_OperatingSystem).LastBootUpTime
$minutos = [int]((Get-Date) - $encendido).TotalMinutes
$primero = Measure-Window
$siguientes = 1..5 | ForEach-Object { Measure-Window }
$texto = "Minutos desde el encendido: $minutos. Primera vez: $primero ms. Siguientes: $($siguientes -join ', ') ms."
Add-Content -LiteralPath $salida -Value $texto -Encoding UTF8
Write-Host $texto
Write-Host 'Listo. Ya puedes usar ace.'