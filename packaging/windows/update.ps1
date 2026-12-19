# 由客户端在退出前启动，参数放在环境变量里，避免路径中的空格和引号出错。
# 系统会询问是否允许安装；取消或失败时旧版不受影响，重新打开即可。
Wait-Process -Id $env:FINANCE_PID -Timeout 60 -ErrorAction SilentlyContinue
$msi = '{0}{1}{0}' -f [char]34, $env:FINANCE_MSI
$p = Start-Process -FilePath (Join-Path $env:SystemRoot 'System32\msiexec.exe') -ArgumentList '/i', $msi, '/passive', '/norestart' -Wait -PassThru
Start-Process -FilePath $env:FINANCE_EXE
exit $p.ExitCode
