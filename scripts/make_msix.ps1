# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the Microsoft Store package (dist\Chal-<version>-x64.msix) from an
# already built target\release\chal.exe. Run from the repository root on
# Windows with the Windows SDK installed (GitHub's Windows runners have it).
#
# The package is not signed: the Store signs it when it is submitted. The
# identity comes from packaging\msix\identity.json, copied from Partner
# Center. The Store wants versions of the form A.B.C.0 with A at least 1, so
# the package version is the workspace version with its first part raised by
# one and a fourth part of 0: Chal 0.5.1 is 1.5.1.0, Chal 1.0.0 will be
# 2.0.0.0. Adding one always keeps later releases higher than earlier ones.

$ErrorActionPreference = 'Stop'

$root = (Get-Location).Path
$msix = Join-Path $root 'packaging\msix'
$exe = Join-Path $root 'target\release\chal.exe'
if (-not (Test-Path $exe)) { throw "Build chal.exe first: $exe is missing" }

$cargo = Get-Content (Join-Path $root 'Cargo.toml') -Raw
if ($cargo -notmatch '(?m)^version\s*=\s*"(\d+)\.(\d+)\.(\d+)"') {
  throw 'No workspace version in Cargo.toml'
}
$chalVersion = "$($Matches[1]).$($Matches[2]).$($Matches[3])"
$version = "$([int]$Matches[1] + 1).$($Matches[2]).$($Matches[3]).0"

$identity = Get-Content (Join-Path $msix 'identity.json') -Raw | ConvertFrom-Json

# The newest SDK's x64 tools.
$kits = 'C:\Program Files (x86)\Windows Kits\10\bin'
$sdk = Get-ChildItem $kits -Directory |
  Where-Object { Test-Path (Join-Path $_.FullName 'x64\makeappx.exe') } |
  Sort-Object { [version]$_.Name } | Select-Object -Last 1
if (-not $sdk) { throw "No Windows SDK with makeappx.exe under $kits" }
$makeappx = Join-Path $sdk.FullName 'x64\makeappx.exe'
$makepri = Join-Path $sdk.FullName 'x64\makepri.exe'
Write-Host "Windows SDK $($sdk.Name), Chal $chalVersion, package version $version"

$work = Join-Path $root 'target\msix'
$layout = Join-Path $work 'layout'
if (Test-Path $work) { Remove-Item $work -Recurse -Force }
New-Item -ItemType Directory $layout | Out-Null

Copy-Item $exe $layout
Copy-Item (Join-Path $root 'LICENSE') (Join-Path $layout 'LICENSE.txt')
Copy-Item (Join-Path $msix 'Assets') (Join-Path $layout 'Assets') -Recurse

$manifest = (Get-Content (Join-Path $msix 'AppxManifest.xml') -Raw).
  Replace('$IDENTITY_NAME$', [Security.SecurityElement]::Escape($identity.name)).
  Replace('$PUBLISHER$', [Security.SecurityElement]::Escape($identity.publisher)).
  Replace('$PUBLISHER_DISPLAY_NAME$', [Security.SecurityElement]::Escape($identity.publisher_display_name)).
  Replace('$VERSION$', $version)
Set-Content (Join-Path $layout 'AppxManifest.xml') $manifest -Encoding utf8

# resources.pri lets Windows pick the right .scale-N and .targetsize-N logo.
$priconfig = Join-Path $work 'priconfig.xml'
& $makepri createconfig /cf $priconfig /dq en-US /pv 10.0.0 /o
if ($LASTEXITCODE -ne 0) { throw 'makepri createconfig failed' }
# The default config splits scale-200 and scale-400 into separate resource
# packs for bundles. A single .msix needs them all in resources.pri.
$config = [xml](Get-Content $priconfig -Raw)
$packaging = $config.SelectSingleNode('/resources/packaging')
if ($packaging) { [void]$packaging.ParentNode.RemoveChild($packaging) }
$config.Save($priconfig)
& $makepri new /pr $layout /cf $priconfig /mn (Join-Path $layout 'AppxManifest.xml') /of (Join-Path $layout 'resources.pri') /o
if ($LASTEXITCODE -ne 0) { throw 'makepri new failed' }

$dist = Join-Path $root 'dist'
New-Item -ItemType Directory $dist -Force | Out-Null
$package = Join-Path $dist "Chal-$chalVersion-x64.msix"
& $makeappx pack /d $layout /p $package /o
if ($LASTEXITCODE -ne 0) { throw 'makeappx pack failed' }
Write-Host "Built $package"
