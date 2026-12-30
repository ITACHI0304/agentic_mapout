# Installs mapout into the current project, at .mapout\bin\mapout.exe.
#
#   (gh api repos/ITACHI0304/agentic_mapout/contents/install.ps1 -H "Accept: application/vnd.github.raw+json" | Out-String) | Invoke-Expression
#
# Set $env:MAPOUT_NO_INIT = 1 first to skip `mapout init`.
# MAPOUT_BASE_URL replaces the release address, for mirrors and tests.

param([switch]$Offline)

& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    # Windows on ARM runs x86_64 programs too.
    if (-not [Environment]::Is64BitOperatingSystem) { throw 'mapout: there is no build for 32-bit Windows' }
    $base = 'https://github.com/ITACHI0304/agentic_mapout/releases/latest/download'
    if ($env:MAPOUT_BASE_URL) { $base = $env:MAPOUT_BASE_URL }
    $archive = 'mapout-x86_64-pc-windows-msvc.tar.gz'

    $root = (Get-Location -PSProvider FileSystem).ProviderPath
    $home_folder = [Environment]::GetFolderPath('UserProfile')
    if ($root.TrimEnd('\') -eq $home_folder.TrimEnd('\') -or $root -eq [IO.Path]::GetPathRoot($root)) {
        throw 'mapout: run this in a project folder'
    }
    $data = Join-Path $root '.mapout'
    $bin = Join-Path $data 'bin'
    $program = Join-Path $bin 'mapout.exe'
    $ignore = Join-Path $data '.gitignore'
    foreach ($path in $data, $bin, $program, $ignore) {
        $item = Get-Item -LiteralPath $path -Force -ErrorAction SilentlyContinue
        if ($item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "mapout: $path is a link"
        }
    }

    $work = Join-Path ([IO.Path]::GetTempPath()) ('mapout-' + [Guid]::NewGuid())
    New-Item -ItemType Directory -Path $work | Out-Null
    try {
        $file = Join-Path $work $archive
        if ($Offline) {
            Copy-Item -LiteralPath (Join-Path $PSScriptRoot $archive) -Destination $file
            Copy-Item -LiteralPath (Join-Path $PSScriptRoot "$archive.sha256") -Destination "$file.sha256"
        } elseif (-not $env:MAPOUT_BASE_URL -and (Get-Command gh -CommandType Application -ErrorAction SilentlyContinue)) {
            & gh release download --repo ITACHI0304/agentic_mapout --pattern $archive --pattern "$archive.sha256" --dir $work
            if ($LASTEXITCODE -ne 0) { throw 'mapout: check GitHub repository access with gh auth status' }
        } else {
            Invoke-WebRequest -UseBasicParsing -Uri "$base/$archive" -OutFile $file
            Invoke-WebRequest -UseBasicParsing -Uri "$base/$archive.sha256" -OutFile "$file.sha256"
        }
        $expected = ((Get-Content -LiteralPath "$file.sha256" -Raw).Trim() -split '\s+')[0]
        $actual = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash
        if ($expected -ne $actual) { throw 'mapout: the download does not match its checksum' }

        # Not the tar of Git, which reads C: as the name of a computer.
        & (Join-Path $env:SystemRoot 'System32\tar.exe') -xzf $file -C $work mapout.exe
        if ($LASTEXITCODE -ne 0) { throw 'mapout: cannot unpack the download' }

        $unpacked = Join-Path $work 'mapout.exe'
        $item = Get-Item -LiteralPath $unpacked -Force
        if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'mapout: invalid executable in archive'
        }
        New-Item -ItemType Directory -Force -Path $bin | Out-Null
        if (-not (Test-Path -LiteralPath $ignore)) { [IO.File]::WriteAllText($ignore, "*`n") }
        # Windows does not replace a running program, but lets it be renamed.
        $old = $null
        if (Test-Path -LiteralPath $program) {
            if (Test-Path -LiteralPath $program -PathType Container) {
                throw 'mapout: the executable path is a directory'
            }
            $old = "$program.$([Guid]::NewGuid()).old"
            Move-Item -LiteralPath $program -Destination $old
        }
        try {
            Move-Item -LiteralPath $unpacked -Destination $program
        }
        catch {
            if ($old -and -not (Test-Path -LiteralPath $program)) {
                Move-Item -LiteralPath $old -Destination $program
            }
            throw
        }
        if ($old) {
            try { Remove-Item -LiteralPath $old -Force }
            catch { Write-Warning "Close running servers before removing $old" }
        }
        Write-Host "Installed $program"
    }
    finally {
        Remove-Item -LiteralPath $work -Recurse -Force
    }

    if (-not $env:MAPOUT_NO_INIT) {
        & $program init
        if ($LASTEXITCODE -ne 0) { throw 'mapout: init failed' }
    }
}
