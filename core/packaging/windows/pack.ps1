# Windows packages (signed when a certificate is given, see below): always a zip; an Inno Setup installer when iscc is found;
# an MSI when the WiX tool (wix) is on PATH. All three get the same self-contained folder:
# ride.exe, libtorrent and OpenSSL, FFmpeg, and the Visual C++ runtime (app-local).
# Run from anywhere:  powershell -File core/packaging/windows/pack.ps1
$ErrorActionPreference = "Stop"
$Root = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$Release = Join-Path $Root "target\release"
$Exe = Join-Path $Release "ride.exe"
if (-not (Test-Path $Exe)) {
    throw "missing $Exe - build with: cargo build --release"
}
# build.rs copies the DLLs next to ride.exe, but a cached CI build skips build.rs, so the
# unpacked dependency folder is the fallback source.
$Vcpkg = if ($env:IDR_VCPKG_INSTALLED) { $env:IDR_VCPKG_INSTALLED } else { Join-Path $Root "vcpkg_installed\x64-windows" }

# The version is the name of the repository's root file .version_<version>, e.g. .version_0.1.1.
$VersionFiles = @(Get-ChildItem -Force -File (Split-Path -Parent $Root) -Filter ".version_*")
if ($VersionFiles.Count -ne 1) {
    throw "expected one .version_<version> file in the repository root, found: $($VersionFiles.Name -join ', ')"
}
$Version = $VersionFiles[0].Name.Substring(".version_".Length)

function Find-File([string]$Name, [string[]]$Dirs) {
    foreach ($d in $Dirs) {
        $p = Join-Path $d $Name
        if (Test-Path $p) { return $p }
    }
    return $null
}

# Visual C++ runtime DLLs from the newest installed Visual Studio redist folder.
function Find-VcRuntime {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
    if (-not (Test-Path $vswhere)) { return $null }
    $vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (-not $vs) { return $null }
    $crt = Get-ChildItem (Join-Path $vs "VC\Redist\MSVC") -Directory -ErrorAction SilentlyContinue |
        Sort-Object Name -Descending |
        ForEach-Object { Get-ChildItem (Join-Path $_.FullName "x64") -Directory -Filter "Microsoft.VC*.CRT" -ErrorAction SilentlyContinue } |
        Select-Object -First 1
    if ($crt) { return $crt.FullName }
    return $null
}

# Code signing (Authenticode). With WINDOWS_CERT_PFX_BASE64 (a base64 .pfx code-signing
# certificate) and WINDOWS_CERT_PASSWORD, ride.exe, the MSI and the setup exe are signed
# and timestamped. On main and release tags (IDR_SIGN=1) a missing certificate is a
# warning until one is bought; sprint builds are unsigned.
$Pfx = $null
$SignTool = $null
$SignedLabel = "unsigned"
if ($env:WINDOWS_CERT_PFX_BASE64) {
    $SignTool = Get-ChildItem (Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10\bin") -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue |
        Where-Object { $_.DirectoryName -like "*\x64" } | Sort-Object FullName -Descending | Select-Object -First 1
    if (-not $SignTool) { throw "signtool.exe not found (Windows SDK)" }
    $Pfx = Join-Path $env:TEMP ("ride-sign-" + [guid]::NewGuid().ToString("n") + ".pfx")
    [IO.File]::WriteAllBytes($Pfx, [Convert]::FromBase64String($env:WINDOWS_CERT_PFX_BASE64))
    $SignedLabel = "signed"
} elseif ($env:IDR_SIGN -eq "1") {
    # No code-signing certificate yet (it must be bought): warn on main and release
    # builds instead of failing; the packages are signed as soon as the secret exists.
    Write-Host "::warning::WINDOWS_CERT_PFX_BASE64 isn't set: Windows packages are unsigned (see docs/releases/signing.md)"
}
$TimestampUrl = if ($env:WINDOWS_TIMESTAMP_URL) { $env:WINDOWS_TIMESTAMP_URL } else { "http://timestamp.digicert.com" }

function Invoke-Sign([string]$Path) {
    if (-not $Pfx) { return }
    & $SignTool.FullName sign /fd SHA256 /td SHA256 /tr $TimestampUrl /f $Pfx /p $env:WINDOWS_CERT_PASSWORD /d "RIDE" $Path
    if ($LASTEXITCODE -ne 0) { throw "signtool sign failed for $Path ($LASTEXITCODE)" }
    & $SignTool.FullName verify /pa $Path | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "signature on $Path doesn't verify" }
}

$Stage = Join-Path $env:TEMP ("ride-pack-" + [guid]::NewGuid().ToString("n"))
New-Item -ItemType Directory -Path $Stage | Out-Null
try {
    Copy-Item $Exe $Stage

    foreach ($name in @("torrent-rasterbar.dll", "libssl-3-x64.dll", "libcrypto-3-x64.dll")) {
        $p = Find-File $name @($Release, (Join-Path $Vcpkg "bin"))
        if (-not $p) { throw "missing $name (ride.exe can't start without it)" }
        Copy-Item $p $Stage
    }

    # The DLLs being present doesn't prove the exe uses them: a build made without
    # libtorrent (or a stale cached target/) still packages. Ask the staged exe itself.
    $InfoFile = Join-Path $Stage "build-info.txt"
    $proc = Start-Process -FilePath (Join-Path $Stage "ride.exe") -ArgumentList "--build-info" `
        -RedirectStandardOutput $InfoFile -NoNewWindow -Wait -PassThru
    $Info = if (Test-Path $InfoFile) { Get-Content $InfoFile -Raw } else { "" }
    Remove-Item $InfoFile -ErrorAction SilentlyContinue
    if ($proc.ExitCode -ne 0 -or $Info -notmatch "(?m)^torrent=yes\s*$") {
        throw "ride.exe was built without torrent support (--build-info said: '$($Info.Trim())', exit $($proc.ExitCode)). Rebuild with IDR_REQUIRE_LIBTORRENT=1 and the vcpkg tree in place."
    }
    Write-Host "ride.exe --build-info: $($Info.Trim() -replace '\r?\n', ', ')"

    $FfmpegDir = Join-Path $Vcpkg "tools\ffmpeg"
    if (Test-Path (Join-Path $FfmpegDir "ffmpeg.exe")) {
        Get-ChildItem $FfmpegDir -File | Where-Object { $_.Extension -in ".dll", ".exe" } | Copy-Item -Destination $Stage
    } else {
        foreach ($pattern in @("ffmpeg.exe", "ffprobe.exe", "av*.dll", "sw*.dll")) {
            Get-ChildItem $Release -Filter $pattern -ErrorAction SilentlyContinue | Copy-Item -Destination $Stage
        }
    }
    if (-not (Test-Path (Join-Path $Stage "ffmpeg.exe"))) {
        Write-Host "FFmpeg not found; the package will offer Get FFmpeg instead"
    }

    $Crt = Find-VcRuntime
    if ($Crt) {
        foreach ($name in @("msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll")) {
            Copy-Item (Join-Path $Crt $name) $Stage
        }
    } else {
        Write-Host "Visual C++ runtime not found; the package needs the VC++ Redistributable installed"
    }

    Invoke-Sign (Join-Path $Stage "ride.exe")

    Write-Host "packaging:"
    Get-ChildItem $Stage | ForEach-Object { Write-Host ("  {0,10:N0}  {1}" -f $_.Length, $_.Name) }

    $Zip = Join-Path $Release "ride-windows-x64.zip"
    if (Test-Path $Zip) { Remove-Item $Zip }
    Compress-Archive -Path (Join-Path $Stage "*") -DestinationPath $Zip
    Write-Host "wrote $Zip ($SignedLabel ride.exe)"

    $Wix = Get-Command wix -ErrorAction SilentlyContinue
    if ($Wix) {
        # wix needs a .NET runtime. Without an installed one, use the copy inside Visual Studio.
        if (-not $env:DOTNET_ROOT -and -not (Test-Path (Join-Path $env:ProgramFiles "dotnet\host\fxr"))) {
            $Fxr = Get-ChildItem (Join-Path $env:ProgramFiles "Microsoft Visual Studio\*\*\dotnet\*\runtime\host\fxr") -Directory -ErrorAction SilentlyContinue |
                Sort-Object FullName -Descending | Select-Object -First 1
            if ($Fxr) { $env:DOTNET_ROOT = $Fxr.Parent.Parent.FullName }
        }
        $Msi = Join-Path $Release "ride-windows-x64.msi"
        Push-Location $PSScriptRoot
        try {
            & $Wix.Source build "ride.wxs" -arch x64 -d "Version=$Version" -d "SourceDir=$Stage" -o $Msi
            if ($LASTEXITCODE -ne 0) { throw "wix build failed ($LASTEXITCODE)" }
        } finally {
            Pop-Location
        }
        Invoke-Sign $Msi
        Write-Host "wrote $Msi ($SignedLabel)"
    } else {
        Write-Host "wix not on PATH; skipped MSI"
    }

    $Iscc = Get-Command iscc -ErrorAction SilentlyContinue
    $DefaultIscc = Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"
    if (-not $Iscc -and (Test-Path $DefaultIscc)) {
        $Iscc = Get-Command $DefaultIscc
    }
    if ($Iscc) {
        & $Iscc.Source "/DMyAppVersion=$Version" "/DSourceDir=$Stage" (Join-Path $PSScriptRoot "ride.iss")
        if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed ($LASTEXITCODE)" }
        $Setup = Join-Path $Release "ride-setup-windows-x64.exe"
        Invoke-Sign $Setup
        Write-Host "wrote $Setup ($SignedLabel)"
    } else {
        Write-Host "iscc not found; skipped Inno Setup installer"
    }
} finally {
    Remove-Item -Recurse -Force $Stage
    if ($Pfx -and (Test-Path $Pfx)) { Remove-Item -Force $Pfx }
}
