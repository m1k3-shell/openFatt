# Converte le pagine di un PDF in immagini PNG con il lettore di Windows (Windows.Data.Pdf):
# serve a guardare le stampe e a rileggere i QR con un programma diverso da quello che li scrive.
#   tools\pdf-in-png.ps1 -Pdf fattura.pdf -Out cartella [-Scale 2]
param(
    [Parameter(Mandatory = $true)][string]$Pdf,
    [Parameter(Mandatory = $true)][string]$Out,
    [double]$Scale = 2
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
[void][Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime]
[void][Windows.Data.Pdf.PdfDocument, Windows.Data.Pdf, ContentType = WindowsRuntime]
[void][Windows.Storage.Streams.InMemoryRandomAccessStream, Windows.Storage.Streams, ContentType = WindowsRuntime]
$asTask = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0]
$asAction = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncAction' })[0]
function Wait-Operation($op, $type) { $t = $asTask.MakeGenericMethod($type).Invoke($null, @($op)); [void]$t.Wait(-1); $t.Result }
function Wait-Action($op) { $t = $asAction.Invoke($null, @($op)); [void]$t.Wait(-1) }

$path = (Resolve-Path $Pdf).Path
if (-not (Test-Path $Out)) { [void](New-Item -ItemType Directory -Path $Out) }
$dir = (Resolve-Path $Out).Path
$file = Wait-Operation ([Windows.Storage.StorageFile]::GetFileFromPathAsync($path)) ([Windows.Storage.StorageFile])
$doc = Wait-Operation ([Windows.Data.Pdf.PdfDocument]::LoadFromFileAsync($file)) ([Windows.Data.Pdf.PdfDocument])
$name = [IO.Path]::GetFileNameWithoutExtension($path)
for ($i = 0; $i -lt $doc.PageCount; $i++) {
    $page = $doc.GetPage($i)
    $stream = New-Object Windows.Storage.Streams.InMemoryRandomAccessStream
    $opt = New-Object Windows.Data.Pdf.PdfPageRenderOptions
    $opt.DestinationWidth = [uint32]($page.Size.Width * $Scale)
    Wait-Action ($page.RenderToStreamAsync($stream, $opt))
    $net = [System.IO.WindowsRuntimeStreamExtensions]::AsStreamForRead($stream.GetInputStreamAt(0))
    $png = Join-Path $dir ('{0}-{1}.png' -f $name, ($i + 1))
    $fs = [IO.File]::Create($png)
    $net.CopyTo($fs)
    $fs.Close()
    $page.Dispose()
    Write-Output $png
}
