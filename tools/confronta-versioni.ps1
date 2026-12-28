# Apre con il codice di questa cartella gli archivi scritti da una versione pubblicata e mostra
# quali conti cambiano: documenti, fatture XML, registri IVA, liquidazioni, scadenze, giacenze,
# statistiche, provvigioni. Da fare prima di ogni pubblicazione: ogni differenza deve essere voluta.
#   powershell -ExecutionPolicy Bypass -File tools\confronta-versioni.ps1 [-Versione main] [-Archivi 24]
param(
    [string]$Versione = "main",
    [int]$Archivi = 24
)
$ErrorActionPreference = "Stop"
$radice = Split-Path $PSScriptRoot -Parent
$lavoro = Join-Path $radice "target\confronto"
$pubblicata = Join-Path $lavoro "pubblicata"
if (Test-Path $pubblicata) { Remove-Item -Recurse -Force $pubblicata }
New-Item -ItemType Directory -Force $pubblicata | Out-Null

# il codice della versione pubblicata, senza toccare la cartella di lavoro
$zip = Join-Path $lavoro "pubblicata.zip"
git -C $radice archive --format=zip -o $zip $Versione
if ($LASTEXITCODE -ne 0) { throw "Versione '$Versione' non trovata" }
Expand-Archive -Force $zip $pubblicata
Remove-Item $zip

function Build-Programma([string]$nome, [string]$codice) {
    $dove = Join-Path $lavoro $nome
    New-Item -ItemType Directory -Force "$dove\src" | Out-Null
    Copy-Item "$PSScriptRoot\confronto-versioni.rs" "$dove\src\main.rs"
    Copy-Item "$codice\Cargo.lock" "$dove\Cargo.lock"
    $c = $codice.Replace("\", "/")
    $toml = @"
[package]
name = "confronto-$nome"
version = "0.0.0"
edition = "2021"

[workspace]

[dependencies]
openfatt-core = { path = "$c/crates/openfatt-core" }
openfatt-store = { path = "$c/crates/openfatt-store" }
openfatt-fatturapa = { path = "$c/crates/openfatt-fatturapa" }
rust_decimal = { version = "1.36", features = ["serde-with-str"] }
chrono = { version = "0.4", features = ["serde"] }

[profile.dev]
opt-level = 1
"@
    [System.IO.File]::WriteAllText("$dove\Cargo.toml", $toml)
    cargo build --quiet --manifest-path "$dove\Cargo.toml"
    if ($LASTEXITCODE -ne 0) { throw "Il confronto non si compila con: $codice" }
    Join-Path $dove "target\debug\confronto-$nome.exe"
}
$vecchio = Build-Programma "vecchio" $pubblicata
$nuovo = Build-Programma "nuovo" $radice

# un archivio per seme: IVA ogni mese o ogni trimestre, regime ordinario, forfettario e IVA per cassa
$dati = Join-Path $lavoro "dati"
if (Test-Path $dati) { Remove-Item -Recurse -Force $dati }
New-Item -ItemType Directory -Force $dati | Out-Null
$prova = {
    param($seme, $dati, $vecchio, $nuovo)
    $env:SEME = $seme
    switch ($seme % 4) { 1 { $env:TRIMESTRI = "1" } 2 { $env:REGIME = "RF19" } 3 { $env:REGIME = "RF17" } }
    & $vecchio crea "$dati\$seme.gadb" > "$dati\$seme-creato.txt"
    Copy-Item "$dati\$seme.gadb" "$dati\$seme-nuovo.gadb"
    cmd /c "`"$vecchio`" leggi `"$dati\$seme.gadb`" > `"$dati\$seme-vecchia.txt`""
    if ($LASTEXITCODE -ne 0) { "archivio ${seme}: la versione pubblicata si ferma" }
    cmd /c "`"$nuovo`" leggi `"$dati\$seme-nuovo.gadb`" > `"$dati\$seme-nuova.txt`""
    if ($LASTEXITCODE -ne 0) { "archivio ${seme}: la versione nuova si ferma" }
    Remove-Item "$dati\$seme*.gadb*"
}
$insieme = [Math]::Max(1, [Math]::Min(8, [int][Math]::Floor([Environment]::ProcessorCount / 2)))
$corse = foreach ($seme in 1..$Archivi) {
    while (@(Get-Job -State Running).Count -ge $insieme) { Start-Sleep -Milliseconds 100 }
    Start-Job -ScriptBlock $prova -ArgumentList $seme, $dati, $vecchio, $nuovo
}
$corse | Wait-Job | Receive-Job
$corse | Remove-Job
$file = 1..$Archivi | ForEach-Object { "$dati\$_-vecchia.txt"; "$dati\$_-nuova.txt" }
& $nuovo differenze $file
