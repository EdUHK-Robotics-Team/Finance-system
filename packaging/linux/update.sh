# 由客户端在退出前启动：$1 客户端进程号，$2 已核对过的 .deb，$3 客户端程序。
# pkexec 会弹出系统的密码窗口；取消或失败时旧版不受影响，重新打开即可。
set -u
i=0; while kill -0 "$1" 2>/dev/null && [ $i -lt 300 ]; do sleep 0.2; i=$((i+1)); done
kill -0 "$1" 2>/dev/null && exit 3
pkexec /usr/bin/apt-get install -y "$2"
exec "$3"
