# Instala, abre, actualiza con el programa en uso y desinstala. Para la máquina de pruebas.
$ErrorActionPreference = 'Stop'
$setup = (Get-ChildItem dist\IureFiles_*_1-windows-x64.exe | Select-Object -First 1).FullName
$version = ($setup -split '_')[-2]
$dir = Join-Path $env:LOCALAPPDATA 'Programs\IureFiles'
$exe = Join-Path $dir 'iurefiles.exe'
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\IureFiles'
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'IureFiles.lnk'
function Run($file, $arguments) {
    $p = Start-Process $file -ArgumentList $arguments -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "$file $arguments`: $($p.ExitCode)" }
}

Run $setup '/S'
$said = (& $exe --version | Out-String).Trim()
if ($said -ne "iurefiles $version") { throw "dice «$said»" }
if ((Get-ItemProperty $key).DisplayVersion -ne $version) { throw 'mal registrado' }
if (-not (Test-Path $menu)) { throw 'falta en el menú Inicio' }
if (-not (Get-Item $exe).VersionInfo.ProductName) { throw 'el .exe no trae icono ni datos' }

# El servidor MCP espera en su entrada: es un programa en uso.
$psi = New-Object Diagnostics.ProcessStartInfo $exe, '--mcp'
$psi.RedirectStandardInput = $true
$psi.UseShellExecute = $false
$busy = [Diagnostics.Process]::Start($psi)
Start-Sleep 1
if ($busy.HasExited) { throw 'el servidor MCP se cerró solo' }
Run $setup '/S'
if (-not (Test-Path $exe)) { throw 'no se actualizó con el programa en uso' }
if ($busy.HasExited) { throw 'la actualización cerró el programa en uso' }
$busy.StandardInput.Close()
if (-not $busy.WaitForExit(10000)) { $busy.Kill(); $busy.WaitForExit() }

# El desinstalador se copia a otra carpeta y regresa antes de acabar; con _?= se queda y se espera.
Run (Join-Path $dir 'uninstall.exe') "/S _?=$dir"
if (Test-Path $exe) { throw 'queda el programa' }
if (Get-ChildItem $dir -Filter 'iurefiles-anterior-*') { throw 'queda el programa anterior' }
if ((Test-Path $key) -or (Test-Path $menu)) { throw 'quedan el registro o el menú' }
Write-Host "Instalador $version`: bien"
