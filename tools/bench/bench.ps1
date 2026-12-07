# Замер FPS отдельной копией игры. Сохранения и настройки основной игры не трогаются:
# свои settings.txt (в папке копии), MRPG_DATA_DIR (профиль и мир) и MRPG_SAVE=off.
# Окно открывается без фокуса и без захвата мыши (MRPG_BACKGROUND=1), звук выключен.
# Сторож памяти: если частная память игры превысит -MaxPrivateMB (по умолчанию 10 ГБ),
# игра закрывается сразу — ПК не уходит в подкачку. Ход памяти — в mem_watch.txt:
# частная память процесса и видеопамять по счётчикам Windows (игра и вся видеокарта).
#   pwsh -ExecutionPolicy Bypass -File bench.ps1 -Game <папка с MedievalRPG.exe> -Out <папка результатов> -Preset medium [-Vars "MRPG_LOD=0;MRPG_OCCLUSION=0"]
# «Как было» до ускорения мелочи: -Vars "MRPG_LOD=0;MRPG_DETAIL_CELL=0;MRPG_OCCLUSION=0;MRPG_SURF_ALL=1;MRPG_POM_FIXED=1;WGPU_VALIDATION_INDIRECT_CALL=1"
# Версия 3: gpu-check.txt игры не удаляется (как у обычного запуска: способ рисования уже
# известен), переменные окружения для вариантов замера — через -Vars.
param(
  [Parameter(Mandatory = $true)] [string]$Game,
  [Parameter(Mandatory = $true)] [string]$Out,
  [ValidateSet('low', 'medium', 'high', 'ultra')] [string]$Preset = 'medium',
  [string]$Tour = (Join-Path $PSScriptRoot 'tour.txt'),
  [int]$TimeoutSec = 480,
  [int]$MaxPrivateMB = 10240,
  [string]$Vars = '',
  # Масштаб рендера, % (0 — как у пресета): для замера, упирается ли кадр в заливку пикселей.
  [int]$Scale = 0
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$v = @{ low = @(200, 1, 0, 0, 0, 75); medium = @(350, 2, 1, 1, 1, 100); high = @(600, 3, 1, 2, 2, 100); ultra = @(1000, 3, 1, 3, 2, 100) }[$Preset]
if ($Scale -gt 0) { $v[5] = $Scale }
$settings = "draw_distance = $($v[0])`nshadows = $($v[1])`nwater = $($v[2])`neffects = $($v[3])`ntextures = $($v[4])`nrender_scale = $($v[5])`nvsync = нет`nwindow_mode = 0`nshow_fps = нет`nfar_land = да`nminimap = да`nvolume = 0`nmusic = 0`nsfx = 0`nambient = 0`ngpu = auto`n"
[System.IO.File]::WriteAllText((Join-Path $Game 'settings.txt'), $settings, (New-Object System.Text.UTF8Encoding($false)))
foreach ($f in 'perf.txt', 'perf-prev.txt', 'log.txt', 'mem.txt', 'vram.txt') { Remove-Item -ErrorAction SilentlyContinue (Join-Path $Game $f) }
$data = Join-Path $Out 'data'; New-Item -ItemType Directory -Force $data | Out-Null
$shots = Join-Path $Out 'shots'; New-Item -ItemType Directory -Force $shots | Out-Null
$env:MRPG_BACKGROUND = '1'
$env:MRPG_DATA_DIR = $data
$env:MRPG_SAVE = 'off'
$env:MRPG_LOADING = '0'
$env:MRPG_CAM = '@agora,-8,1.7,6'
$env:MRPG_TOUR = "@$Tour"
$env:MRPG_TOUR_DIR = $shots
$env:MRPG_TOUR_WAIT = '25'
$env:MRPG_TOUR_FRAMES = '900'
$env:MRPG_TOUR_NEXT = '600'
# Варианты замера: "ИМЯ=значение;ИМЯ2=значение2" (пустое значение — убрать переменную).
# Сначала убираем переменные прошлых вариантов, если скрипт запускали в той же оболочке.
foreach ($k in 'MRPG_OCCLUSION', 'MRPG_DETAIL_CELL', 'MRPG_NOCPUCULL', 'MRPG_LOD', 'MRPG_LOD_FORCE', 'MRPG_SURF_ALL', 'MRPG_POM_FIXED', 'WGPU_VALIDATION_INDIRECT_CALL', 'WGPU_BACKEND') { Remove-Item -ErrorAction SilentlyContinue "Env:$k" }
$envNote = @()
foreach ($pair in ($Vars -split ';')) {
  $pair = $pair.Trim()
  if ($pair -eq '') { continue }
  $k, $val = $pair -split '=', 2
  if ([string]::IsNullOrEmpty($val)) { Remove-Item -ErrorAction SilentlyContinue "Env:$k" } else { Set-Item -Path "Env:$k" -Value $val }
  $envNote += "$k=$val"
}
"env: $($envNote -join '; ')" | Out-File (Join-Path $Out 'env.txt')

# Видеопамять по счётчикам Windows (имена классов CIM не зависят от языка Windows):
# выделенная память видеокарты у процесса игры и у всей видеокарты (с другими программами).
function Get-GpuMB([int]$procId) {
  try {
    $d = (Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -ErrorAction Stop | Where-Object { $_.Name -like "pid_${procId}_*" } | Measure-Object -Property DedicatedUsage -Sum).Sum
    $a = (Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUAdapterMemory -ErrorAction Stop | Measure-Object -Property DedicatedUsage -Sum).Sum
    return @([int]($d / 1MB), [int]($a / 1MB))
  } catch { return @(-1, -1) }
}

$t0 = Get-Date
$p = Start-Process -FilePath (Join-Path $Game 'MedievalRPG.exe') -ArgumentList 'host', '5000', '--perf' -WorkingDirectory $Game -PassThru
$watch = Join-Path $Out 'mem_watch.txt'
"t_s`tprivate_MB`tworking_MB`tgpu_game_MB`tgpu_total_MB" | Out-File $watch
$peak = 0; $peakGpu = 0; $peakGpuTotal = 0
$deadline = $t0.AddSeconds($TimeoutSec)
while (-not $p.HasExited) {
  Start-Sleep -Milliseconds 1000
  try { $p.Refresh(); $priv = [int]($p.PrivateMemorySize64 / 1MB); $ws = [int]($p.WorkingSet64 / 1MB) } catch { break }
  if ($priv -gt $peak) { $peak = $priv }
  $g = Get-GpuMB $p.Id
  if ($g[0] -gt $peakGpu) { $peakGpu = $g[0] }
  if ($g[1] -gt $peakGpuTotal) { $peakGpuTotal = $g[1] }
  "{0:N0}`t{1}`t{2}`t{3}`t{4}" -f ((Get-Date) - $t0).TotalSeconds, $priv, $ws, $g[0], $g[1] | Add-Content $watch
  if ($priv -gt $MaxPrivateMB) {
    Stop-Process -Id $p.Id -Force
    "KILLED: private $priv MB > $MaxPrivateMB MB" | Out-File (Join-Path $Out 'killed.txt')
    break
  }
  if ((Get-Date) -gt $deadline) {
    Stop-Process -Id $p.Id -Force
    'TIMEOUT' | Out-File (Join-Path $Out 'timeout.txt')
    break
  }
}
"peak private MB: $peak`npeak GPU dedicated, game MB: $peakGpu`npeak GPU dedicated, whole card MB: $peakGpuTotal" | Out-File (Join-Path $Out 'peak.txt')
"seconds: {0:N0}" -f ((Get-Date) - $t0).TotalSeconds | Out-File (Join-Path $Out 'duration.txt')
foreach ($f in 'perf.txt', 'perf-prev.txt', 'log.txt', 'settings.txt', 'mem.txt', 'vram.txt', 'gpu-check.txt') { Copy-Item -ErrorAction SilentlyContinue (Join-Path $Game $f) $Out }
Get-Content (Join-Path $Out 'peak.txt')
Get-Content (Join-Path $Out 'perf.txt') -ErrorAction SilentlyContinue | Select-String 'FPS'
