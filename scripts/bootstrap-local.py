"""Local developer SDK only for the audited Ubuntu 26.04 / Qt 6.10.2 ABI.
Run python3 scripts/bootstrap-local.py from Studio. Never installs system packages.
Normal internet access and existing Qt runtime are required.
"""
from pathlib import Path
import hashlib, shlex, shutil, subprocess, tarfile, tomllib
root=Path(__file__).resolve().parents[1]
tools=root/'.tools';downloads=tools/'downloads';downloads.mkdir(parents=True,exist_ok=True)
def run(*a): subprocess.run(a,check=True,cwd=root)
def fetch(url,path,digest=None,algorithm='sha256'):
    if not path.exists():run('curl','-fsSL','--max-time','180',url,'-o',str(path))
    if digest and hashlib.new(algorithm,path.read_bytes()).hexdigest()!=digest:raise RuntimeError(f'Checksum mismatch: {path}')
    return path
manifest=fetch('https://static.rust-lang.org/dist/2026-10-01/channel-rust-stable.toml',downloads/'rust-2026-10-01.toml')
m=tomllib.loads(manifest.read_text())
if not m['pkg']['rust']['version'].startswith('1.99.0 '):raise RuntimeError('Unexpected Rust release')
for name,pkg in [('rustc','rustc'),('rust-std','rust-std'),('cargo','cargo'),('rustfmt','rustfmt-preview'),('clippy','clippy-preview')]:
    item=m['pkg'][pkg]['target']['x86_64-unknown-linux-gnu']
    archive=fetch(item['xz_url'],downloads/f'{name}-1.99.0.tar.xz',item['xz_hash'])
    staging=tools/'staging';staging.mkdir(exist_ok=True)
    with tarfile.open(archive) as t:t.extractall(staging,filter='data')
    run('sh',str(staging/f'{name}-1.99.0-x86_64-unknown-linux-gnu/install.sh'),f'--prefix={tools}/rust','--disable-ldconfig')
qt=tools/'qt';qt.mkdir(exist_ok=True)
packages=['qt6-base-dev=6.10.2+dfsg-7','qt6-base-dev-tools=6.10.2+dfsg-7','qmake6=6.10.2+dfsg-7','qmake6-bin=6.10.2+dfsg-7','qt6-declarative-dev=6.10.2+dfsg-3','qt6-declarative-dev-tools=6.10.2+dfsg-3','libqt6qmlcompiler6=6.10.2+dfsg-3','pipewire-jack=1.6.2-1ubuntu1.2']
rows=subprocess.check_output(['apt-get','--print-uris','download',*packages],text=True)
for line in rows.splitlines():
    url,name,size,digest=shlex.split(line)
    url=url.replace('http://fr.archive.ubuntu.com/','https://archive.ubuntu.com/').replace('http://archive.ubuntu.com/','https://archive.ubuntu.com/')
    algorithm,value=digest.split(':',1)
    archive=fetch(url,downloads/name,value,algorithm.lower())
    if archive.stat().st_size!=int(size):raise RuntimeError(f'Size mismatch: {name}')
    run('dpkg-deb','-x',str(archive),str(qt))
lib=qt/'usr/lib/x86_64-linux-gnu'
for p in Path('/usr/lib/x86_64-linux-gnu').glob('libQt6*.so.*'):
    dest=lib/p.name
    if not dest.exists():dest.symlink_to(p)
bin=qt/'usr/lib/qt6/bin';(bin/'qt.conf').write_text(f'[Paths]\nPrefix={qt}/usr\nHeaders=include/x86_64-linux-gnu/qt6\nLibraries=lib/x86_64-linux-gnu\nArchData=lib/x86_64-linux-gnu/qt6\nBinaries=lib/qt6/bin\nLibraryExecutables=lib/qt6/libexec\nData=share/qt6\nPlugins=/usr/lib/x86_64-linux-gnu/qt6/plugins\nQmlImports=/usr/lib/x86_64-linux-gnu/qt6/qml\n')
# CXX-Qt deliberately clears tool environments. Give its local Qt compiler its
# matching private runtime through a wrapper, rather than patching dependencies.
p=qt/'usr/lib/qt6/libexec/qmlcachegen';actual=p.with_suffix('.bin')
if actual.exists():actual.unlink()
p.rename(actual)
p.write_text('#!/bin/sh\nqt_local_lib="$(CDPATH= cd -- "$(dirname -- "$0")/../../x86_64-linux-gnu" && pwd)"\nexec env LC_ALL=C.UTF-8 LD_LIBRARY_PATH="$qt_local_lib" "$(dirname -- "$0")/qmlcachegen.bin" "$@"\n');p.chmod(0o755)
print('Local Rust/Qt SDK ready. From Studio: . scripts/env.sh ; cargo xtask doctor')
