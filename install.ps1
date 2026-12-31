# Installs mapout once per user in .local\bin. Use -Local for a single project.
#
#   & ([scriptblock]::Create((Invoke-RestMethod 'https://raw.githubusercontent.com/ITACHI0304/agentic_mapout/main/install.ps1')))
#
# Set $env:MAPOUT_NO_INIT = 1 first to skip `mapout init`.
# MAPOUT_BASE_URL replaces the release address, for mirrors and tests.

param([switch]$Offline, [switch]$NoInit, [switch]$Local)

& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    # Windows on ARM runs x86_64 programs too.
    if (-not [Environment]::Is64BitOperatingSystem) { throw 'mapout: there is no build for 32-bit Windows' }
    $base = 'https://github.com/ITACHI0304/agentic_mapout/releases/latest/download'
    if ($env:MAPOUT_BASE_URL) { $base = $env:MAPOUT_BASE_URL }
    $archive = 'mapout-x86_64-pc-windows-msvc.tar.gz'

    $home_folder = $env:USERPROFILE
    if (-not $home_folder -or -not [IO.Path]::IsPathRooted($home_folder) -or
        $home_folder.TrimEnd('\') -eq [IO.Path]::GetPathRoot($home_folder).TrimEnd('\')) {
        throw 'mapout: USERPROFILE must be a user folder'
    }
    if ($Local) {
        $root = (Get-Location -PSProvider FileSystem).ProviderPath
        if ($root.TrimEnd('\') -eq $home_folder.TrimEnd('\') -or $root -eq [IO.Path]::GetPathRoot($root)) {
            throw 'mapout: run -Local in a project folder'
        }
        $data = Join-Path $root '.mapout'
    } else {
        $data = Join-Path $home_folder '.local'
    }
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
        if ($Local -and -not (Test-Path -LiteralPath $ignore)) { [IO.File]::WriteAllText($ignore, "*`n") }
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

    & $program --version
    if ($LASTEXITCODE -ne 0) { throw 'mapout: cannot run the installed executable' }
    if (-not $NoInit -and -not $env:MAPOUT_NO_INIT) {
        if ($Local) {
            & $program init
        } else {
            & $program init --global
        }
        if ($LASTEXITCODE -ne 0) { throw "mapout: setup incomplete. Run & '$program' doctor" }
    }
    if ($Local) {
        Write-Host 'Try .\.mapout\bin\mapout.exe map --limit 400'
    } else {
        Write-Host 'In a project, try & "$env:USERPROFILE\.local\bin\mapout.exe" map --limit 400'
    }
}
