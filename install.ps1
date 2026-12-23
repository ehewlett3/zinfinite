# Installs Zinfinite on Windows 10 or 11, for this user only. In PowerShell:
#   irm https://raw.githubusercontent.com/ehewlett3/zinfinite/main/install.ps1 | iex
# Run it again to update. The same variables work as for install.sh: ZINFINITE_BIN, ZINFINITE_VERSION, ZINFINITE_FROM.
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $repo = 'ehewlett3/zinfinite'
    $file = 'zinfinite-x86_64-pc-windows-msvc.zip'
    $bin = if ($env:ZINFINITE_BIN) { $env:ZINFINITE_BIN } else { Join-Path $env:LOCALAPPDATA 'Programs\zinfinite' }
    $from = if ($env:ZINFINITE_FROM) { $env:ZINFINITE_FROM }
        elseif ($env:ZINFINITE_VERSION) { "https://github.com/$repo/releases/download/$env:ZINFINITE_VERSION" }
        else { "https://github.com/$repo/releases/latest/download" }

    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("zinfinite-" + [Guid]::NewGuid())
    New-Item -ItemType Directory $tmp | Out-Null
    try {
        Write-Host "Fetching $file"
        foreach ($f in $file, 'SHA256SUMS') {
            if ($from -like 'http*') { Invoke-WebRequest "$from/$f" -OutFile "$tmp\$f" -UseBasicParsing }
            else { Copy-Item (Join-Path $from $f) "$tmp\$f" }
        }
        $line = Get-Content "$tmp\SHA256SUMS" | Where-Object { ($_ -split '\s+')[1].TrimStart('*') -eq $file }
        $want = if ($line) { ($line -split '\s+')[0] } else { '' }
        $have = (Get-FileHash "$tmp\$file" -Algorithm SHA256).Hash
        if (-not $want -or $want -ne $have) { throw 'The download is damaged (its checksum is wrong). Try again.' }

        Expand-Archive "$tmp\$file" $tmp -Force
        New-Item -ItemType Directory $bin -Force | Out-Null
        try { Copy-Item "$tmp\zinfinite\zinfinite.exe" $bin -Force }
        catch { throw "Could not replace $bin\zinfinite.exe. If the game is open, close it and try again." }

        $path = [Environment]::GetEnvironmentVariable('Path', 'User')
        if (($path -split ';') -notcontains $bin) {
            [Environment]::SetEnvironmentVariable('Path', (@($path, $bin) | Where-Object { $_ }) -join ';', 'User')
        }
        if (($env:Path -split ';') -notcontains $bin) { $env:Path += ";$bin" }
        Write-Host "Installed in $bin. Type zinfinite to play."
    }
    finally { Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue }
}
