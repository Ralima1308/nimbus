# Measures the prototype: memory (private working set, what Task Manager's
# Memory column shows) and processor time, per renderer and orb state, and
# the running Coucou the same way for comparison. Run it from the repository
# after `cargo build --release`:
#
#   powershell -ExecutionPolicy Bypass -File scripts\measure.ps1
#
# The table goes to the console and to measurements\<computer>.md.

param(
  [int]$Seconds = 20,
  [string[]]$Renderers = @("skia-software", "software", "femtovg")
)

$exe = Join-Path $PSScriptRoot "..\target\release\nimbus-proto.exe"
if (-not (Test-Path $exe)) { throw "Build first: cargo build --release" }
$cores = [Environment]::ProcessorCount

# The processes' private working set and processor time, summed.
function Sample([int[]]$ids) {
  $mem = 0
  foreach ($id in $ids) {
    $p = Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess = $id" -ErrorAction SilentlyContinue
    if ($p) { $mem += [double]$p.WorkingSetPrivate }
  }
  $cpu = 0
  foreach ($id in $ids) {
    $q = Get-Process -Id $id -ErrorAction SilentlyContinue
    if ($q) { $cpu += $q.TotalProcessorTime.TotalMilliseconds }
  }
  [pscustomobject]@{ MemMB = $mem / 1MB; CpuMs = $cpu }
}

# Memory at the end; processor time over the whole window, as % of one core.
# Not called Measure: that name is the alias of Measure-Object, and an alias wins.
function Measure-Window([int[]]$ids) {
  $a = Sample $ids
  Start-Sleep -Seconds $Seconds
  $b = Sample $ids
  $core = ($b.CpuMs - $a.CpuMs) / ($Seconds * 1000) * 100
  [pscustomobject]@{ MemMB = [math]::Round($b.MemMB, 1); Core = [math]::Round($core, 2); Total = [math]::Round($core / $cores, 2) }
}

$load = (Get-CimInstance Win32_Processor | Measure-Object -Property LoadPercentage -Average).Average
$rows = @()
$runs = @(
  @{ label = "still"; args = @("--state", "still") },
  @{ label = "still, no pointer poll"; args = @("--state", "still", "--no-poll") },
  @{ label = "idle (breathing)"; args = @("--state", "idle") },
  @{ label = "working (arc)"; args = @("--state", "working") },
  @{ label = "waiting (pulse)"; args = @("--state", "waiting") },
  @{ label = "open, waiting"; args = @("--state", "waiting", "--open") }
)
foreach ($renderer in $Renderers) {
  $env:SLINT_BACKEND = "winit-$renderer"
  foreach ($run in $runs) {
    $p = Start-Process -FilePath $exe -ArgumentList $run.args -PassThru
    Start-Sleep -Seconds 3
    $m = Measure-Window @($p.Id)
    Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
    $rows += [pscustomobject]@{ What = "Nimbus $renderer"; State = $run.label; MemMB = $m.MemMB; Core = $m.Core; Total = $m.Total }
    Write-Host ("{0,-24} {1,-24} {2,7} MB {3,6} % core" -f "Nimbus $renderer", $run.label, $m.MemMB, $m.Core)
    Start-Sleep -Milliseconds 500
  }
}
Remove-Item Env:\SLINT_BACKEND -ErrorAction SilentlyContinue

# Coucou, if it runs: coucou.exe and every WebView2 process under it.
$coucou = Get-Process coucou -ErrorAction SilentlyContinue | Select-Object -First 1
if ($coucou) {
  $all = Get-CimInstance Win32_Process
  $ids = @($coucou.Id)
  do {
    $more = $all | Where-Object { $ids -contains $_.ParentProcessId -and $ids -notcontains $_.ProcessId } | ForEach-Object { $_.ProcessId }
    $ids += $more
  } while ($more)
  $m = Measure-Window $ids
  $rows += [pscustomobject]@{ What = "Coucou ($($ids.Count) processes)"; State = "as it runs"; MemMB = $m.MemMB; Core = $m.Core; Total = $m.Total }
  Write-Host ("{0,-24} {1,-24} {2,7} MB {3,6} % core" -f "Coucou", "as it runs", $m.MemMB, $m.Core)
}

$cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name.Trim()
$lines = @(
  "# Measurements: $env:COMPUTERNAME",
  "",
  "$(Get-Date -Format 'yyyy-MM-dd HH:mm'), $cpu, $cores logical cores, $Seconds s per row, processor load at the start $load %.",
  "",
  "| What | State | Memory (private WS) | % of one core | % of the CPU |",
  "|---|---|---|---|---|"
)
$lines += $rows | ForEach-Object { "| $($_.What) | $($_.State) | $($_.MemMB) MB | $($_.Core) | $($_.Total) |" }
$dir = Join-Path $PSScriptRoot "..\measurements"
New-Item -ItemType Directory -Force $dir | Out-Null
$file = Join-Path $dir "$env:COMPUTERNAME.md"
[IO.File]::WriteAllLines($file, [string[]]$lines)
"Saved to $file"
