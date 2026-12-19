# 在 Windows 上实际安装、重装、卸载，确认文件齐全且卸载后不留东西。会改动这台电脑，只在 CI 里运行。
param([Parameter(Mandatory)][string]$Msi)
$ErrorActionPreference = "Stop"
$out = New-Item -ItemType Directory -Force "msi-test"
$parent = Join-Path $env:RUNNER_TEMP "安装 位置"
$app = Join-Path $parent "EdUHK Robotics Finance"
$link = Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs\EdUHK Robotics Finance.lnk"
$desktop = Join-Path ([Environment]::GetFolderPath('DesktopDirectory')) 'EdUHK Robotics Finance.lnk'
$data = Join-Path $env:LOCALAPPDATA "EdUHK-Robotics-Finance"
$key = "HKLM:\Software\EdUHK Robotics Finance"

function Msi($name, $arguments) {
    $p = Start-Process msiexec -ArgumentList "$arguments /qn /norestart /l*v `"$out\$name.log`"" -Wait -PassThru
    if ($p.ExitCode -ne 0) { Get-Content "$out\$name.log" -Tail 60; throw "$name 失败：$($p.ExitCode)" }
}
function Check($ok, $what) { if (-not $ok) { throw "不符合预期：$what" } }

Check (-not (Test-Path -LiteralPath $desktop)) "测试机桌面已有同名文件，不能继续测试"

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
Check ((Get-ChildItem $app).Count -eq 4) "程序文件夹里应有四个文件"
Check (Test-Path $link) "开始菜单快捷方式"
Check (-not (Test-Path -LiteralPath $desktop)) "静默安装不应创建桌面快捷方式"
Check (-not (Get-Process -Name eduhk-finance -ErrorAction SilentlyContinue)) "静默安装不应启动应用"
& "$app\eduhk-finance-cli.exe" guide | Out-Null
Check ($LASTEXITCODE -eq 0) "命令行工具能运行"
Check (-not (Test-Path $data)) "用户选择之前不能建立资料文件夹"

# 再装一次等于修复或同版本覆盖，文件必须还在，并沿用原来的位置
Msi "again" "/i `"$Msi`" REINSTALL=ALL"
Check ((Get-ChildItem $app).Count -eq 4) "重装后文件还在"

Check (-not (Test-Path -LiteralPath $desktop)) "修复不应创建桌面快捷方式"

# 独立调用完成页的快捷方式动作。无需模拟鼠标或在 CI 上启动图形客户端。
$installer = New-Object -ComObject WindowsInstaller.Installer
$session = $installer.OpenPackage($Msi, 0)
try {
    [void]$session.DoAction("CreateDesktopLink")
    Check (Test-Path -LiteralPath $desktop) "勾选后应当创建桌面快捷方式"
    Check ((Get-FileHash -LiteralPath $link).Hash -eq (Get-FileHash -LiteralPath $desktop).Hash) "桌面入口与开始菜单应一致"
} finally {
    [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($session)
    [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($installer)
}

# 客户端的一键更新：同一个脚本，装完要重新打开程序。这里用标记文件代替客户端。
$mark = Join-Path $env:TEMP "finance-reopened.txt"
$fake = Join-Path $env:TEMP "finance reopen.cmd"
Remove-Item $mark -ErrorAction SilentlyContinue
Set-Content -Path $fake -Value "@echo ok> `"$mark`"" -Encoding ascii
$env:FINANCE_PID = "999999"; $env:FINANCE_MSI = (Resolve-Path $Msi).Path; $env:FINANCE_EXE = $fake
& "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command (Get-Content -Raw -Encoding UTF8 (Join-Path $PSScriptRoot "update.ps1"))
Check ($LASTEXITCODE -eq 0) "一键更新应成功"
Check ((Get-ChildItem $app).Count -eq 4) "一键更新后文件还在"
for ($i = 0; $i -lt 50 -and -not (Test-Path $mark); $i++) { Start-Sleep -Milliseconds 200 }
Check (Test-Path $mark) "一键更新后应重新打开程序"
Remove-Item $mark, $fake

Msi "uninstall" "/x `"$Msi`""
Check (-not (Test-Path $app)) "卸载后程序文件夹应删除"
Check (-not (Test-Path $link)) "卸载后快捷方式应删除"
Check (-not (Test-Path -LiteralPath $desktop)) "卸载应清除本次创建的桌面快捷方式"
Check (-not (Test-Path $key)) "卸载后注册表项应删除"
"安装、重装、卸载全部正常"
