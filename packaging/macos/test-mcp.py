"""从实际 ZIP 安装到临时个人目录。只校验协议，不取图或操作手机。"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

with tempfile.TemporaryDirectory() as folder:
    tmp = Path(folder)
    home = tmp / '测试 home "A"'
    home.mkdir()
    env = dict(os.environ, HOME=str(home))
    subprocess.run(['ditto', '-x', '-k', sys.argv[1], tmp], check=True)
    package = tmp / 'EdUHK-Finance-MCP'
    installer = package / 'Install MCP.command'
    source = package / 'bin/iphone-receipts'
    archs = subprocess.check_output(['lipo', '-archs', source], text=True).split()
    assert set(archs) == {'arm64', 'x86_64'}, archs
    subprocess.run([installer], env=env, check=True)
    dest = home / 'Library/Application Support/iPhone-Receipts'
    command = dest / 'iphone-receipts'
    config = {'command': str(command), 'args': []}
    assert json.loads((dest / 'mcp.json').read_text()) == {'mcpServers': {'iphone-receipts': config}}
    toml = (dest / 'codex.toml').read_text().splitlines()
    assert toml[0] == '[mcp_servers.iphone-receipts]' and toml[2] == 'args = []'
    assert json.loads(toml[1].split(' = ', 1)[1]) == str(command)
    assert command.read_bytes() == source.read_bytes()
    messages = [
        dict(id=1, method='initialize', params={'protocolVersion': '2025-06-18',
             'clientInfo': {'name': 'release-test', 'version': '1'}, 'capabilities': {}}),
        dict(method='notifications/initialized'),
        dict(id=2, method='tools/list'),
    ]
    request = ''.join(json.dumps(dict(msg, jsonrpc='2.0')) + '\n' for msg in messages)
    lines = subprocess.check_output([command], env=env, input=request, text=True, timeout=30).splitlines()
    assert json.loads(lines[0])['result']['serverInfo']['name'] == 'iphone-receipts'
    assert {tool['name'] for tool in json.loads(lines[1])['result']['tools']} == {
        'mirror_status', 'mirror_view', 'mirror_save', 'mirror_pairs'}
    (dest / 'codex.toml').write_text('keep')
    assert subprocess.run([installer], env=env, capture_output=True).returncode != 0
    assert (dest / 'codex.toml').read_text() == 'keep'
    source.write_bytes(b'invalid')
    other = tmp / 'other'
    assert subprocess.run([installer], env=dict(env, HOME=str(other)), capture_output=True).returncode != 0
    assert not (other / 'Library').exists()
    print('MCP 通用版安装、默认工具、重复安装保护和损坏检测通过')
