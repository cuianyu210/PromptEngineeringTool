param([switch]$Offline, [switch]$NoLocked)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$names = @('CARGO_TARGET_DIR', 'NO_PROXY', 'HTTP_PROXY', 'HTTPS_PROXY', 'ALL_PROXY')
$before = @{}
foreach ($name in $names) { $before[$name] = [Environment]::GetEnvironmentVariable($name, 'Process') }
$result = 1
try {
    $env:CARGO_TARGET_DIR = Join-Path $root 'target'
    $env:NO_PROXY = '127.0.0.1,localhost,::1'
    $env:HTTP_PROXY = ''
    $env:HTTPS_PROXY = ''
    $env:ALL_PROXY = ''
    $logs = Join-Path $root '.delivery'
    New-Item -ItemType Directory -Force -Path $logs | Out-Null
    $cargoArgs = @('test', '--manifest-path', (Join-Path $root 'Cargo.toml'))
    if (-not $NoLocked -and (Test-Path -LiteralPath (Join-Path $root 'Cargo.lock'))) { $cargoArgs += '--locked' }
    if ($Offline) { $cargoArgs += '--offline' }
    $cargoArgs += @('--', '--test-threads=4')
    $cargoPath = (Get-Command cargo -CommandType Application -ErrorAction Stop).Source
    $start = New-Object System.Diagnostics.ProcessStartInfo
    $start.FileName = $cargoPath
    # Arguments contain only fixed flags and a Windows file path (no quotes).
    # Quoting each one also supports repository paths containing spaces.
    $start.Arguments = ($cargoArgs | ForEach-Object {
        if ($_.Contains('"')) { throw 'Unexpected quote in Cargo argument' }
        '"' + $_ + '"'
    }) -join ' '
    $start.WorkingDirectory = $root
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.StandardOutputEncoding = New-Object System.Text.UTF8Encoding($false)
    $start.StandardErrorEncoding = New-Object System.Text.UTF8Encoding($false)
    $process = New-Object System.Diagnostics.Process
    $process.StartInfo = $start
    try {
        $null = $process.Start()
        # Drain both pipes concurrently to avoid deadlock on long build output.
        # Native stderr is ordinary text, not a PowerShell NativeCommandError.
        $stdoutTask = $process.StandardOutput.ReadToEndAsync()
        $stderrTask = $process.StandardError.ReadToEndAsync()
        $process.WaitForExit()
        $stdout = $stdoutTask.GetAwaiter().GetResult()
        $stderr = $stderrTask.GetAwaiter().GetResult()
        $result = $process.ExitCode
    } finally {
        $process.Dispose()
    }
    [IO.File]::WriteAllText((Join-Path $logs 'latest-stdout.log'), $stdout, $start.StandardOutputEncoding)
    [IO.File]::WriteAllText((Join-Path $logs 'latest-stderr.log'), $stderr, $start.StandardErrorEncoding)
    $combined = "=== Cargo stderr ===`n$stderr`n=== Cargo stdout ===`n$stdout"
    [IO.File]::WriteAllText((Join-Path $logs 'latest-test.log'), $combined, $start.StandardOutputEncoding)
    Write-Output $combined
    @("UTC=$([DateTime]::UtcNow.ToString('o'))", "COMMAND=cargo $($cargoArgs -join ' ')", "EXIT_CODE=$result") | Set-Content -LiteralPath (Join-Path $logs 'latest-test-status.txt') -Encoding utf8
} finally {
    foreach ($name in $names) { [Environment]::SetEnvironmentVariable($name, $before[$name], 'Process') }
}
exit $result
