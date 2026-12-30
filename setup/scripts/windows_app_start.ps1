# Creates an app, builds it for Windows, and checks that its window opens,
# takes another size, and closes. Its runner comes from the CLI's template,
# which no other check starts.
$ErrorActionPreference = 'Stop'
$sdk = (Get-Location).Path
$cli = (Resolve-Path 'target/debug/leptoskit.exe').Path
$place = Join-Path $env:RUNNER_TEMP 'windows-app-start'
Remove-Item -Recurse -Force $place -ErrorAction SilentlyContinue
New-Item -ItemType Directory $place | Out-Null
$env:CARGO_TARGET_DIR = Join-Path $sdk 'target/windows-app-start'

Add-Type -Namespace Native -Name Window -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr window, int x, int y, int width, int height, bool repaint);
'@

Push-Location $place
try {
    & $cli new starts --sdk-path $sdk
    if ($LASTEXITCODE -ne 0) { throw 'leptoskit new failed' }
    Set-Location starts
    & $cli build --platform windows
    if ($LASTEXITCODE -ne 0) { throw 'leptoskit build failed' }

    $errors = Join-Path $place 'errors.txt'
    $app = Start-Process '.leptoskit/windows/app/starts.exe' -PassThru -RedirectStandardError $errors
    # Reading the handle here keeps the exit code readable once the app ends.
    $null = $app.Handle

    function Stop-Broken($what) {
        Get-Content $errors
        Stop-Process -Id $app.Id -ErrorAction SilentlyContinue
        throw "The app $what (exit code $($app.ExitCode))"
    }

    for ($tries = 0; $app.MainWindowHandle -eq 0; $tries++) {
        if ($app.HasExited) { Stop-Broken 'ended before its window opened' }
        if ($tries -eq 120) { Stop-Broken 'opened no window within a minute' }
        Start-Sleep -Milliseconds 500
        $app.Refresh()
    }

    foreach ($size in @(@(700, 500), @(420, 640))) {
        if (-not [Native.Window]::MoveWindow($app.MainWindowHandle, 20, 20, $size[0], $size[1], $true)) {
            Stop-Broken 'took no new size'
        }
        Start-Sleep -Seconds 1
        if ($app.HasExited) { Stop-Broken "ended at $($size -join ' x ')" }
    }

    $null = $app.CloseMainWindow()
    if (-not $app.WaitForExit(20000)) { Stop-Broken 'stayed open after its window was closed' }
    if ($app.ExitCode -ne 0) { Stop-Broken 'failed while it closed' }
    Write-Host 'The app opened, took two sizes, and closed.'
} finally {
    Pop-Location
    Remove-Item -Recurse -Force $place -ErrorAction SilentlyContinue
}
