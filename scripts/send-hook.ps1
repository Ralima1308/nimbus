# Sends a fake hook event through the relay the way Claude Code does: the
# payload as JSON on nimbus-hook's stdin, the event name as its one argument.
# Nimbus must be running to hear it. Run it from the repository after
# `cargo build --release`:
#
#   powershell -ExecutionPolicy Bypass -File scripts\send-hook.ps1 UserPromptSubmit
#   powershell -ExecutionPolicy Bypass -File scripts\send-hook.ps1 PreToolUse
#   powershell -ExecutionPolicy Bypass -File scripts\send-hook.ps1 Stop
#   powershell -ExecutionPolicy Bypass -File scripts\send-hook.ps1 PermissionRequest
#
# -Json sends a payload of your own instead of the ready one. The relay's exit
# code, how long it took and its reply to the agent go to the console.

param(
  [Parameter(Mandatory = $true, Position = 0)][string]$Event,
  [string]$Json
)

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $PSScriptRoot "..\target" }
$exe = Join-Path $target "release\nimbus-hook.exe"
if (-not (Test-Path $exe)) { throw "Build first: cargo build --release" }

# What Claude Code sends for each event, with the fields Nimbus reads.
$bash = [ordered]@{ command = "cargo test"; description = "Run the tests" }
$ready = @{
  UserPromptSubmit  = [ordered]@{ prompt = "Run the tests" }
  PreToolUse        = [ordered]@{ tool_name = "Bash"; tool_input = $bash }
  Stop              = [ordered]@{ stop_hook_active = $false }
  PermissionRequest = [ordered]@{ tool_name = "Bash"; tool_input = $bash }
}
if (-not $Json) {
  if (-not $ready.Contains($Event)) { throw "No ready payload for $Event; give one with -Json" }
  $payload = [ordered]@{
    session_id = "send-hook-test"
    cwd = (Get-Location).Path
    permission_mode = "default"
    hook_event_name = $Event
  }
  foreach ($key in $ready[$Event].Keys) { $payload[$key] = $ready[$Event][$key] }
  $Json = $payload | ConvertTo-Json -Compress -Depth 5
}

$utf8 = New-Object Text.UTF8Encoding $false
$start = New-Object Diagnostics.ProcessStartInfo $exe
$start.Arguments = $Event
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.RedirectStandardInput = $true
$start.RedirectStandardOutput = $true
$start.StandardOutputEncoding = $utf8

$clock = [Diagnostics.Stopwatch]::StartNew()
$relay = [Diagnostics.Process]::Start($start)
$bytes = $utf8.GetBytes($Json)
$relay.StandardInput.BaseStream.Write($bytes, 0, $bytes.Length)
$relay.StandardInput.Close()
$reply = $relay.StandardOutput.ReadToEnd().Trim()
$relay.WaitForExit()
$clock.Stop()

Write-Output ("{0}: exit {1} in {2} ms" -f $Event, $relay.ExitCode, $clock.ElapsedMilliseconds)
if ($reply) { Write-Output "reply: $reply" } else { Write-Output "reply: none" }
