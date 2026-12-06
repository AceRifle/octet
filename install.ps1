# Installs the `octet` command on Windows (64-bit), without the desktop app.
#
# It downloads the newest release of Octet to a temporary folder, lets that
# program set itself up (`octet install --add-to-path`: everything goes into
# your own .octet folder, no administrator rights) and removes the download.
#
#   $env:OCTET_VERSION = 'v1.0.0'   install that release instead of the newest
#   $env:OCTET_TOKEN   = '...'      optional GitHub token (only needed if you
#                                   hit GitHub API rate limits; GH_TOKEN is
#                                   also accepted)
#   $env:OCTET_INSTALL_DRY_RUN = '1'   only say what would be done
#
# Works in Windows PowerShell 5.1 and later. The token is never printed.

& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    # Older Windows PowerShell does not offer TLS 1.2 by itself; GitHub needs it.
    [Net.ServicePointManager]::SecurityProtocol =
        [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $repo = 'AceRifle/octet'
    $asset = 'octet-x86_64-pc-windows-msvc.exe'
    $api = "https://api.github.com/repos/$repo"

    if ($env:OS -ne 'Windows_NT') {
        throw 'This script installs Octet on Windows only. On Linux use install.sh.'
    }
    if (-not [Environment]::Is64BitOperatingSystem) {
        throw 'Octet is built for 64-bit Windows; this computer runs a 32-bit one.'
    }

    $token = $env:OCTET_TOKEN
    if (-not $token) { $token = $env:GH_TOKEN }
    $version = $env:OCTET_VERSION
    if ($version) {
        if (-not $version.StartsWith('v')) { $version = "v$version" }
        $releaseUrl = "$api/releases/tags/$version"
        $wanted = "release $version"
    }
    else {
        $releaseUrl = "$api/releases/latest"
        $wanted = 'the newest release'
    }

    if ($env:OCTET_INSTALL_DRY_RUN -eq '1') {
        Write-Output "Would look up $wanted of $repo at $releaseUrl"
        if ($token) { Write-Output 'Would send your access token with the requests' }
        Write-Output "Would download $asset to a temporary folder and run: $asset install --add-to-path"
        Write-Output 'Nothing was downloaded or changed.'
        return
    }

    $headers = @{ 'User-Agent' = 'octet-install'; 'X-GitHub-Api-Version' = '2022-11-28' }
    if ($token) { $headers['Authorization'] = "Bearer $token" }

    # Say why a request failed, in a sentence, without showing the token.
    function Explain([string]$what, $problem) {
        $status = 0
        $response = $problem.Exception.Response
        if ($response -and $response.StatusCode) { $status = [int]$response.StatusCode }
        if ($status -eq 404) {
            return "$what (answer 404). Check that the release exists in $repo."
        }
        if ($status -in 401, 403) {
            if (-not $token) {
                return "$what (answer $status). GitHub rate-limited the request; try again shortly or set `$env:OCTET_TOKEN."
            }
            return "$what (answer $status). Check that your GitHub token is valid."
        }
        if ($status -eq 0) {
            return "$what`: no answer from GitHub. Check the internet connection and try again."
        }
        return "$what (answer $status)."
    }

    Write-Output "Looking up $wanted of Octet..."
    $headers['Accept'] = 'application/vnd.github+json'
    try {
        $release = Invoke-RestMethod -Uri $releaseUrl -Headers $headers -UseBasicParsing
    }
    catch {
        throw (Explain "Could not find $wanted" $_)
    }
    $file = $release.assets | Where-Object { $_.name -eq $asset } | Select-Object -First 1
    if (-not $file) {
        throw "The release $($release.tag_name) has no file called $asset."
    }

    $folder = Join-Path ([IO.Path]::GetTempPath()) ('octet-install-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $folder | Out-Null
    try {
        $download = Join-Path $folder $asset
        Write-Output "Downloading Octet $($release.tag_name)..."
        # A release file is fetched through its API address, which also
        # works for a private repository.
        $headers['Accept'] = 'application/octet-stream'
        try {
            Invoke-WebRequest -Uri $file.url -Headers $headers -OutFile $download -UseBasicParsing
        }
        catch {
            throw (Explain "Could not download $asset" $_)
        }
        if (-not (Test-Path $download) -or (Get-Item $download).Length -eq 0) {
            throw "The download of $asset is empty."
        }
        & $download install --add-to-path
        if ($LASTEXITCODE -ne 0) {
            throw "Octet's own set-up did not finish (it ended with $LASTEXITCODE)."
        }
    }
    finally {
        Remove-Item -Recurse -Force $folder -ErrorAction SilentlyContinue
    }
}
