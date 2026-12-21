"""构建通用版镜像助手。只打包白名单内的发行文件，避免引入本机配置或凭证。"""
import hashlib
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

root = Path(__file__).resolve().parents[2]
tool = root / 'tools/receipts-mac'
version = re.search(r'^version = "([\w.-]+)"', (root / 'Cargo.toml').read_text(), re.M)[1]
archive = root / 'dist' / f'EdUHK-Finance-MCP_{version}_macOS_universal.zip'
archive.parent.mkdir(exist_ok=True)
sources = ['mcp/Files.swift', 'mcp/Mirror.swift', 'mcp/Server.swift']
files = sources + [
    'README.md', 'build.sh', 'setup.sh', 'test.sh', 'tests/Fake.swift', 'tests/test.py',
    'iphone-receipts/SKILL.md', 'iphone-receipts/agents/openai.yaml',
    'iphone-receipts/references/control.md', 'iphone-receipts/references/finance.md',
    'iphone-receipts/references/taobao.md',
]

with tempfile.TemporaryDirectory() as folder:
    tmp = Path(folder)
    bundle = tmp / 'EdUHK-Finance-MCP'
    binary = bundle / 'bin' / 'iphone-receipts'
    binary.parent.mkdir(parents=True)
    for arch in ['arm64', 'x86_64']:
        subprocess.run([
            'xcrun', 'swiftc', '-O', '-swift-version', '5', '-parse-as-library',
            '-target', arch + '-apple-macosx15.0', '-module-cache-path', tmp / 'cache',
            *sources, '-o', tmp / arch,
        ], cwd=tool, check=True)
    subprocess.run(['lipo', '-create', tmp / 'arm64', tmp / 'x86_64', '-output', binary], check=True)
    subprocess.run(['codesign', '--force', '--sign', '-', '--identifier',
                    'hk.eduhk.robotics.iphone-receipts', binary], check=True)
    binary.chmod(0o755)
    template = Path(__file__).with_name('install-mcp.command').read_text()
    install = bundle / 'Install MCP.command'
    install.write_text(template.replace('@SHA256@', hashlib.sha256(binary.read_bytes()).hexdigest()))
    install.chmod(0o755)
    for name in files:
        target = bundle / name
        target.parent.mkdir(exist_ok=True, parents=True)
        if (tool / name).is_symlink():
            raise ValueError(name)
        shutil.copyfile(tool / name, target)
        target.chmod(0o755 if name.endswith('.sh') else 0o644)
    shutil.copyfile(root / 'LICENSE', bundle / 'LICENSE')
    with zipfile.ZipFile(archive, 'w', zipfile.ZIP_DEFLATED) as package:
        for item in sorted(bundle.rglob('*')):
            if item.is_file():
                package.write(item, item.relative_to(tmp))

subprocess.run([sys.executable, Path(__file__).with_name('test-mcp.py'), archive], check=True)
print(archive)
