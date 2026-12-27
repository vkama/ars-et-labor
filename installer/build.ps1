# Compila o app e gera o instalador em target/installer. Requer o Inno Setup 7 ou 6.
# Com -Test, roda antes os testes, na mesma pasta de compilação.
param([switch]$Test)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$out = Join-Path $root 'target\installer'
New-Item -ItemType Directory -Force $out | Out-Null
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { $env:Path += ";$env:USERPROFILE\.cargo\bin" }

$iscc = @($env:ProgramFiles, ${env:ProgramFiles(x86)}, "$env:LOCALAPPDATA\Programs") |
    ForEach-Object { "$_\Inno Setup 7\ISCC.exe", "$_\Inno Setup 6\ISCC.exe" } |
    Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { $iscc = (Get-Command ISCC -ErrorAction SilentlyContinue).Source }
if (-not $iscc) { throw 'Inno Setup não encontrado: winget install JRSoftware.InnoSetup.7' }

Push-Location $root
try {
    if ($Test) {
        cargo test --workspace --release --locked --target-dir "$out\cargo"
        if ($LASTEXITCODE) { throw 'os testes falharam' }
    }

    # Pasta própria: o executável de target/release pode estar aberto.
    cargo build --release --locked --target-dir "$out\cargo"
    if ($LASTEXITCODE) { throw 'cargo build falhou' }

    [Console]::OutputEncoding = [Text.Encoding]::UTF8
    $json = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc
    if ($LASTEXITCODE) { throw 'cargo metadata falhou' }
    $packages = ($json | ConvertFrom-Json).packages
    $version = ($packages | Where-Object { $_.name -eq 'ars-et-labor' }).version

    # Licenças das bibliotecas embutidas no executável; textos iguais aparecem uma vez só.
    $texts = [ordered]@{}
    $list = foreach ($p in $packages | Where-Object source | Sort-Object name, version) {
        "$($p.name) $($p.version): $($p.license) $($p.repository)"
        $dir = Split-Path $p.manifest_path
        Get-ChildItem $dir, "$dir\aac" -File -ErrorAction SilentlyContinue |
            Where-Object { $_.Name -match '^(LICEN[CS]E|COPYING|NOTICE|UNLICENSE)' } |
            ForEach-Object {
                $text = [IO.File]::ReadAllText($_.FullName).Replace("`r`n", "`n").Trim()
                if (-not $texts.Contains($text)) { $texts[$text] = @() }
                $texts[$text] += "$($p.name) $($p.version)"
            }
    }
    $body = foreach ($text in $texts.Keys) { '', ('=' * 78), ($texts[$text] -join ', '), '', $text }
    $licenses = "$out\LICENCAS-DE-TERCEIROS.txt"
    $all = @('Bibliotecas usadas pelo Ars et Labor e suas licenças.', '') + $list + $body
    [IO.File]::WriteAllText($licenses, ($all -join "`n").Replace("`n", "`r`n"), (New-Object Text.UTF8Encoding $true))

    & $iscc /Qp "/DAppVersion=$version" "/DExe=$out\cargo\release\ars-et-labor.exe" "/DLicenses=$licenses" "/DOutputDir=$out" "$PSScriptRoot\ars-et-labor.iss"
    if ($LASTEXITCODE) { throw 'Inno Setup falhou' }
    $setup = Get-Item "$out\ars-et-labor-$version-windows-x64.exe"
    "$($setup.FullName) ($([math]::Round($setup.Length / 1MB)) MB)"
    "SHA256: $((Get-FileHash $setup).Hash)"
}
finally { Pop-Location }
