# Compiler GenJey Studio

Pour utiliser le paquet installé par APT, suivez le [guide d’installation Ubuntu](README.md#installer-sur-ubuntu). Les commandes ci-dessous partent de la racine des sources, là où se trouvent `Cargo.toml`, `Cargo.lock` et `.cargo/config.toml`. Les chaînes de compilation et bibliothèques système restent à installer sur la machine.

## Environnement Ubuntu 26.04 amd64

Référence de développement Ubuntu 26.04.1, glibc 2.43, GCC 15, Qt 6.10.2, Rust 1.99.0 et Python 3.11 ou plus récent. La procédure utilise les paquets Ubuntu et [rustup](https://rustup.rs/). Fermez le logiciel avant de remplacer son SDK.

```sh
sudo apt update
sudo apt install build-essential pkg-config git python3 rustup lld dpkg-dev xz-utils \
  qt6-base-dev qt6-base-dev-tools qt6-declarative-dev qt6-declarative-dev-tools \
  qmake6 qt6-svg-plugins qt6-qpa-plugins qt6-wayland qml6-module-qtquick \
  qml6-module-qtquick-controls qml6-module-qtquick-dialogs qml6-module-qtquick-layouts \
  qml6-module-qtquick-templates qml6-module-qtquick-window qml6-module-qtqml-workerscript \
  libasound2-dev ffmpeg pipewire-bin pipewire-jack desktop-file-utils appstream
rustup toolchain install 1.99.0 --profile minimal --component rustfmt --component clippy
```

Si vous utilisez déjà rustup, omettez le paquet `rustup`. Le fichier [rust-toolchain.toml](rust-toolchain.toml) choisit la version du compilateur. Le paquet [Ubuntu](packaging/ubuntu/control) détaille les dépendances d’exécution. Le SDK ALSA sert à compiler l’entrée MIDI. Les tests Qt sont liés au binaire desktop.

## Deux provenances possibles

**Archive de distribution.** Téléchargez `genjey-studio-1.0.0-source.tar.xz` et `genjey-studio-1.0.0.sha256` depuis la même [version GitHub](https://github.com/ogen-technologies/GenJey-Studio/releases). Depuis le dossier de téléchargement, vérifiez l’archive avant de l’extraire. Le contrôle ignore le paquet Ubuntu s’il est absent. Le dossier `vendor/` contient les dépendances Cargo. Leur configuration relative est déjà dans `.cargo/config.toml`. Conservez le lien `apps/desktop/qml` vers `../../ui/qml`.

```sh
sha256sum --check --ignore-missing genjey-studio-1.0.0.sha256 &&
  tar -xJf genjey-studio-1.0.0-source.tar.xz
cd genjey-studio-1.0.0
export CARGO_NET_OFFLINE=true
```

**Copie Git.** Les sources des dépendances sont téléchargées lors du premier `cargo fetch --locked`. Les archives automatiques de l’hébergeur n’incluent pas `vendor/`. Sur un poste équipé du SDK local à l’intérieur de `.tools/`, chargez `. scripts/env.sh` avant toute commande Cargo. Ce dossier privé est absent d’une copie neuve.

```sh
git clone https://github.com/ogen-technologies/GenJey-Studio.git genjey-studio
cd genjey-studio
cargo fetch --locked
```

## Application et ligne de commande

```sh
cargo xtask doctor
cargo build --locked --release -p studio-desktop -p studio-render
./target/release/studio-desktop --version
./target/release/studio-desktop "$HOME/MonPremierMix"
```

Si `CARGO_TARGET_DIR` est défini, remplacez `./target` dans ces exemples par sa valeur. `cargo xtask doctor` inventorie le poste. Pour écouter avec le pont PipeWire, utilisez `pw-jack ./target/release/studio-desktop "$HOME/MonPremierMix"`. Le mode `STUDIO_NO_AUDIO=1` permet l’édition hors ligne. Une compilation de développement se lance avec `cargo xtask run "$HOME/MonPremierMix"`.

Le rendu seul fonctionne sans Qt. Choisissez des destinations nouvelles. La démo synthétique contient des pistes et un premier rendu.

```sh
cargo build --locked --release -p studio-render
./target/release/studio-render demo "$HOME/GenJey-Demo"
./target/release/studio-render inspect "$HOME/GenJey-Demo"
./target/release/studio-render export "$HOME/GenJey-Demo" "$HOME/GenJey-Mix.wav" 48000 --format pcm24 --dither tpdf
```

## Vérifications

```sh
cargo fmt --all -- --check
python3 scripts/licenses.py --check
cargo xtask verify --profile core
cargo xtask verify --profile desktop-offscreen --release
```

Le profil `core` exerce les commandes Rust, le moteur, le stockage, les migrations et le rendu. Il utilise aussi les en-têtes ALSA et FFmpeg. Le profil `desktop-offscreen` exécute les tests de session et pilote Qt hors écran. Son contrôle de délai provoque volontairement une expiration. Le résultat attendu est le message final `PASS desktop-offscreen` et une sortie zéro.

Réservez `cargo xtask verify --profile desktop` à une session graphique réelle. Le profil `audio` joue dix secondes de son sur JACK. Vérifiez le volume et les connexions avant de lancer cet essai. Ces contrôles restent distincts des mesures de latence et des tests de périphériques.

## Paquet de travail

```sh
cargo xtask package --target ubuntu
./scripts/run-local.sh --check
./scripts/run-local.sh
```

Le lanceur extrait le `.deb` local une seule fois dans `.tools/`. Il vérifie son empreinte et ouvre par défaut `projects/mon-premier-son`. Le conditionnement vérifie les métadonnées GNOME et AppStream. Il retire sa copie temporaire à la fin et refuse de remplacer un paquet existant. Pour distribuer la version avec ses sources, suivez le [guide de publication](RELEASING.md).

## Dépannage et espace disque

- **Qt introuvable.** Vérifiez `qmake6 -query QT_INSTALL_HEADERS`. Pour sélectionner explicitement le SDK, définissez `QMAKE` avec le chemin absolu de `qmake6`.
- **Module QML absent.** Vérifiez les modules Templates, Window, Dialogs et WorkerScript de la même version de Qt.
- **Import ou étirement indisponible.** Contrôlez `/usr/bin/ffmpeg -protocols` pour `fd` et `/usr/bin/ffmpeg -filters` pour `rubberband`.
- **Peu d’espace.** Partagez un seul `CARGO_TARGET_DIR` et sérialisez les compilations. Les profils de développement et de test désactivent les symboles et le cache incrémental. Choisissez un `TMPDIR` privé suffisamment grand pour les démos de vérification. Les dossiers de projet, leurs médias et les journaux de prise contiennent vos données.
