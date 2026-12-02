param([IO.BinaryReader] $InputReader)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$OutputEncoding = [Console]::OutputEncoding
$env:DOTNET_NOLOGO = '1'
$env:DOTNET_CLI_UI_LANGUAGE = 'en-US'
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
$env:VSLANG = '1033'

function Read-Header {
    $length = $InputReader.ReadInt32()
    if ($length -le 0 -or $length -gt 65536) { throw 'Invalid build header.' }
    $bytes = $InputReader.ReadBytes($length)
    if ($bytes.Length -ne $length) { throw 'Incomplete build header.' }
    [Text.Encoding]::UTF8.GetString($bytes) | ConvertFrom-Json
}

function Write-Record([string] $kind, [string] $value) {
    [Console]::WriteLine(([string][char]30 + 'KworkBuild ' + $job.id + ' ' + $kind + ' ' + $value))
}

function Find-MSBuild([bool] $native) {
    $installer = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    if (-not (Test-Path -LiteralPath $installer -PathType Leaf)) { throw 'Visual Studio Installer (vswhere.exe) was not found.' }
    $requirements = @('Microsoft.Component.MSBuild')
    if ($native) { $requirements += 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64' }
    $installation = & $installer -latest -products '*' -requires @requirements -property installationPath | Select-Object -First 1
    if (-not $installation) { throw 'A Visual Studio installation with the selected MSBuild tools was not found.' }
    foreach ($path in @('MSBuild/Current/Bin/amd64/MSBuild.exe', 'MSBuild/Current/Bin/MSBuild.exe')) {
        $candidate = Join-Path $installation $path
        if (Test-Path -LiteralPath $candidate -PathType Leaf) { return $candidate }
    }
    throw 'MSBuild.exe is missing from the Visual Studio installation.'
}

function Find-Dotnet {
    $managed = Join-Path $env:LOCALAPPDATA 'Kwork/toolchains/dotnet/dotnet.exe'
    if (Test-Path -LiteralPath $managed -PathType Leaf) { return $managed }
    $command = Get-Command dotnet.exe -ErrorAction SilentlyContinue
    if ($command) { return $command.Source }
    throw 'The .NET SDK was not found on the Windows build host.'
}

$job = Read-Header
if ($job.id -notmatch '^[0-9a-f]{32}$' -or $job.archiveLength -le 0 -or $job.archiveLength -gt 1GB) { throw 'Invalid Windows build request.' }
if ($job.project -match '^[\\/]|:|(?:^|[\\/])\.\.(?:[\\/]|$)') { throw 'The project path must be relative to the workspace.' }
$work = Join-Path ([IO.Path]::GetTempPath()) ('kwrok-build-' + $job.id)
if (Test-Path -LiteralPath $work) { throw 'The Windows build directory already exists.' }
[void][IO.Directory]::CreateDirectory($work)
$exitCode = 1
try {
    $upload = Join-Path $work 'workspace.zip'
    $file = [IO.File]::Open($upload, [IO.FileMode]::CreateNew)
    try {
        $left = [long]$job.archiveLength
        $buffer = New-Object byte[] 65536
        while ($left -gt 0) {
            $read = $InputReader.Read($buffer, 0, [int][Math]::Min($left, $buffer.Length))
            if ($read -eq 0) { throw 'The workspace upload was interrupted.' }
            $file.Write($buffer, 0, $read)
            $left -= $read
        }
    } finally { $file.Dispose() }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $source = Join-Path $work 'workspace'
    [IO.Compression.ZipFile]::ExtractToDirectory($upload, $source)
    $project = Join-Path $source $job.project
    if (-not (Test-Path -LiteralPath $project -PathType Leaf)) { throw 'The selected project is missing from the workspace snapshot.' }
    $out = Join-Path $work 'output'
    [void][IO.Directory]::CreateDirectory($out)
    Write-Record 'root' $source
    [Console]::WriteLine(('Build host: ' + $env:COMPUTERNAME))
    Push-Location -LiteralPath $source
    try {
        if ($job.tool -eq 'dotnet') {
            $tool = Find-Dotnet
            $arguments = @('build', $project, '--configuration', $job.configuration, '--artifacts-path', $out, '--tl:off', '--nologo')
            $artifactSource = Join-Path $out 'bin'
        } elseif ($job.tool -eq 'msbuild') {
            $native = $project.EndsWith('.vcxproj', [StringComparison]::OrdinalIgnoreCase)
            if (-not $native -and $project -match '\.slnx?$') {
                $native = [IO.File]::ReadAllText($project) -match '\.vcxproj\b'
            }
            $tool = Find-MSBuild $native
            $arguments = @($project, '-restore', '-nologo', '-verbosity:minimal', '-nodeReuse:false',
                ('-property:Configuration=' + $job.configuration), ('-property:OutDir=' + $out + '/'))
            $artifactSource = $out
        } else { throw 'Unknown Windows build tool.' }
        if ($job.platform) {
            $arguments += ('-property:Platform=' + $job.platform)
        }
        [Console]::WriteLine(('Build tool: ' + $tool))
        & $tool @arguments
        $exitCode = $LASTEXITCODE
    } finally { Pop-Location }

    if ($exitCode -eq 0 -and (Test-Path -LiteralPath $artifactSource -PathType Container) -and
        (Get-ChildItem -LiteralPath $artifactSource -File -Recurse | Select-Object -First 1)) {
        $archive = Join-Path $work 'artifacts.zip'
        [IO.Compression.ZipFile]::CreateFromDirectory($artifactSource, $archive)
        $stream = [IO.File]::OpenRead($archive)
        try {
            Write-Record 'archive' ([string]$stream.Length)
            $chunk = New-Object byte[] 24576
            while (($read = $stream.Read($chunk, 0, $chunk.Length)) -gt 0) {
                Write-Record 'data' ([Convert]::ToBase64String($chunk, 0, $read))
            }
        } finally { $stream.Dispose() }
    }
    Write-Record 'finished' ([string]$exitCode)
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    $exitCode = 1
} finally {
    try { [IO.Directory]::Delete($work, $true) }
    catch { [Console]::Error.WriteLine('Temporary build directory cleanup failed: ' + $_.Exception.Message) }
}
exit $exitCode
