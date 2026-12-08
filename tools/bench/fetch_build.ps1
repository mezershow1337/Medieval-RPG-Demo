# Скачать артефакт сборки Windows из GitHub Actions несколькими потоками и распаковать.
# GitHub отдаёт один поток примерно по 0,5 МБ/с, поэтому качаем 12 кусками сразу.
# По умолчанию — только MedievalRPG.exe (артефакт MedievalRPG-exe); -Name MedievalRPG-windows — весь архив.
#   pwsh -NoProfile -ExecutionPolicy Bypass -File fetch_build.ps1 -RunId <номер запуска> -Out <папка>
param(
  [Parameter(Mandatory = $true)] [string]$RunId,
  [Parameter(Mandatory = $true)] [string]$Out,
  [string]$Repo = 'mezershow1337/medieval-rpg-demo',
  [string]$Name = 'MedievalRPG-exe',
  [int]$Parts = 12
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$token = (gh auth token).Trim()
$h = @{ Authorization = "Bearer $token"; 'User-Agent' = 'bench'; Accept = 'application/vnd.github+json' }
$arts = Invoke-RestMethod -Headers $h "https://api.github.com/repos/$Repo/actions/runs/$RunId/artifacts"
$art = $arts.artifacts | Where-Object { -not $_.expired -and $_.name -eq $Name } | Select-Object -First 1
if (-not $art) { throw "У запуска $RunId нет артефакта $Name" }
$size = [int64]$art.size_in_bytes
"Артефакт $($art.name): $([math]::Round($size / 1MB)) МБ"
# Адрес архива: API отвечает переадресацией на временную ссылку (без токена).
$loc = (& curl.exe -s -D - -o NUL -H "Authorization: Bearer $token" -H "User-Agent: bench" "https://api.github.com/repos/$Repo/actions/artifacts/$($art.id)/zip" | Select-String '^[Ll]ocation:\s*(\S+)').Matches[0].Groups[1].Value
if (-not $loc) { throw 'Нет ссылки на архив' }
$tmp = Join-Path $Out '_parts'; New-Item -ItemType Directory -Force $tmp | Out-Null
$step = [math]::Ceiling($size / $Parts)
$procs = @()
for ($i = 0; $i -lt $Parts; $i++) {
  $a = [int64]$i * $step; $b = [math]::Min($size - 1, $a + $step - 1)
  if ($a -gt $b) { break }
  $procs += Start-Process -FilePath curl.exe -ArgumentList @('-s', '--retry', '5', '--retry-all-errors', '-r', "$a-$b", '-o', (Join-Path $tmp "p$i"), "`"$loc`"") -PassThru -WindowStyle Hidden
}
$t0 = Get-Date
while (($procs | Where-Object { -not $_.HasExited }).Count -gt 0) {
  Start-Sleep 5
  $got = (Get-ChildItem $tmp -File | Measure-Object Length -Sum).Sum
  "{0:N0} с: {1:N0} из {2:N0} МБ" -f ((Get-Date) - $t0).TotalSeconds, ($got / 1MB), ($size / 1MB)
}
$zip = Join-Path $Out 'build.zip'
$fs = [System.IO.File]::Create($zip)
for ($i = 0; $i -lt $procs.Count; $i++) { $bytes = [System.IO.File]::ReadAllBytes((Join-Path $tmp "p$i")); $fs.Write($bytes, 0, $bytes.Length) }
$fs.Close()
$len = (Get-Item $zip).Length
if ($len -ne $size) { throw "Размер архива $len, ожидался $size — скачайте заново" }
Remove-Item -Recurse -Force $tmp
Expand-Archive -Force $zip (Join-Path $Out 'unzipped')
"Готово: $(Join-Path $Out 'unzipped')"
