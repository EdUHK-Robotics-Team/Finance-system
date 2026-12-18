# 在 Windows 上实际安装、重装、卸载，确认文件齐全且卸载后不留东西。会改动这台电脑，只在 CI 里运行。
param([Parameter(Mandatory)][string]$Msi)
$ErrorActionPreference = "Stop"
$out = New-Item -ItemType Directory -Force "msi-test"
$parent = Join-Path $env:RUNNER_TEMP "安装 位置"
$app = Join-Path $parent "EdUHK Robotics Finance"
$link = Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs\EdUHK Robotics Finance.lnk"
$data = Join-Path $env:LOCALAPPDATA "EdUHK-Robotics-Finance"
$key = "HKLM:\Software\EdUHK Robotics Finance"

function Msi($name, $arguments) {
    $p = Start-Process msiexec -ArgumentList "$arguments /qn /norestart /l*v `"$out\$name.log`"" -Wait -PassThru
    if ($p.ExitCode -ne 0) { Get-Content "$out\$name.log" -Tail 60; throw "$name 失败：$($p.ExitCode)" }
}
function Check($ok, $what) { if (-not $ok) { throw "不符合预期：$what" } }

# 安装界面能正常打开，并留一张截图
$ui = Start-Process msiexec -ArgumentList "/i `"$Msi`"" -PassThru
$title = ""
foreach ($i in 1..60) { Start-Sleep 1; $ui.Refresh(); $title = $ui.MainWindowTitle; if ($title -like "安装 EdUHK*") { break } }
Start-Sleep 2
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
# 截图只供人工查看，截不到不算安装包有问题
try {
    [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $bmp.Save("$out\setup.png")
} catch { Write-Warning "没有截到图：$_" }
Stop-Process $ui -Force
Check ($title -like "安装 EdUHK*") "安装界面没有出现，窗口标题是“$title”"

Msi "install" "/i `"$Msi`" PARENTDIR=`"$parent`""
Check ((Get-ChildItem $parent).Count -eq 1) "只应在所选位置建立一个文件夹"
Check ((Get-ChildItem $app).Count -eq 3) "程序文件夹里应有三个文件"
Check (Test-Path $link) "开始菜单快捷方式"
& "$app\eduhk-finance-cli.exe" guide | Out-Null
Check ($LASTEXITCODE -eq 0) "命令行工具能运行"
Check (-not (Test-Path $data)) "用户选择之前不能建立资料文件夹"

# 再装一次等于修复或同版本覆盖，文件必须还在，并沿用原来的位置
Msi "again" "/i `"$Msi`" REINSTALL=ALL"
Check ((Get-ChildItem $app).Count -eq 3) "重装后文件还在"

Msi "uninstall" "/x `"$Msi`""
Check (-not (Test-Path $app)) "卸载后程序文件夹应删除"
Check (-not (Test-Path $link)) "卸载后快捷方式应删除"
Check (-not (Test-Path $key)) "卸载后注册表项应删除"
"安装、重装、卸载全部正常"
